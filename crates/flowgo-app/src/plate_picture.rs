//! A plate heat map as a picture file: `plate.export`.
//!
//! The page has the plate as the heat map screen shows it, in the light
//! theme's colours because a picture is on white: a heading, the wells with
//! their numbers, and the colour scale with its ends. It is drawn by
//! `flowgo-layout`, so it is written in every format a layout is.
//!
//! The colours, the names of the statistics and the short numbers are those
//! of the screen (`app/src/ui/heatmap/schemes.ts` and `plate.ts`). A test
//! here compares the colours with that file.

use std::path::PathBuf;

use flowgo_layout::model::parse_color;
use flowgo_layout::{LabelScene, Scene, SceneItem, Shape, ShapeScene};
use serde::Deserialize;

use crate::error::AppError;
use crate::gate_marks::fixed;
use crate::layout::{ExportReport, checked_dpi, checked_path, write_image};
use crate::plate::{HeatmapArgs, HeatmapCell, HeatmapReply, HeatmapStat};
use crate::session::Session;

/// The arguments of `plate.export`: those of `plate.heatmap`, whose `path` is
/// the population's, and the file.
#[derive(Debug, Deserialize)]
pub struct PlateExportArgs {
    /// What the heat map shows.
    #[serde(flatten)]
    pub map: HeatmapArgs,
    /// The file to write: `.png`, `.jpg` (or `.jpeg`), `.svg`, `.pdf` or
    /// `.pptx`. `.png` is added when it has no extension.
    pub file: PathBuf,
    /// Dots per inch of an image of pixels, 36 to 1200. 300 when left out.
    #[serde(default)]
    pub dpi: Option<f64>,
    /// The colour scheme, by its key in [`SCHEME_KEYS`]. Teal when left out.
    #[serde(default)]
    pub colors: Option<String>,
    /// Whether the scheme runs the other way round.
    #[serde(default)]
    pub reversed: bool,
    /// A line above the plate, such as the plate's name.
    #[serde(default)]
    pub title: Option<String>,
}

/// The keys of the colour schemes, in the order the screen lists them.
pub const SCHEME_KEYS: [&str; 10] = [
    "teal", "blue", "green", "red", "purple", "grey", "heat", "viridis", "magma", "blue-red",
];

/// A scheme's stops on a light page, from the smallest value to the largest.
fn stops(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "teal" => &["#cfe8ec", "#93d0d8", "#4bb0bf", "#1e8799", "#126177", "#0b3f55"],
        "blue" => &["#dbe9f6", "#a6cbe6", "#6aaad8", "#3683c0", "#15599f", "#0a336b"],
        "green" => &["#e0f3db", "#a9dba3", "#72c074", "#39a055", "#12732f", "#04451c"],
        "red" => &["#fde2d8", "#fbb39b", "#f57b5c", "#dc3b2e", "#aa1519", "#69040f"],
        "purple" => &["#ebe8f4", "#c5c2e0", "#9f98cc", "#7a69b5", "#57379a", "#3a0f75"],
        "grey" => &["#e4e6e7", "#bcc0c2", "#93989b", "#6a7073", "#42474a", "#1c1f21"],
        "heat" => &["#fff7b5", "#fedc78", "#fdb24d", "#f9813a", "#e3401f", "#a80a26"],
        "viridis" => &[
            "#440154", "#482878", "#3e4989", "#31688e", "#26828e", "#1f9e89", "#35b779", "#6ece58",
            "#b5de2b", "#fde725",
        ],
        "magma" => &[
            "#000004", "#180f3d", "#440f76", "#721f81", "#9e2f7f", "#cd4071", "#f1605d", "#fd9668",
            "#feca8d", "#fcfdbf",
        ],
        "blue-red" => &[
            "#1f5fa8", "#5f9bcf", "#b3d0e6", "#eeeeee", "#f2b9a6", "#d9644f", "#ad1a27",
        ],
        _ => return None,
    })
}

