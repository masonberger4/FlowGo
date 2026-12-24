//! Reads a plate map from pasted text, a CSV file or an Excel sheet.
//!
//! Two shapes are read, the two that people keep plate maps in:
//!
//! * a list: a line of headings, then one line per well, with a column that
//!   names the well (or the FCS file) and a column for each thing the well
//!   holds;
//! * plate layouts: blocks with the column numbers along the top and the row
//!   letters down the side, one block for each thing the wells hold.
//!
//! Nothing here knows the workspace. [`crate::platemap`] matches what was
//! read to the samples.

use std::path::Path;

use calamine::{Data, Dimensions, Reader, Sheets, open_workbook_auto};

use crate::error::AppError;
use crate::plate::well_position;

/// The largest text or CSV file that is read, in bytes.
const MAX_TEXT: usize = 8_000_000;
/// The largest workbook that is read, in bytes.
const MAX_FILE: u64 = 64_000_000;
/// The most rows and columns of a sheet that are looked at.
const MAX_ROWS: usize = 50_000;
const MAX_COLUMNS: usize = 300;
/// The lines above a list's headings that are looked through.
const HEADING_LINES: usize = 40;
/// What a layout without a title is called.
const UNNAMED: &str = "Condition";

/// A sheet as text, by row and column.
pub type Grid = Vec<Vec<String>>;

/// The shape a plate map was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// One line per well.
    List,
    /// Blocks that look like the plate.
    Layout,
}

/// What a plate map says about one well, or one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Where it stands, for messages, such as `Row 5` or `Stain, well A1`.
    pub at: String,
    /// The FCS file's name, when the map names files.
    pub file: Option<String>,
    /// The plate, as the map writes it.
    pub plate: Option<String>,
    /// The well, as row and column from 0.
    pub well: Option<(u32, u32)>,
    /// A column's place in [`PlateMap::columns`] and what it says. An empty
    /// text says that the well has no value.
    pub values: Vec<(usize, String)>,
}

/// A plate map that was read.
#[derive(Debug, Clone, PartialEq)]
pub struct PlateMap {
    /// Its shape.
    pub shape: Shape,
    /// The names of what the wells hold, such as `Stain`.
    pub columns: Vec<String>,
    /// Every well it says something about.
    pub entries: Vec<Entry>,
    /// Lines that could not be used, as sentences.
    pub problems: Vec<String>,
}

/// A file's sheets, and one of them as text.
#[derive(Debug)]
pub struct Source {
    /// The names of the sheets. Empty for text.
    pub sheets: Vec<String>,
    /// The sheet that was read.
    pub sheet: Option<String>,
    /// What was read.
    pub map: PlateMap,
}

/// Reads pasted text.
pub fn from_text(text: &str) -> Result<Source, AppError> {
    if text.trim().is_empty() {
        return Err(AppError::invalid("There is nothing to read yet."));
    }
    if text.len() > MAX_TEXT {
        return Err(AppError::invalid("The text is too long for a plate map."));
    }
    Ok(Source {
        sheets: Vec::new(),
        sheet: None,
        map: read(&delimited(text))?,
    })
}

/// Reads an Excel workbook, or a CSV or text file. Without a sheet's name,
/// the first sheet that holds a plate map is read.
pub fn from_file(path: &Path, sheet: Option<&str>) -> Result<Source, AppError> {
    let failed = |e: &dyn std::fmt::Display| {
        AppError::new("io", format!("{} could not be read: {e}.", path.display()))
    };
    let size = std::fs::metadata(path).map_err(|e| failed(&e))?.len();
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();
    if !["xlsx", "xlsm", "xls", "xlsb", "ods"].contains(&extension.as_str()) {
        if !["csv", "tsv", "txt"].contains(&extension.as_str()) {
            return Err(AppError::invalid(
                "A plate map is an Excel workbook (.xlsx or .xls) or a .csv, .tsv or .txt file.",
            ));
        }
        if size > MAX_TEXT as u64 {
            return Err(AppError::invalid("The file is too large for a plate map."));
        }
        return from_text(&decode(&std::fs::read(path).map_err(|e| failed(&e))?));
    }
    if size > MAX_FILE {
        return Err(AppError::invalid("The workbook is too large for a plate map."));
    }
    let mut book = open_workbook_auto(path).map_err(|e| failed(&e))?;
    let sheets = book.sheet_names();
    if let Some(name) = sheet {
        if !sheets.iter().any(|s| s == name) {
            return Err(AppError::not_found(format!("The workbook has no sheet {name}.")));
        }
        let map = read(&sheet_text(&mut book, name).map_err(|e| failed(&e))?)?;
        return Ok(Source {
            sheets,
            sheet: Some(name.to_owned()),
            map,
        });
    }
    let mut first = None;
    for name in &sheets {
        // A chart sheet, for one, has no cells.
        let Ok(grid) = sheet_text(&mut book, name) else {
            continue;
        };
        match read(&grid) {
            Ok(map) => {
                return Ok(Source {
                    sheet: Some(name.clone()),
                    sheets,
                    map,
                });
            }
            Err(error) => {
                first.get_or_insert(error);
            }
        }
    }
    Err(first.unwrap_or_else(|| AppError::invalid("The workbook has no sheet with cells.")))
}

/// Text in the encodings Excel saves: UTF-8, UTF-16 with its mark, and
/// Windows-1252, in which a plain "CSV" keeps the µ of a dose.
fn decode(bytes: &[u8]) -> String {
    if let Some((encoding, mark)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding
            .decode_without_bom_handling(&bytes[mark..])
            .0
            .into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// Splits text into cells at tabs, or else at semicolons or commas.
fn delimited(text: &str) -> Grid {
    let text = text.trim_start_matches('\u{feff}');
    let separator = if text.contains('\t') {
        '\t'
    } else {
        // Whichever the lines use more. A decimal comma beside semicolons
        // does not outnumber them in the headings, so the first lines count.
        let head = || text.lines().filter(|l| !l.trim().is_empty()).take(3);
        let count = |c: char| head().map(|l| l.matches(c).count()).sum::<usize>();
        if count(';') > 0 && count(';') >= count(',') {
            ';'
        } else {
            ','
        }
    };
    split(text, separator, true).unwrap_or_else(|| split(text, separator, false).unwrap_or_default())
}

/// `None` when a quote is opened and never closed.
fn split(text: &str, separator: char, quotes: bool) -> Option<Grid> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut fresh = true;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c != '"' {
                cell.push(c);
            } else if chars.peek() == Some(&'"') {
                chars.next();
                cell.push('"');
            } else {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' if quotes && fresh => {
                quoted = true;
                fresh = false;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(clean(&cell));
                cell.clear();
                rows.push(std::mem::take(&mut row));
                fresh = true;
            }
            c if c == separator => {
                row.push(clean(&cell));
                cell.clear();
                fresh = true;
            }
            c => {
                cell.push(c);
                fresh = false;
            }
        }
    }
    if quoted {
        return None;
    }
    row.push(clean(&cell));
    rows.push(row);
    Some(rows)
}