/// A colour in OKLab, in which steps along a scale look even.
fn to_oklab(color: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = color.map(|channel| {
        let c = f64::from(channel) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

fn from_oklab([light, a, b]: [f64; 3]) -> [u8; 3] {
    let l = (light + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (light - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (light - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ]
    .map(|value| {
        let c = if value <= 0.003_130_8 {
            value * 12.92
        } else {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        };
        (c.clamp(0.0, 1.0) * 255.0).round() as u8
    })
}

/// A colour scale from the smallest value to the largest.
struct Ramp(Vec<[f64; 3]>);

impl Ramp {
    fn new(key: &str, reversed: bool) -> Result<Ramp, AppError> {
        let stops = stops(key).ok_or_else(|| {
            AppError::invalid(format!(
                "There are no colors named {key}. Choose one of {}.",
                SCHEME_KEYS.join(", ")
            ))
        })?;
        let mut labs: Vec<[f64; 3]> = stops
            .iter()
            .filter_map(|stop| parse_color(stop))
            .map(to_oklab)
            .collect();
        if reversed {
            labs.reverse();
        }
        Ok(Ramp(labs))
    }

    /// The colour at a position from 0 to 1, in 256 steps as on the screen.
    fn at(&self, position: f64) -> [u8; 3] {
        let last = self.0.len() - 1;
        let place = (position.clamp(0.0, 1.0) * 255.0).round() / 255.0 * last as f64;
        let index = (place.floor() as usize).min(last - 1);
        let share = place - index as f64;
        let (from, to) = (self.0[index], self.0[index + 1]);
        from_oklab([0, 1, 2].map(|part| from[part] + (to[part] - from[part]) * share))
    }
}

/// The name of a statistic, and whether it is a percentage.
fn named(of: &HeatmapStat) -> (String, bool) {
    let (name, percent) = match of.stat.as_str() {
        "count" => ("Count", false),
        "freq_parent" => ("Freq. of parent", true),
        "freq_grandparent" => ("Freq. of grandparent", true),
        "freq_total" => ("Freq. of total", true),
        "median" => ("Median", false),
        "mean" => ("Mean", false),
        "geometric_mean" => ("Geometric mean", false),
        "sd" => ("SD", false),
        "cv" => ("CV", true),
        "robust_sd" => ("Robust SD", false),
        "robust_cv" => ("Robust CV", true),
        "mode" => ("Mode", false),
        "mad" => ("MAD", false),
        "mad_percent" => ("MAD percent", true),
        "percentile" => {
            let name = of
                .percentile
                .map_or_else(|| "Percentile".to_owned(), |at| format!("Percentile {at}"));
            return (name, false);
        }
        other => (other, false),
    };
    (name.to_owned(), percent)
}

/// `value` with `decimals` digits after the point.
fn decimal(value: f64, decimals: usize) -> String {
    let text = fixed(value.abs(), decimals);
    if value < 0.0 && text.bytes().any(|digit| (b'1'..=b'9').contains(&digit)) {
        format!("-{text}")
    } else {
        text
    }
}

/// `value` in `digits` significant digits, without zeros at the end.
fn significant(value: f64, digits: usize) -> String {
    let rounded: f64 = format!("{value:.*e}", digits - 1).parse().unwrap_or(value);
    rounded.to_string()
}

/// A number as an end of the colour scale shows it (`formatHeat`).
fn full(value: f64, percent: bool) -> String {
    let size = value.abs();
    if percent {
        decimal(value, 1) + "%"
    } else if value == 0.0 {
        "0".to_owned()
    } else if !(1e-4..1e9).contains(&size) {
        format!("{value:.2e}")
    } else if size >= 999.95 {
        let whole = decimal(size, 0);
        let mut text = String::new();
        for (at, digit) in whole.char_indices() {
            if at > 0 && (whole.len() - at) % 3 == 0 {
                text.push(',');
            }
            text.push(digit);
        }
        if value < 0.0 { format!("-{text}") } else { text }
    } else if size >= 99.995 {
        decimal(value, 1)
    } else if size >= 9.9995 {
        decimal(value, 2)
    } else if size >= 0.99995 {
        decimal(value, 3)
    } else {
        significant(value, 4)
    }
}

/// A number short enough for a well (`formatShort`).
fn brief(value: f64, percent: bool) -> String {
    let size = value.abs();
    let scaled = |divisor: f64, unit: &str| {
        let part = value / divisor;
        decimal(part, if part.abs() >= 99.5 { 0 } else { 1 }) + unit
    };
    if percent {
        decimal(value, if size >= 99.95 { 0 } else { 1 })
    } else if size >= 999.5e6 {
        scaled(1e9, "G")
    } else if size >= 999.5e3 {
        scaled(1e6, "M")
    } else if size >= 9_999.5 {
        scaled(1e3, "k")
    } else if size >= 99.95 {
        decimal(value, 0)
    } else if size >= 9.995 {
        decimal(value, 1)
    } else {
        significant(value, 2)
    }
}

/// What the heading of a picture says.
struct Heading {
    title: Option<String>,
    what: String,
    population: String,
    percent: bool,
}

/// The room at the page's edges, in points.
const MARGIN: f64 = 24.0;
/// The room for the rows' letters, and for the columns' numbers.
const AXIS: f64 = 18.0;
/// The length and the height of the colour scale.
const SCALE: [f64; 2] = [220.0, 11.0];
/// The steps the colour scale is drawn in.
const SCALE_STEPS: u32 = 128;
const INK: [u8; 3] = [0, 0, 0];
const SOFT: [u8; 3] = [90, 90, 90];
const FAINT: [u8; 3] = [205, 208, 210];

/// Whether dark letters read on a colour, as on the screen.
fn dark_letters([r, g, b]: [u8; 3]) -> bool {
    0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b) > 140.0
}

/// The page: the heading, the plate of 96 or 384 wells and the scale.
fn page(
    wells: &[&HeatmapCell],
    heading: &Heading,
    [low, high]: [f64; 2],
    ramp: &Ramp,
    middle: bool,
) -> Scene {
    let large = wells
        .iter()
        .any(|cell| cell.row >= Some(8) || cell.column >= Some(12));
    let (rows, columns, pitch, side) = if large {
        (16u32, 24u32, 24.0, 22.0)
    } else {
        (8, 12, 44.0, 39.0)
    };
    let shape = if large { Shape::Rectangle } else { Shape::Ellipse };
    let width = 2.0 * MARGIN + AXIS + f64::from(columns) * pitch;
    let room = width - 2.0 * MARGIN;
    let mut items = Vec::new();
    let label = |x: f64, y: f64, text: String, size: f64, anchor: f64, color: [u8; 3], room: f64| {
        SceneItem::Label(LabelScene {
            x,
            y,
            text,
            size,
            anchor,
            color,
            room,
        })
    };

    let mut y = MARGIN;
    if let Some(title) = &heading.title {
        y += 12.0;
        items.push(label(MARGIN, y, title.clone(), 14.0, 0.0, INK, room));
        y += 6.0;
    }
    y += 11.0;
    items.push(label(MARGIN, y, heading.what.clone(), 12.0, 0.0, INK, room));
    y += 14.0;
    items.push(label(
        MARGIN,
        y,
        heading.population.clone(),
        10.0,
        0.0,
        SOFT,
        room,
    ));
    y += 14.0;

    let (left, top) = (MARGIN + AXIS, y + AXIS);
    let centre = |at: u32| (f64::from(at) + 0.5) * pitch;
    for column in 0..columns {
        items.push(label(
            left + centre(column),
            top - 6.0,
            (column + 1).to_string(),
            9.0,
            0.5,
            SOFT,
            pitch,
        ));
    }
    for row in 0..rows {
        let letter = char::from(b'A' + row as u8).to_string();
        items.push(label(
            MARGIN + 5.0,
            top + centre(row) + 3.2,
            letter,
            9.0,
            0.5,
            SOFT,
            pitch,
        ));
        for column in 0..columns {
            let cell = wells
                .iter()
                .find(|cell| cell.row == Some(row) && cell.column == Some(column));
            let value = cell.and_then(|cell| cell.value);
            // A plate whose wells all hold one value is in the middle of the scale.
            let fill = value.map(|value| {
                ramp.at(if high > low {
                    (value - low) / (high - low)
                } else {
                    0.5
                })
            });
            let (x, y) = (left + centre(column), top + centre(row));
            items.push(SceneItem::Shape(ShapeScene {
                x: x - side / 2.0,
                y: y - side / 2.0,
                width: side,
                height: side,
                shape,
                fill,
                // A sample without a value has a darker ring than an empty well.
                line: match (cell, fill) {
                    (Some(_), Some(_)) => None,
                    (Some(_), None) => Some((SOFT, 0.75)),
                    (None, _) => Some((FAINT, 0.5)),
                },
            }));
            if large || cell.is_none() {
                continue;
            }
            let color = match fill {
                Some(fill) if !dark_letters(fill) => [255, 255, 255],
                _ => INK,
            };
            let text = value.map_or_else(|| "–".to_owned(), |value| brief(value, heading.percent));
            items.push(label(x, y + 3.2, text, 9.0, 0.5, color, side));
        }
    }

    let y = top + f64::from(rows) * pitch + 14.0;
    let [long, tall] = SCALE;
    for step in 0..SCALE_STEPS {
        let start = f64::from(step) / f64::from(SCALE_STEPS);
        items.push(SceneItem::Shape(ShapeScene {
            x: left + start * long,
            y,
            // Each step runs on to the end and the next one covers it, so
            // that no white line shows between two of them.
            width: (1.0 - start) * long,
            height: tall,
            shape: Shape::Rectangle,
            fill: Some(ramp.at(f64::from(step) / f64::from(SCALE_STEPS - 1))),
            line: None,
        }));
    }
    let below = y + tall + 11.0;
    let mut end = |at: f64, value: f64| {
        let text = full(value, heading.percent);
        items.push(label(left + at * long, below, text, 9.0, at, SOFT, long / 3.0));
    };
    end(0.0, low);
    if middle {
        end(0.5, (low + high) / 2.0);
    }
    end(1.0, high);
    Scene {
        width,
        height: below + MARGIN,
        items,
    }
}

impl Session {
    /// The parameter as a heading names it: its label with its short name.
    fn heading_parameter(&self, samples: &[u64], name: &str) -> String {
        samples
            .iter()
            .filter_map(|id| self.parameter_rows(*id).ok())
            .find_map(|rows| rows.into_iter().find(|row| row.name == name))
            .and_then(|row| row.label)
            .map(|label| label.trim().to_owned())
            .filter(|label| !label.is_empty() && label != name)
            .map_or_else(|| name.to_owned(), |label| format!("{label} ({name})"))
    }

    /// Writes a plate heat map to a picture file.
    pub fn export_plate(&self, arguments: &PlateExportArgs) -> Result<ExportReport, AppError> {
        let dpi = checked_dpi(arguments.dpi)?;
        let (path, format) = checked_path(&arguments.file)?;
        let key = arguments.colors.as_deref().unwrap_or(SCHEME_KEYS[0]);
        let ramp = Ramp::new(key, arguments.reversed)?;
        let HeatmapReply { cells, low, high } = self.plate_heatmap(&arguments.map)?;
        let (Some(low), Some(high)) = (low, high) else {
            let why = cells.iter().find_map(|cell| cell.problem.clone());
            return Err(AppError::invalid(
                format!(
                    "No sample has a value, so there is no heat map to save. {}",
                    why.unwrap_or_default()
                )
                .trim_end(),
            ));
        };

        // The first sample of a well is the one shown, as on the screen.
        let mut wells: Vec<&HeatmapCell> = Vec::new();
        let (mut unplaced, mut hidden, mut blank) = (0usize, 0usize, 0usize);
        for cell in &cells {
            if cell.row.is_none() || cell.column.is_none() {
                unplaced += 1;
            } else if wells
                .iter()
                .any(|shown| (shown.row, shown.column) == (cell.row, cell.column))
            {
                hidden += 1;
            } else {
                blank += usize::from(cell.value.is_none());
                wells.push(cell);
            }
        }
        if wells.is_empty() {
            return Err(AppError::invalid(
                "None of these samples names a well, so there is no plate to draw.",
            ));
        }
        let counted = |count: usize, one: &str, many: &str| {
            (count > 0).then(|| format!("{count} {}", if count == 1 { one } else { many }))
        };
        let warnings = [
            counted(
                hidden,
                "sample shares a well with another and is not shown.",
                "samples share a well with another and are not shown.",
            ),
            counted(
                unplaced,
                "sample names no well and is not shown.",
                "samples name no well and are not shown.",
            ),
            counted(blank, "well has no value.", "wells have no value."),
        ]
        .into_iter()
        .flatten()
        .collect();

        let of = &arguments.map.of;
        let (stat, percent) = named(of);
        let what = match &of.parameter {
            Some(name) => format!(
                "{stat} of {}",
                self.heading_parameter(&arguments.map.samples, name)
            ),
            None => stat,
        };
        let heading = Heading {
            title: arguments
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .map(str::to_owned),
            population: if of.path.is_empty() {
                "All events".to_owned()
            } else {
                of.path.join(" / ")
            },
            what,
            percent,
        };
        let scene = page(&wells, &heading, [low, high], &ramp, key == "blue-red");
        let name = heading.title.as_deref().unwrap_or(&heading.what);
        let (width, height, bytes) = write_image(&scene, dpi, format, &path, name)?;
        Ok(ExportReport {
            path,
            format,
            width,
            height,
            bytes,
            warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Ramp, SCHEME_KEYS, brief, full, stops};

    /// The screen's own schemes. They are written in TypeScript, so the two
    /// lists can only be kept the same by a test.
    const SCREEN: &str = include_str!("../../../app/src/ui/heatmap/schemes.ts");
    const PLOTS: &str = include_str!("../../../app/src/plot/colormap.ts");

    #[test]
    fn the_colours_are_those_of_the_screen() {
        let keys: Vec<&str> = SCREEN
            .split("key: \"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect();
        assert_eq!(keys, SCHEME_KEYS);
        for key in SCHEME_KEYS {
            let stops = stops(key).unwrap();
            let list = format!("[\"{}\"]", stops.join("\", \""));
            // The part of the file about this scheme, or the shared lists.
            let own = SCREEN.split(&format!("key: \"{key}\"")).nth(1).unwrap();
            let own = own.split("key: \"").next().unwrap();
            let light = own.contains(&format!("light: {list}"));
            let shared = match key {
                "teal" => own.contains("RAMP_STOPS") && PLOTS.contains(&format!("light: {list}")),
                "viridis" => own.contains("light: VIRIDIS") && SCREEN.contains(&format!("VIRIDIS = {list}")),
                "magma" => own.contains("light: MAGMA") && SCREEN.contains(&format!("MAGMA = {list}")),
                _ => false,
            };
            assert!(light || shared, "{key}");
            let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
            let ramp = Ramp::new(key, false).unwrap();
            assert_eq!(hex(ramp.at(0.0)), stops[0]);
            assert_eq!(hex(ramp.at(1.0)), *stops.last().unwrap());
            assert_eq!(Ramp::new(key, true).unwrap().at(0.0), ramp.at(1.0));
        }
        assert!(Ramp::new("pink", false).is_err());
    }

    #[test]
    fn numbers_read_as_on_the_screen() {
        // The cases of app/tests/plate.test.ts, and the borders between forms.
        assert_eq!(full(12.345, true), "12.3%");
        assert_eq!(full(12_345.6, false), "12,346");
        assert_eq!(full(-1_234_567.0, false), "-1,234,567");
        assert_eq!(full(0.0, false), "0");
        assert_eq!(full(2.5e9, false), "2.50e9");
        assert_eq!(full(123.456, false), "123.5");
        assert_eq!(full(12.3456, false), "12.35");
        assert_eq!(full(1.5, false), "1.500");
        assert_eq!(full(0.012_345, false), "0.01235");
        assert_eq!(brief(12_345.6, false), "12.3k");
        assert_eq!(brief(4_560_000.0, false), "4.6M");
        assert_eq!(brief(523.4, false), "523");
        assert_eq!(brief(52.35, false), "52.4");
        assert_eq!(brief(0.0123, false), "0.012");
        assert_eq!(brief(-0.04, true), "0.0");
        assert_eq!(brief(100.0, true), "100");
        assert_eq!(brief(45.67, true), "45.7");
    }
}