/// A cell's text on one line, without spaces around it.
fn clean(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn cell_text(cell: &Data) -> String {
    match cell {
        Data::Float(value) => number_text(*value),
        Data::DateTime(date) if date.is_datetime() => {
            let (year, month, day, hour, minute, second, _) = date.to_ymd_hms_milli();
            if (hour, minute, second) == (0, 0, 0) {
                format!("{year:04}-{month:02}-{day:02}")
            } else {
                format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
            }
        }
        // A cell such as #N/A says nothing about the well.
        Data::Error(_) => String::new(),
        other => clean(&other.to_string()),
    }
}

/// A number as Excel shows it: 15 digits, so that 0.1 + 0.2 reads 0.3.
fn number_text(value: f64) -> String {
    format!("{value:.14e}")
        .parse::<f64>()
        .unwrap_or(value)
        .to_string()
}

fn sheet_text<R: std::io::Read + std::io::Seek>(
    book: &mut Sheets<R>,
    name: &str,
) -> Result<Grid, calamine::Error> {
    let range = book.worksheet_range(name)?;
    let Some((last_row, last_column)) = range.end() else {
        return Ok(Vec::new());
    };
    let rows = (last_row as usize + 1).min(MAX_ROWS);
    let columns = (last_column as usize + 1).min(MAX_COLUMNS);
    let mut grid = vec![vec![String::new(); columns]; rows];
    for (row, line) in (0u32..).zip(grid.iter_mut()) {
        for (column, cell) in (0u32..).zip(line.iter_mut()) {
            if let Some(value) = range.get_value((row, column)) {
                *cell = cell_text(value);
            }
        }
    }
    // A merged cell keeps its value in its corner only, but it stands for
    // every well it covers.
    let merged: Vec<Dimensions> = match book {
        Sheets::Xlsx(book) => book.merge_cells_by_sheet_name(name).unwrap_or_default(),
        Sheets::Xls(book) => book.merge_cells_by_sheet_name(name).unwrap_or_default(),
        Sheets::Xlsb(book) => book.merge_cells_by_sheet_name(name).unwrap_or_default(),
        Sheets::Ods(_) => Vec::new(),
    };
    for area in merged {
        let (top, left) = (area.start.0 as usize, area.start.1 as usize);
        let Some(value) = grid.get(top).and_then(|row| row.get(left)).cloned() else {
            continue;
        };
        for row in grid.iter_mut().take(area.end.0 as usize + 1).skip(top) {
            for cell in row.iter_mut().take(area.end.1 as usize + 1).skip(left) {
                cell.clone_from(&value);
            }
        }
    }
    Ok(grid)
}

/// Finds the plate map in a sheet.
pub fn read(grid: &Grid) -> Result<PlateMap, AppError> {
    let map = match layouts(grid) {
        Some(map) => map,
        None => list(grid)?,
    };
    if map.columns.is_empty() {
        return Err(AppError::invalid(
            "The plate map names wells but nothing that they hold. Add a column such as Cell line, Stain or Dose.",
        ));
    }
    if map.entries.is_empty() {
        return Err(AppError::invalid(match map.problems.first() {
            Some(problem) => format!("No line of the plate map could be used. {problem}"),
            None => "The plate map has headings but no wells below them.".to_owned(),
        }));
    }
    Ok(map)
}

fn cell(grid: &Grid, row: usize, column: usize) -> &str {
    grid.get(row)
        .and_then(|r| r.get(column))
        .map_or("", String::as_str)
}

/// A name's place among the columns, added when it is new. Names differ by
/// more than case, as keywords do.
fn column_at(columns: &mut Vec<String>, name: &str) -> usize {
    columns
        .iter()
        .position(|known| known.to_lowercase() == name.to_lowercase())
        .unwrap_or_else(|| {
            columns.push(name.to_owned());
            columns.len() - 1
        })
}

// Layouts.

/// A block that looks like a plate.
struct Block {
    /// The row of the column numbers.
    top: usize,
    /// The column of the row letters.
    left: usize,
    /// The first plate row and column, from 0.
    first: (u32, u32),
    rows: usize,
    columns: usize,
}

fn plate_column(text: &str) -> Option<u32> {
    let number: u32 = text.parse().ok()?;
    (1..=24).contains(&number).then(|| number - 1)
}

fn plate_row(text: &str) -> Option<u32> {
    let mut chars = text.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    (chars.next().is_none() && ('A'..='P').contains(&letter)).then(|| u32::from(letter) - u32::from('A'))
}

/// The block whose column numbers begin at a cell.
fn block_at(grid: &Grid, row: usize, column: usize) -> Option<Block> {
    let left = column.checked_sub(1)?;
    let number = plate_column(cell(grid, row, column))?;
    let letter = plate_row(cell(grid, row + 1, left))?;
    let columns = (0u32..)
        .take_while(|n| plate_column(cell(grid, row, column + *n as usize)) == Some(number + n))
        .count();
    let rows = (0u32..)
        .take_while(|n| plate_row(cell(grid, row + 1 + *n as usize, left)) == Some(letter + n))
        .count();
    (columns >= 2).then_some(Block {
        top: row,
        left,
        first: (letter, number),
        rows,
        columns,
    })
}

/// The one text of a row beside or above a block: a title, which may be a
/// merged cell. `None` when the row holds several, or none.
fn only_text(grid: &Grid, row: usize, from: usize, to: usize) -> Option<&str> {
    let mut found = None;
    for column in from..=to {
        let text = cell(grid, row, column);
        if text.is_empty() {
            continue;
        }
        if found.is_some_and(|known| known != text) {
            return None;
        }
        found = Some(text);
    }
    found
}

/// Takes the plate out of a title: `Plate 2: Stain` is plate `2` and
/// `Stain`.
fn plate_in_title(title: &str) -> (Option<String>, String) {
    let whole = || (None, title.to_owned());
    let Some(rest) = title
        .get(..5)
        .filter(|start| start.eq_ignore_ascii_case("plate"))
        .and_then(|_| title.get(5..))
    else {
        return whole();
    };
    let gap = |c: char| c.is_whitespace() || "_-#.".contains(c);
    let name = rest.trim_start_matches(gap);
    let end = name.find(|c: char| !c.is_alphanumeric()).unwrap_or(name.len());
    let (id, after) = name.split_at(end);
    let numbered = id.starts_with(|c: char| c.is_ascii_digit());
    // "Plate A" is a plate, "Plate layout" and "Plated cells" are not.
    if id.is_empty() || !(numbered || (id.len() == 1 && name.len() < rest.len())) {
        return whole();
    }
    let after = after.trim_matches(|c: char| c.is_whitespace() || ":,;-_–—()".contains(c));
    (Some(id.to_owned()), after.to_owned())
}

fn layouts(grid: &Grid) -> Option<PlateMap> {
    let mut blocks: Vec<Block> = Vec::new();
    for row in 0..grid.len() {
        let mut column = 1;
        while column < grid[row].len() {
            let inside = blocks.iter().any(|b| {
                (b.top..=b.top + b.rows).contains(&row) && (b.left..=b.left + b.columns).contains(&column)
            });
            match block_at(grid, row, column).filter(|_| !inside) {
                Some(block) => {
                    column += block.columns;
                    blocks.push(block);
                }
                None => column += 1,
            }
        }
    }
    if blocks.is_empty() {
        return None;
    }
    let mut columns = Vec::new();
    let mut entries = Vec::new();
    for block in &blocks {
        let end = block.left + block.columns;
        let taken = |row: usize| {
            blocks.iter().any(|b| {
                (b.top..=b.top + b.rows).contains(&row) && b.left <= end && b.left + b.columns >= block.left
            })
        };
        // The title is in the corner, or in the nearest line above with one
        // text; a blank line may stand between.
        let corner = cell(grid, block.top, block.left);
        let corner = if corner.chars().any(char::is_alphanumeric) {
            corner
        } else {
            ""
        };
        let above = (1..=2)
            .map_while(|up| block.top.checked_sub(up))
            .take_while(|row| !taken(*row))
            .find(|row| (block.left..=end).any(|c| !cell(grid, *row, c).is_empty()))
            .and_then(|row| only_text(grid, row, block.left, end))
            .unwrap_or_default();
        let (corner_plate, corner_name) = plate_in_title(corner);
        let (above_plate, above_name) = plate_in_title(above);
        let plate = above_plate.or(corner_plate);
        let name = [corner_name, above_name]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_else(|| UNNAMED.to_owned());
        let at = column_at(&mut columns, &name);
        for (down, row) in (block.first.0..).take(block.rows).enumerate() {
            for (along, column) in (block.first.1..).take(block.columns).enumerate() {
                entries.push(Entry {
                    at: format!("{name}, well {}", well_text((row, column))),
                    file: None,
                    plate: plate.clone(),
                    well: Some((row, column)),
                    values: vec![(
                        at,
                        cell(grid, block.top + 1 + down, block.left + 1 + along).to_owned(),
                    )],
                });
            }
        }
    }
    Some(PlateMap {
        shape: Shape::Layout,
        columns,
        entries,
        problems: Vec::new(),
    })
}

/// A well as people write it: `A1`.
pub fn well_text((row, column): (u32, u32)) -> String {
    let letter = u8::try_from(row).map_or('?', |row| char::from(b'A'.saturating_add(row)));
    format!("{letter}{}", column + 1)
}

// Lists.

/// What a list's heading says its column is.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Well,
    File,
    Plate,
    Row,
    Column,
    Value,
}

fn role(heading: &str) -> Role {
    let key: String = heading
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    match key.as_str() {
        "well" | "wells" | "wellid" | "wellname" | "wellposition" | "platewell" => Role::Well,
        "file" | "filename" | "fcsfile" | "fcsfilename" | "samplefile" | "fil" => Role::File,
        "plate" | "plateid" | "platename" | "platenumber" | "plateno" => Role::Plate,
        "row" | "platerow" | "wellrow" => Role::Row,
        "column" | "col" | "platecolumn" | "wellcolumn" => Role::Column,
        _ => Role::Value,
    }
}

/// The wells a cell names: one, several (`A1, B1`), or a stretch from one
/// corner to the other (`A1-A12`, `A1:H3`).
pub fn wells(text: &str) -> Option<Vec<(u32, u32)>> {
    let tight: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut found = Vec::new();
    for part in tight.split([',', ';']) {
        let mut ends = part.split([':', '-', '–', '—']);
        let from = well_position(ends.next()?)?;
        let to = ends.next().map_or(Some(from), well_position)?;
        if ends.next().is_some() || to.0 < from.0 || to.1 < from.1 {
            return None;
        }
        for row in from.0..=to.0 {
            for column in from.1..=to.1 {
                if !found.contains(&(row, column)) {
                    found.push((row, column));
                }
            }
        }
    }
    Some(found)
}

fn list(grid: &Grid) -> Result<PlateMap, AppError> {
    let headed = grid.iter().take(HEADING_LINES).position(|row| {
        let has = |wanted: Role| row.iter().any(|text| role(text) == wanted);
        // A title such as "Plate" or a sentence alone in its line is no heading.
        row.iter().filter(|text| !text.is_empty()).count() >= 2
            && (has(Role::Well) || has(Role::File) || (has(Role::Row) && has(Role::Column)))
    });
    // Without a heading for the wells, the first column that holds wells
    // under a line of headings.
    let found = headed.map(|row| (row, None)).or_else(|| {
        (1..grid.len().min(HEADING_LINES)).find_map(|row| {
            let column = grid[row].iter().position(|text| well_position(text).is_some())?;
            let above = &grid[row - 1];
            let headings = above
                .iter()
                .enumerate()
                .any(|(at, text)| at != column && !text.is_empty());
            (headings && well_position(cell(grid, row - 1, column)).is_none())
                .then_some((row - 1, Some(column)))
        })
    });
    let Some((top, wells_at)) = found else {
        return Err(AppError::invalid(
            "No plate map was found. It needs a line of headings with a Well column, such as Well, Cell line, Stain, Dose, and one line per well; or a plate layout with 1, 2, 3 along the top and A, B, C down the side.",
        ));
    };

    let mut columns: Vec<String> = Vec::new();
    // A column of the sheet, its role and its place among `columns`.
    let mut roles: Vec<(usize, Role, usize)> = Vec::new();
    let mut problems = Vec::new();
    let width = grid[top..]
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .min(MAX_COLUMNS);
    for at in 0..width {
        let heading = cell(grid, top, at);
        let mut role = if Some(at) == wells_at {
            Role::Well
        } else {
            role(heading)
        };
        // A row and a column only place a well when nothing else does.
        let placed = roles.iter().any(|(_, known, _)| *known == Role::Well)
            || grid[top].iter().any(|text| self::role(text) == Role::Well);
        if role != Role::Well && matches!(role, Role::Row | Role::Column) && placed {
            continue;
        }
        if role != Role::Value && roles.iter().any(|(_, known, _)| *known == role) {
            role = Role::Value;
        }
        let mut place = 0;
        if role == Role::Value {
            if heading.is_empty() {
                if (top + 1..grid.len()).any(|row| !cell(grid, row, at).is_empty()) {
                    problems.push(format!("Column {} has no heading, so it was left out.", at + 1));
                }
                continue;
            }
            let known = columns.len();
            place = column_at(&mut columns, heading);
            if columns.len() == known {
                problems.push(format!(
                    "There are two columns {heading}: only the first was read."
                ));
                continue;
            }
        }
        roles.push((at, role, place));
    }

    let mut entries = Vec::new();
    for row in top + 1..grid.len() {
        if grid[row].iter().all(String::is_empty) {
            continue;
        }
        let of = |wanted: Role| {
            roles
                .iter()
                .find(|(_, role, _)| *role == wanted)
                .map(|(at, _, _)| cell(grid, row, *at))
                .filter(|text| !text.is_empty())
        };
        let values: Vec<(usize, String)> = roles
            .iter()
            .filter(|(_, role, _)| *role == Role::Value)
            .map(|(at, _, place)| (*place, cell(grid, row, *at).to_owned()))
            .collect();
        let named = match (of(Role::Well), of(Role::Row), of(Role::Column)) {
            (Some(well), _, _) => Some(well.to_owned()),
            (None, Some(letter), Some(number)) => Some(format!("{letter}{number}")),
            _ => None,
        };
        let file = of(Role::File).map(str::to_owned);
        let placed = match &named {
            Some(name) => match wells(name) {
                Some(wells) => wells.into_iter().map(Some).collect(),
                None => {
                    problems.push(format!("Row {}: {name} is not a well.", row + 1));
                    continue;
                }
            },
            None if file.is_some() => vec![None],
            None => {
                if values.iter().any(|(_, value)| !value.is_empty()) {
                    problems.push(format!("Row {} names no well.", row + 1));
                }
                continue;
            }
        };
        for well in placed {
            entries.push(Entry {
                at: format!("Row {}", row + 1),
                file: file.clone(),
                plate: of(Role::Plate).map(str::to_owned),
                well,
                values: values.clone(),
            });
        }
    }
    Ok(PlateMap {
        shape: Shape::List,
        columns,
        entries,
        problems,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(text: &str) -> PlateMap {
        from_text(text).unwrap().map
    }

    fn value<'a>(map: &'a PlateMap, well: &str, column: &str) -> &'a str {
        let at = map.columns.iter().position(|c| c == column).unwrap();
        map.entries
            .iter()
            .filter(|e| e.well == well_position(well))
            .flat_map(|e| &e.values)
            .find(|(c, _)| *c == at)
            .map_or("missing", |(_, value)| value)
    }

    #[test]
    fn a_list_is_read_with_its_headings() {
        let map = map(
            "My plate\t\t\n\nWell ID\tCell line\tDose (nM)\r\nA01\tHeLa\t10\r\n a 2 \t\"two\nlines\"\t\n\nB1:B2\tK562\t0.5\n",
        );
        assert_eq!(map.shape, Shape::List);
        assert_eq!(map.columns, ["Cell line", "Dose (nM)"]);
        assert_eq!(map.entries.len(), 4);
        assert_eq!(value(&map, "A2", "Cell line"), "two lines");
        assert_eq!(value(&map, "A2", "Dose (nM)"), "");
        assert_eq!(value(&map, "B2", "Cell line"), "K562");
        assert!(map.problems.is_empty());
    }

    #[test]
    fn separators_are_told_apart() {
        assert_eq!(
            value(&map("Well,Stain\nA1,\"PE, bright\""), "A1", "Stain"),
            "PE, bright"
        );
        assert_eq!(value(&map("Well;Dose\nA1;0,5\nA2;1,5"), "A1", "Dose"), "0,5");
        // A quote that never closes is a plain character.
        assert_eq!(value(&map("Well\tTube\nA1\t\"odd\nA2\tx"), "A1", "Tube"), "\"odd");
    }

    #[test]
    fn a_list_can_name_rows_and_columns_or_files_or_nothing() {
        assert_eq!(value(&map("Row,Column,Stain\nB,3,PE"), "B3", "Stain"), "PE");
        assert_eq!(value(&map("Position,Stain\nB3,PE\nB4,x"), "B3", "Stain"), "PE");
        let files = map("File name,Stain\nx.fcs,PE");
        assert_eq!(files.entries[0].file.as_deref(), Some("x.fcs"));
        assert_eq!(files.entries[0].well, None);
    }

    #[test]
    fn lines_that_cannot_be_used_are_named() {
        let map = map("Well,Stain,\nA1,PE,x\nZ9,PE,\n,PE,\n");
        assert_eq!(map.entries.len(), 1);
        assert_eq!(
            map.problems,
            [
                "Column 3 has no heading, so it was left out.",
                "Row 3: Z9 is not a well.",
                "Row 4 names no well."
            ]
        );
        assert!(from_text("hello").is_err());
        assert!(from_text("Well,Plate\nA1,2").is_err());
        assert!(from_text("Well,Stain\n").is_err());
    }

    #[test]
    fn layouts_are_read_with_their_titles() {
        let map = map(
            "Cell line\t1\t2\t3\nA\tHeLa\tHeLa\tK562\nB\tHeLa\t\tK562\nPlate 2 - Stain\t\t\t\n\t1\t2\t3\nA\tPE\tPE\tPE\nB\tx\ty\tz\n",
        );
        assert_eq!(map.shape, Shape::Layout);
        assert_eq!(map.columns, ["Cell line", "Stain"]);
        assert_eq!(map.entries.len(), 12);
        assert_eq!(value(&map, "B2", "Cell line"), "");
        assert_eq!(value(&map, "B3", "Stain"), "z");
        assert_eq!(map.entries[0].plate, None);
        assert_eq!(map.entries[6].plate.as_deref(), Some("2"));
    }

    #[test]
    fn a_layout_full_of_numbers_is_one_layout() {
        let map = map("\t1\t2\t3\nA\t1\t2\t3\nB\t1\t2\t3\n");
        assert_eq!(map.columns, [UNNAMED]);
        assert_eq!(map.entries.len(), 6);
    }

    #[test]
    fn titles_give_up_their_plate() {
        let of = |title: &str| plate_in_title(title);
        assert_eq!(of("Plate 1"), (Some("1".into()), String::new()));
        assert_eq!(of("plate_03: Dose"), (Some("03".into()), "Dose".into()));
        assert_eq!(of("Plate B, Stain"), (Some("B".into()), "Stain".into()));
        assert_eq!(of("Plate layout"), (None, "Plate layout".into()));
        assert_eq!(of("Plated cells"), (None, "Plated cells".into()));
        assert_eq!(of("Zellen µ"), (None, "Zellen µ".into()));
    }

    #[test]
    fn wells_are_read_one_by_one_or_as_a_stretch() {
        assert_eq!(wells("A1").unwrap().len(), 1);
        assert_eq!(wells("A1-A12").unwrap().len(), 12);
        assert_eq!(wells("A1:H3, A1, H12").unwrap().len(), 25);
        assert!(wells("A3-A1").is_none());
        assert!(wells("Blank").is_none());
    }

    #[test]
    fn numbers_and_old_encodings_read_as_excel_shows_them() {
        assert_eq!(number_text(0.1 + 0.2), "0.3");
        assert_eq!(number_text(10.0), "10");
        assert_eq!(number_text(-0.000_001), "-0.000001");
        assert_eq!(decode(b"10 \xB5M"), "10 µM");
        assert_eq!(decode(&[0xFF, 0xFE, b'A', 0, b'1', 0]), "A1");
    }
}
