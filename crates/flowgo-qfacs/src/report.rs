//! Writes the results workbook, sheet for sheet as `qfacs/report.py` does: Summary, Plots,
//! Method, Fits, Wells, Beads, Samples and Issues, with the plots' data on a hidden sheet.
//!
//! The Wells and Beads sheets hold live Excel formulas, so each number can be traced from the
//! PE gMFI to the specific ABC; each formula also carries the value FlowGo computed, so the
//! file reads the same before Excel recalculates it.

use std::collections::BTreeMap;
use std::path::Path;

use rust_xlsxwriter::{
    Chart, ChartLegendPosition, ChartLine, ChartLineDashType, ChartMarker, ChartMarkerType, ChartSolidFill,
    ChartType, Color, ConditionalFormatFormula, Format, FormatAlign, FormatBorder, Formula, Note, Workbook,
    Worksheet, XlsxError,
};

use crate::analysis::{CROSS_TOL, NS_SHARE_MAX, Results, WellResult};
use crate::calc::{BEAD_LABELS, Model};
use crate::setup::{Level, Reagent, Role, Setup};

/// What the report says about where its numbers came from.
#[derive(Debug, Clone, Default)]
pub struct ReportInfo {
    /// The program and version, e.g. "FlowGo 0.1.0".
    pub program: String,
    /// When the analysis ran, as text.
    pub created: String,
    /// Where the setup came from (workbook or workspace name).
    pub source: String,
    /// Bead run → the sample its bead gMFIs came from.
    pub bead_samples: BTreeMap<String, String>,
    /// Sample name → its file name.
    pub files: BTreeMap<String, String>,
    /// One line per sample considered: (sample, plate, well, how it was used).
    pub samples: Vec<[String; 4]>,
}

const HDR_FILL: &str = "1F3864";
const RED: &str = "FFC7CE";
const GRN: &str = "C6EFCE";

/// Three significant figures, as `sig3` in report.py.
pub fn sig3(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let digits = 2 - v.abs().log10().floor() as i32;
    let scale = 10f64.powi(digits);
    (v * scale).round() / scale
}

fn flag_text(flags: &[String]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for f in flags {
        if !seen.contains(&f.as_str()) {
            seen.push(f);
        }
    }
    if seen.is_empty() {
        "OK".to_owned()
    } else {
        seen.join("; ")
    }
}

fn col_letter(mut col: u16) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

fn header_format() -> Format {
    Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(HDR_FILL)
        .set_border(FormatBorder::Thin)
        .set_text_wrap()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
}

fn header(ws: &mut Worksheet, row: u32, labels: &[&str], widths: &[f64]) -> Result<(), XlsxError> {
    let fmt = header_format();
    for (j, label) in labels.iter().enumerate() {
        ws.write_string_with_format(row, j as u16, *label, &fmt)?;
    }
    ws.set_row_height(row, 32)?;
    for (j, w) in widths.iter().enumerate() {
        ws.set_column_width(j as u16, *w)?;
    }
    Ok(())
}

/// A cell value.
enum V {
    S(String),
    N(f64),
    F(String, Option<f64>),
    E,
}

fn n(v: Option<f64>) -> V {
    v.filter(|v| v.is_finite()).map_or(V::E, V::N)
}

fn s(v: impl Into<String>) -> V {
    V::S(v.into())
}

fn put(ws: &mut Worksheet, row: u32, col: u16, v: &V, fmt: &Format) -> Result<(), XlsxError> {
    match v {
        V::S(t) if t.is_empty() => {
            ws.write_blank(row, col, fmt)?;
        }
        V::S(t) => {
            ws.write_string_with_format(row, col, t, fmt)?;
        }
        V::N(x) => {
            ws.write_number_with_format(row, col, *x, fmt)?;
        }
        V::F(f, result) => {
            let mut formula = Formula::new(f);
            if let Some(r) = result.filter(|r| r.is_finite()) {
                formula = formula.set_result(r.to_string());
            }
            ws.write_formula_with_format(row, col, formula, fmt)?;
        }
        V::E => {
            ws.write_blank(row, col, fmt)?;
        }
    }
    Ok(())
}

/// The fits by cell line and antibody, in the order the fits come: (line, antibody) → (isotype, NS).
type Pairs<'a> = Vec<((&'a str, &'a str), [Option<&'a crate::FitRow>; 2])>;

fn pairs(res: &Results) -> Pairs<'_> {
    let mut out: Pairs<'_> = Vec::new();
    for f in &res.fits {
        let key = (f.cell_line.as_str(), f.reagent.as_str());
        let slot = usize::from(f.model == Model::Ns);
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v[slot] = Some(f),
            None => {
                let mut v = [None, None];
                v[slot] = Some(f);
                out.push((key, v));
            }
        }
    }
    out
}

/// Writes the results workbook.
pub fn write_results(setup: &Setup, res: &Results, info: &ReportInfo, path: &Path) -> Result<(), XlsxError> {
    let mut wb = Workbook::new();
    let mut summary = Worksheet::new();
    summary_sheet(&mut summary, setup, res, info)?;
    wb.push_worksheet(summary);
    if !res.fits.is_empty() {
        let mut plots = Worksheet::new();
        plots_sheet(&mut plots, res)?;
        wb.push_worksheet(plots);
    }
    let mut method = Worksheet::new();
    method_sheet(&mut method, res)?;
    wb.push_worksheet(method);
    let mut fits = Worksheet::new();
    fits_sheet(&mut fits, setup, res)?;
    wb.push_worksheet(fits);
    let mut wells = Worksheet::new();
    wells_sheet(&mut wells, setup, res, info)?;
    wb.push_worksheet(wells);
    let mut beads = Worksheet::new();
    beads_sheet(&mut beads, res, info)?;
    wb.push_worksheet(beads);
    let mut samples = Worksheet::new();
    samples_sheet(&mut samples, info)?;
    wb.push_worksheet(samples);
    let mut issues = Worksheet::new();
    issues_sheet(&mut issues, res)?;
    wb.push_worksheet(issues);
    if !res.fits.is_empty() {
        let mut data = Worksheet::new();
        plot_data_sheet(&mut data, res)?;
        wb.push_worksheet(data);
    }
    wb.save(path)
}

fn summary_sheet(
    ws: &mut Worksheet,
    setup: &Setup,
    res: &Results,
    info: &ReportInfo,
) -> Result<(), XlsxError> {
    ws.set_name("Summary")?;
    let title = Format::new().set_bold().set_font_size(14);
    let grey = Format::new().set_italic().set_font_color("808080");
    let warn = Format::new().set_bold().set_font_color("C00000");
    let bold = Format::new().set_bold();
    let big = Format::new().set_bold().set_font_size(12);
    ws.write_string_with_format(
        0,
        0,
        format!("Antigens per cell: {}", setup.experiment.experiment_id),
        &title,
    )?;
    ws.write_string_with_format(
        1,
        0,
        "Antigens/cell = fitted Bmax × valency (3 significant figures), by both methods. Isotype subtracted: \
         one-site fit after subtracting the matched isotype. NS fit: total-binding fit Bmax·C/(Kd+C) + NS·C, no \
         isotype. Details on Fits and Method. ND = no specific binding. Flags are QC notes; no values were excluded.",
        &grey,
    )?;
    let mut r = 2u32;
    for c in &res.beads {
        let lot = setup
            .beads
            .iter()
            .find(|b| b.bead_run == c.bead_run)
            .map(|b| b.kit_lot.as_str())
            .filter(|l| !l.is_empty())
            .unwrap_or("?");
        let text = format!(
            "Bead run {} (lot {lot}): {}, slope {:.4}, R² {:.5}",
            c.bead_run, c.qc, c.slope, c.r2
        );
        if c.qc == "PASS" {
            ws.write_string(r, 0, text)?;
        } else {
            ws.write_string_with_format(r, 0, text, &warn)?;
        }
        r += 1;
    }
    if setup.experiment.fixed_after_staining {
        ws.write_string_with_format(
            r,
            0,
            "Cells fixed after staining: BD lists fixation as a factor that can affect quantitation.",
            &warn,
        )?;
        r += 1;
    }
    let errors = res.issues.iter().filter(|i| i.level == Level::Error).count();
    if errors > 0 {
        ws.write_string_with_format(
            r,
            0,
            format!("{errors} setup/data error(s): see the Issues sheet. No results were calculated."),
            &warn,
        )?;
        return Ok(());
    }
    r += 1;
    let pairs = pairs(res);
    let mut lines: Vec<&str> = Vec::new();
    let mut abs: Vec<&str> = Vec::new();
    for f in &res.fits {
        if !lines.contains(&f.cell_line.as_str()) {
            lines.push(&f.cell_line);
        }
        if !abs.contains(&f.reagent.as_str()) {
            abs.push(&f.reagent);
        }
    }
    let na = abs.len() as u16;
    let get = |line: &str, ab: &str| pairs.iter().find(|(k, _)| *k == (line, ab)).map(|(_, v)| *v);
    let hdr = header_format();
    let boxed = Format::new()
        .set_border(FormatBorder::Thin)
        .set_align(FormatAlign::Right);
    let flag_fmt = Format::new()
        .set_border(FormatBorder::Thin)
        .set_text_wrap()
        .set_align(FormatAlign::Top);
    let red = Format::new().set_background_color(RED);
    let grn = Format::new().set_background_color(GRN);

    type CellFn<'a> = &'a dyn Fn(&[Option<&crate::FitRow>; 2]) -> V;
    type FlagFn<'a> = &'a dyn Fn(&[Option<&crate::FitRow>; 2]) -> String;
    let table = |ws: &mut Worksheet,
                 r: u32,
                 title: &str,
                 cell: CellFn<'_>,
                 num: &str,
                 flag: Option<FlagFn<'_>>|
     -> Result<u32, XlsxError> {
        ws.write_string_with_format(r, 0, title, &big)?;
        if flag.is_some() {
            ws.write_string_with_format(r, na + 2, "Flags", &big)?;
        }
        let hr = r + 1;
        ws.write_string_with_format(hr, 0, "Cell line", &hdr)?;
        for (j, a) in abs.iter().enumerate() {
            ws.write_string_with_format(hr, 1 + j as u16, *a, &hdr)?;
        }
        ws.set_row_height(hr, 32)?;
        if flag.is_some() {
            ws.write_string_with_format(hr, na + 2, "Cell line", &hdr)?;
            for (j, a) in abs.iter().enumerate() {
                ws.write_string_with_format(hr, na + 3 + j as u16, *a, &hdr)?;
            }
        }
        let first = hr + 1;
        let fmt = boxed.clone().set_num_format(num);
        for (i, line) in lines.iter().enumerate() {
            let rr = first + i as u32;
            ws.write_string_with_format(rr, 0, *line, &bold)?;
            if flag.is_some() {
                ws.write_string_with_format(rr, na + 2, *line, &bold)?;
            }
            for (j, a) in abs.iter().enumerate() {
                let pair = get(line, a);
                let v = pair.map_or(V::E, |p| cell(&p));
                put(ws, rr, 1 + j as u16, &v, &fmt)?;
                if let Some(flag) = flag {
                    let text = pair.map(|p| flag(&p)).unwrap_or_default();
                    put(ws, rr, na + 3 + j as u16, &s(text), &flag_fmt)?;
                }
            }
        }
        let last = first + lines.len().max(1) as u32 - 1;
        if flag.is_some() && na > 0 {
            let tl = format!("{}{}", col_letter(na + 3), first + 1);
            ws.add_conditional_format(
                first,
                na + 3,
                last,
                2 * na + 2,
                &ConditionalFormatFormula::new()
                    .set_rule(format!("={tl}=\"OK\"").as_str())
                    .set_format(&grn),
            )?;
            ws.add_conditional_format(
                first,
                na + 3,
                last,
                2 * na + 2,
                &ConditionalFormatFormula::new()
                    .set_rule(format!("=AND({tl}<>\"OK\",{tl}<>\"\")").as_str())
                    .set_format(&red),
            )?;
        }
        Ok(last + 2)
    };
    let value = |slot: usize| {
        move |p: &[Option<&crate::FitRow>; 2]| -> V {
            match p[slot] {
                None => s("no isotype"),
                Some(f) if f.fit.nd => s("ND"),
                Some(f) => f.antigens.map_or(s("not fitted"), |a| V::N(sig3(a))),
            }
        }
    };
    let flags = |slot: usize| {
        move |p: &[Option<&crate::FitRow>; 2]| -> String {
            p[slot].map_or("no isotype data: see NS fit".to_owned(), |f| flag_text(&f.flags))
        }
    };
    let ratio = |p: &[Option<&crate::FitRow>; 2]| -> V {
        p[1].and_then(|f| f.ns_vs_iso)
            .map_or(s("-"), |v| V::N((v * 100.0).round() / 100.0))
    };
    let (v0, f0, v1, f1) = (value(0), flags(0), value(1), flags(1));
    r = table(
        ws,
        r,
        "Antigens per cell: isotype subtracted",
        &v0,
        "#,##0",
        Some(&f0),
    )?;
    r = table(
        ws,
        r,
        "Antigens per cell: NS fit (no isotype subtraction)",
        &v1,
        "#,##0",
        Some(&f1),
    )?;
    r = table(ws, r, "NS fit ÷ isotype subtracted", &ratio, "0.00", None)?;
    ws.set_column_width(0, 16)?;
    for j in 1..=na {
        ws.set_column_width(j, 13)?;
    }
    ws.set_column_width(na + 1, 3)?;
    ws.set_column_width(na + 2, 16)?;
    for j in (na + 3)..(2 * na + 3) {
        ws.set_column_width(j, 36)?;
    }
    ws.write_string_with_format(
        r,
        0,
        format!("{}, {}, setup: {}", info.program, info.created, info.source),
        &Format::new().set_font_color("808080"),
    )?;
    Ok(())
}

fn method_sheet(ws: &mut Worksheet, res: &Results) -> Result<(), XlsxError> {
    ws.set_name("Method")?;
    let st = &res.settings;
    let mut no_iso: Vec<&str> = res
        .fits
        .iter()
        .filter(|f| f.model == Model::Ns && res.fit(&f.cell_line, &f.reagent, Model::Isotype).is_none())
        .map(|f| f.reagent.as_str())
        .collect();
    no_iso.sort_unstable();
    no_iso.dedup();
    let title = Format::new().set_bold().set_font_size(14).set_text_wrap();
    let h = Format::new()
        .set_bold()
        .set_font_size(12)
        .set_font_color("1F3864")
        .set_text_wrap();
    let b = Format::new().set_bold().set_text_wrap();
    let g = Format::new()
        .set_italic()
        .set_font_color("808080")
        .set_text_wrap();
    let plain = Format::new().set_text_wrap().set_align(FormatAlign::Top);
    let lines: Vec<(String, Option<&Format>)> = vec![
        ("How antigens per cell are calculated".into(), Some(&title)),
        ("Each step names the sheet and columns where its numbers are. Nothing is excluded automatically: QC problems become flags.".into(), None),
        (String::new(), None),
        ("1. Bead curve (Beads sheet)".into(), Some(&h)),
        ("The four Quantibrite PE bead peaks (gMFI, column E) are matched to the lot's PE molecules per bead (column D).".into(), None),
        ("A straight line is fitted on log scales: log10(gMFI) = slope × log10(PE/bead) + intercept (columns J, K).".into(), None),
        (format!("QC: R² (column L) must be at least {}, and each bead must back-calculate to 80-120 % of its lot value (column I). Otherwise every result on that plate is flagged.", g_fmt(st.bead_r2_min)), None),
        (String::new(), None),
        ("2. PE molecules per cell (Wells sheet)".into(), Some(&h)),
        ("PE gMFI of the live gate (column K) is converted with the bead curve: PE/cell = 10^((log10 gMFI − intercept) / slope) (column L).".into(), None),
        (format!("Wells with fewer than {} live events (column J) are flagged; gMFI outside the bead range is flagged as extrapolated.", g_fmt(st.min_live_events)), None),
        (String::new(), None),
        ("3. Background (Wells sheet)".into(), Some(&h)),
        ("The no-antibody wells (cells + buffer) of the same plate row are averaged (column M) and subtracted: Net PE/cell = PE/cell − no-antibody PE/cell (column R). This removes autofluorescence.".into(), None),
        (String::new(), None),
        ("4. Antibodies bound per cell, ABC (Wells sheet)".into(), Some(&h)),
        ("ABC = Net PE/cell ÷ F/P (column N), where F/P = PE molecules per antibody from the Reagents sheet (column S). A blank F/P is taken as 1 and flagged.".into(), None),
        (String::new(), None),
        ("5. Non-specific binding: two methods, both reported for every antibody (Fits sheet, column Fit model)".into(), Some(&h)),
        ("Isotype subtracted:".into(), Some(&b)),
        ("   The matched isotype's ABC at the same concentration (column O; interpolated on log concentration when concentrations differ) is subtracted: Specific ABC = ABC − isotype ABC (column P).".into(), None),
        ("   Then the one-site fit: Specific ABC = Bmax × C / (Kd + C).".into(), None),
        ("NS fit:".into(), Some(&b)),
        ("   No isotype is subtracted. Total binding (ABC, column N) is fitted instead: ABC = Bmax × C / (Kd + C) + NS × C, with Bmax, Kd and NS all ≥ 0.".into(), None),
        ("   NS × C is the non-specific signal, which rises linearly with antibody concentration. This needs top doses well past saturation (ideally ≥ 10 × Kd).".into(), None),
        ("The two are never combined: subtracting the isotype and also fitting NS would remove the background twice.".into(), None),
        ("A blank 'Matched isotype' uses the only isotype control run on that cell line, and says so in the flags.".into(), None),
        (format!("An antibody with no isotype to use, or whose isotype has no data, gets the NS fit only and is flagged{}", if no_iso.is_empty() { " (none in this experiment).".to_owned() } else { format!(" (here: {}).", no_iso.join(", ")) }), None),
        (String::new(), None),
        ("6. Fit and antigens per cell (Fits sheet: one row per cell line × antibody × fit model)".into(), Some(&h)),
        ("Points from replicate plates are pooled per cell line × antibody. The fit is least squares; for a given Kd the best Bmax (and NS) is exact, so only Kd is searched.".into(), None),
        ("Antigens/cell = Bmax × valency (blank valency = 1, so antigens/cell = ABC). Kd in nM uses the MW (blank = 150 kDa).".into(), None),
        ("95 % confidence intervals come from the fit's standard errors (Bmax, Kd and, on NS rows, NS).".into(), None),
        ("Summary shows both results per cell line × antibody and their ratio (NS fit ÷ isotype subtracted).".into(), None),
        (String::new(), None),
        ("7. Flags (Summary and Fits sheets)".into(), Some(&h)),
        (format!("Not saturated: top conc below {} × Kd, so Bmax is extrapolated. Poor fit: R² < 0.9. Imprecise Bmax: SE > 25 % of Bmax.", g_fmt(st.saturation_k)), None),
        ("ND: no specific binding (Bmax ≤ 0 or its CI reaches 0).".into(), None),
        (format!("NS fit only: Kd below the lowest or above the top dose; non-specific > {:.0}% of the top-dose signal.", NS_SHARE_MAX * 100.0), None),
        (format!("Both rows: the two methods differ by > {:.0}%, or one gives a value where the other is ND.", CROSS_TOL * 100.0), None),
        ("Also flagged: missing or mismatched isotype, F/P assumed 1, low events, missing wells, bead QC, top dose above the High bead.".into(), None),
        (String::new(), None),
        ("Setup and data problems are listed on the Issues sheet.".into(), Some(&g)),
    ];
    for (i, (text, fmt)) in lines.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        ws.write_string_with_format(i as u32, 0, text, fmt.unwrap_or(&plain))?;
    }
    ws.set_column_width(0, 130)?;
    Ok(())
}

/// A number as Python's `{:g}` writes it for these settings.
fn g_fmt(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn fits_sheet(ws: &mut Worksheet, setup: &Setup, res: &Results) -> Result<(), XlsxError> {
    ws.set_name("Fits")?;
    let (n0, k3, r4, pct) = ("#,##0", "0.000", "0.0000", "0%");
    let cols: [(&str, f64, &str); 33] = [
        ("Cell line", 12.0, ""),
        ("Antibody", 11.0, ""),
        ("Fit model", 16.0, ""),
        ("Target", 14.0, ""),
        ("Clone", 10.0, ""),
        ("Catalog #", 12.0, ""),
        ("Lot #", 10.0, ""),
        ("F/P", 7.0, ""),
        ("Valency", 8.0, ""),
        ("Plates", 9.0, ""),
        ("n points", 7.0, ""),
        ("Antigens/cell", 12.0, n0),
        ("Bmax (ABC)", 12.0, n0),
        ("Bmax 95% CI low", 12.0, n0),
        ("Bmax 95% CI high", 12.0, n0),
        ("Kd (µg/mL)", 10.0, k3),
        ("Kd 95% CI low", 10.0, k3),
        ("Kd 95% CI high", 10.0, k3),
        ("Kd (nM)", 9.0, k3),
        ("R²", 8.0, r4),
        ("Top conc (µg/mL)", 10.0, k3),
        ("Top conc / Kd", 9.0, k3),
        ("Specific ABC at top conc", 12.0, n0),
        ("Saturation", 30.0, ""),
        ("Status", 10.0, ""),
        ("Flags", 60.0, ""),
        ("NS (ABC per µg/mL)", 11.0, n0),
        ("NS 95% CI low", 11.0, n0),
        ("NS 95% CI high", 11.0, n0),
        ("Non-specific ABC at top conc", 12.0, n0),
        ("Non-specific share at top conc", 11.0, pct),
        ("Other model antigens/cell", 12.0, n0),
        ("NS fit ÷ isotype subtracted", 11.0, "0.00"),
    ];
    let labels: Vec<&str> = cols.iter().map(|c| c.0).collect();
    let widths: Vec<f64> = cols.iter().map(|c| c.1).collect();
    header(ws, 0, &labels, &widths)?;
    let note = |t: &str| Note::new(t).set_author("FlowGo");
    ws.insert_note(0, 2, &note("Isotype subtracted: one-site fit of ABC − isotype ABC. NS fit: Bmax·C/(Kd+C) + NS·C on ABC, no isotype. Every antibody has both rows; without isotype data only the NS fit row."))?;
    ws.insert_note(0, 22, &note("Isotype subtracted: ABC − isotype ABC at the top conc. NS fit: the fitted saturable part Bmax·C/(Kd+C) at the top conc."))?;
    ws.insert_note(0, 31, &note("Antigens/cell from the other fit model for the same cell line and antibody (its own row has the details)."))?;
    let formats: Vec<Format> = cols
        .iter()
        .map(|c| {
            let f = Format::new().set_border(FormatBorder::Thin);
            if c.2.is_empty() { f } else { f.set_num_format(c.2) }
        })
        .collect();
    let empty = Reagent::default();
    for (i, f) in res.fits.iter().enumerate() {
        let g = setup.reagent(&f.reagent).unwrap_or(&empty);
        let fit = &f.fit;
        let nd = fit.nd;
        let ns_model = f.model == Model::Ns;
        let mut top_spec = f.top_specific;
        if ns_model {
            top_spec = match (nd, fit.bmax, fit.kd, f.top_conc) {
                (false, Some(b), Some(kd), Some(t)) if t != 0.0 => Some(b * t / (kd + t)),
                _ => None,
            };
        }
        let other = res.fit(
            &f.cell_line,
            &f.reagent,
            if ns_model { Model::Isotype } else { Model::Ns },
        );
        let ci = |c: Option<(f64, f64)>, k: usize| {
            if nd {
                None
            } else {
                c.map(|c| if k == 0 { c.0 } else { c.1 })
            }
        };
        let fp = match g.fp_ratio {
            Some(v) if v != 0.0 => V::N(v),
            _ if !g.is_isotype => s("1 (assumed)"),
            _ => V::E,
        };
        let vals = [
            s(&f.cell_line),
            s(&f.reagent),
            s(if ns_model { "NS fit" } else { "Isotype subtracted" }),
            s(&g.target),
            s(&g.clone),
            s(&g.catalog),
            s(&g.lot),
            fp,
            V::N(g.valency.filter(|v| *v != 0.0).unwrap_or(1.0)),
            s(f.plates.join(", ")),
            V::N(f.points.len() as f64),
            if nd { s("ND") } else { n(f.antigens.map(sig3)) },
            if nd { V::E } else { n(fit.bmax) },
            n(ci(fit.bmax_ci, 0)),
            n(ci(fit.bmax_ci, 1)),
            if nd { V::E } else { n(fit.kd) },
            n(ci(fit.kd_ci, 0)),
            n(ci(fit.kd_ci, 1)),
            if nd { V::E } else { n(f.kd_nm) },
            if nd { V::E } else { n(fit.r2) },
            n(f.top_conc),
            if nd {
                V::E
            } else {
                n(match (f.top_conc, fit.kd) {
                    (Some(t), Some(kd)) if kd != 0.0 => Some(t / kd),
                    _ => None,
                })
            },
            n(top_spec),
            s(&f.saturation),
            s(f.status()),
            s(flag_text(&f.flags)),
            if ns_model && !nd { n(fit.ns) } else { V::E },
            if ns_model && !nd {
                n(fit.ns_ci.map(|c| c.0))
            } else {
                V::E
            },
            if ns_model && !nd {
                n(fit.ns_ci.map(|c| c.1))
            } else {
                V::E
            },
            if nd { V::E } else { n(f.ns_top) },
            if nd { V::E } else { n(f.ns_share_top) },
            match other {
                Some(o) if o.fit.nd => s("ND"),
                Some(_) => n(f.cross_antigens.map(sig3)),
                None if ns_model => s("no isotype"),
                None => V::E,
            },
            n(f.ns_vs_iso),
        ];
        for (j, v) in vals.iter().enumerate() {
            put(ws, 1 + i as u32, j as u16, v, &formats[j])?;
        }
    }
    ws.set_freeze_panes(1, 3)?;
    ws.autofilter(0, 0, res.fits.len() as u32, cols.len() as u16 - 1)?;
    Ok(())
}

fn is_isotype(setup: &Setup, name: Option<&str>) -> bool {
    name.and_then(|n| setup.reagent(n)).is_some_and(|r| r.is_isotype)
}

fn wells_sheet(ws: &mut Worksheet, setup: &Setup, res: &Results, info: &ReportInfo) -> Result<(), XlsxError> {
    ws.set_name("Wells")?;
    let cols = [
        "Plate",
        "Well",
        "Cell line",
        "Reagent",
        "Conc (µg/mL)",
        "Role",
        "Point",
        "Sample",
        "Source file",
        "Live events",
        "PE gMFI",
        "PE/cell",
        "No-antibody PE/cell",
        "ABC",
        "Isotype ABC",
        "Specific ABC",
        "Flags",
        "Net PE/cell",
        "F/P used",
        "F/P used for isotype",
    ];
    header(
        ws,
        0,
        &cols,
        &[
            8.0, 6.0, 12.0, 10.0, 10.0, 9.0, 6.0, 18.0, 20.0, 9.0, 11.0, 11.0, 11.0, 11.0, 11.0, 11.0, 50.0,
            11.0, 9.0, 11.0,
        ],
    )?;
    let notes = [
        (
            11u16,
            "= 10^((LOG10(PE gMFI) − intercept) / slope), bead curve on the Beads sheet",
        ),
        (
            12,
            "= average PE/cell of the no-antibody well(s) of the same row (or cell line)",
        ),
        (13, "= Net PE/cell ÷ F/P used. Input of the NS fit."),
        (
            14,
            "= isotype Net PE/cell at the same concentration (interpolated on log10 conc when the concentrations differ) ÷ F/P used for isotype",
        ),
        (
            15,
            "= ABC − Isotype ABC. Input of the isotype-subtracted fit; blank when there is no isotype data (NS fit only)",
        ),
        (17, "= PE/cell − No-antibody PE/cell"),
        (
            18,
            "Input: F/P of the reagent from the setup workbook (1 when left blank)",
        ),
        (
            19,
            "Input: the isotype's F/P, or the antibody's F/P when the isotype's is blank",
        ),
    ];
    for (c, t) in notes {
        ws.insert_note(0, c, &Note::new(t).set_author("FlowGo"))?;
    }
    // Excel rows (from 1) of each well, and of the first Beads row of each bead run.
    let row_of = |i: usize| i as u32 + 2;
    let bead_row: BTreeMap<&str, u32> = res
        .beads
        .iter()
        .enumerate()
        .map(|(k, b)| (b.bead_run.as_str(), 2 + 4 * k as u32))
        .collect();
    let plate_run: BTreeMap<&str, &str> = setup
        .plates
        .iter()
        .map(|p| (p.plate_id.as_str(), p.bead_run.as_str()))
        .collect();
    // No-antibody wells by (plate, row) and (plate, cell line); isotype wells by (isotype, line, plate).
    let mut blank_rows: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
    let mut blank_lines: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
    let mut iso: BTreeMap<(&str, &str, &str), Vec<usize>> = BTreeMap::new();
    for (i, r) in res.wells.iter().enumerate() {
        let w = &r.well;
        if w.role == Role::Blank && r.pe.is_some() {
            blank_rows.entry((&w.plate_id, &w.row)).or_default().push(i);
            blank_lines
                .entry((&w.plate_id, &w.cell_line))
                .or_default()
                .push(i);
        }
        if r.net_pe.is_some() && is_isotype(setup, w.reagent.as_deref()) && w.conc_ug_ml > 0.0 {
            if let Some(name) = w.reagent.as_deref() {
                iso.entry((name, &w.cell_line, &w.plate_id)).or_default().push(i);
            }
        }
    }
    let avg = |rs: &[usize], col: &str| {
        format!(
            "AVERAGE({})",
            rs.iter()
                .map(|x| format!("{col}{}", row_of(*x)))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let iso_formula = |r: &WellResult, i: u32| -> Option<String> {
        let w = &r.well;
        let name = r.iso_name.as_deref()?;
        let rs: Vec<usize> = match iso.get(&(name, w.cell_line.as_str(), w.plate_id.as_str())) {
            Some(v) if !v.is_empty() => v.clone(),
            _ => iso
                .iter()
                .filter(|((n, line, _), _)| *n == name && *line == w.cell_line)
                .flat_map(|(_, v)| v.iter().copied())
                .collect(),
        };
        let mut by: Vec<(f64, Vec<usize>)> = Vec::new();
        for x in rs {
            let c = res.wells[x].well.conc_ug_ml;
            match by.iter_mut().find(|(k, _)| *k == c) {
                Some((_, v)) => v.push(x),
                None => by.push((c, vec![x])),
            }
        }
        by.sort_by(|a, b| a.0.total_cmp(&b.0));
        let first = by.first()?;
        let last = by.last()?;
        let c = w.conc_ug_ml;
        if c <= first.0 * (1.0 + 1e-9) {
            return Some(avg(&first.1, "R"));
        }
        if c >= last.0 * (1.0 - 1e-9) {
            return Some(avg(&last.1, "R"));
        }
        for pair in by.windows(2) {
            let ((x0, r0), (x1, r1)) = ((pair[0].0, &pair[0].1), (pair[1].0, &pair[1].1));
            if x0 <= c && c <= x1 {
                if (c - x0).abs() <= 1e-9 * x0 {
                    return Some(avg(r0, "R"));
                }
                if (c - x1).abs() <= 1e-9 * x1 {
                    return Some(avg(r1, "R"));
                }
                let e0 = format!("E{}", row_of(r0[0]));
                let e1 = format!("E{}", row_of(r1[0]));
                let (a0, a1) = (avg(r0, "R"), avg(r1, "R"));
                return Some(format!(
                    "({a0}+({a1}-{a0})*(LOG10(E{i})-LOG10({e0}))/(LOG10({e1})-LOG10({e0})))"
                ));
            }
        }
        Some(avg(&last.1, "R"))
    };
    let conc_fmt = Format::new().set_num_format("0.000");
    let int_fmt = Format::new().set_num_format("#,##0");
    let plain = Format::new();
    for (k, r) in res.wells.iter().enumerate() {
        let i = row_of(k);
        let w = &r.well;
        let reag = w.reagent.as_deref().and_then(|n| setup.reagent(n));
        let is_iso = reag.is_some_and(|g| g.is_isotype);
        let b = plate_run
            .get(w.plate_id.as_str())
            .and_then(|run| bead_row.get(run));
        let pe = match (r.pe, b) {
            (Some(_), Some(b)) => V::F(format!("=10^((LOG10(K{i})-Beads!$K${b})/Beads!$J${b})"), r.pe),
            _ => n(r.pe),
        };
        let (mut blank, mut net, mut abc, mut iso_abc, mut spec, mut fp, mut iso_fp) =
            (V::E, V::E, V::E, V::E, V::E, V::E, V::E);
        if w.role == Role::Titration && r.pe.is_some() {
            let bl = blank_rows
                .get(&(w.plate_id.as_str(), w.row.as_str()))
                .or_else(|| blank_lines.get(&(w.plate_id.as_str(), w.cell_line.as_str())));
            if let Some(bl) = bl {
                blank = V::F(format!("={}", avg(bl, "L")), r.blank_pe);
                net = V::F(format!("=L{i}-M{i}"), r.net_pe);
            } else {
                net = V::F(format!("=L{i}"), r.net_pe);
            }
            let fp_value = if is_iso {
                reag.and_then(|g| g.fp_ratio)
            } else {
                Some(reag.and_then(|g| g.fp_ratio).filter(|v| *v != 0.0).unwrap_or(1.0))
            };
            fp = n(fp_value);
            if r.abc.is_some() {
                abc = V::F(format!("=R{i}/S{i}"), r.abc);
            }
            if !is_iso && r.iso_abc.is_some() {
                let iso_fp_value = r
                    .iso_name
                    .as_deref()
                    .and_then(|n| setup.reagent(n))
                    .and_then(|g| g.fp_ratio)
                    .filter(|v| *v != 0.0)
                    .or(fp_value);
                iso_fp = n(iso_fp_value);
                if let Some(f) = iso_formula(r, i) {
                    iso_abc = V::F(format!("={f}/T{i}"), r.iso_abc);
                    spec = V::F(format!("=N{i}-O{i}"), r.specific);
                }
            }
        }
        let sample = r.sample.clone().unwrap_or_default();
        let file = info.files.get(&sample).cloned().unwrap_or_default();
        let vals = [
            s(&w.plate_id),
            s(&w.well),
            s(&w.cell_line),
            s(w.reagent.clone().unwrap_or_default()),
            V::N(w.conc_ug_ml),
            s(match w.role {
                Role::Titration => "titration",
                Role::Blank => "blank",
            }),
            n(w.point.map(f64::from)),
            s(sample),
            s(file),
            n(r.count),
            n(r.gmfi),
            pe,
            blank,
            abc,
            iso_abc,
            spec,
            s(flag_text(&r.flags)),
            net,
            fp,
            iso_fp,
        ];
        for (j, v) in vals.iter().enumerate() {
            let fmt = match j {
                4 => &conc_fmt,
                9..=15 | 17 => &int_fmt,
                _ => &plain,
            };
            put(ws, i - 1, j as u16, v, fmt)?;
        }
    }
    ws.set_freeze_panes(1, 2)?;
    ws.autofilter(0, 0, res.wells.len() as u32, 19)?;
    Ok(())
}

fn beads_sheet(ws: &mut Worksheet, res: &Results, info: &ReportInfo) -> Result<(), XlsxError> {
    ws.set_name("Beads")?;
    let cols = [
        "Bead run",
        "Source file",
        "Level",
        "PE/bead (lot)",
        "gMFI",
        "log10 PE",
        "log10 gMFI",
        "Back-calc. PE/bead",
        "% recovery",
        "Slope",
        "Intercept",
        "R²",
        "QC",
    ];
    header(
        ws,
        0,
        &cols,
        &[
            9.0, 22.0, 10.0, 12.0, 10.0, 9.0, 9.0, 13.0, 10.0, 9.0, 9.0, 9.0, 40.0,
        ],
    )?;
    let fmt_for = |j: usize| match j {
        3 | 4 | 7 => Format::new().set_num_format("#,##0"),
        8 => Format::new().set_num_format("0.0%"),
        11 => Format::new().set_num_format("0.00000"),
        5 | 6 | 9 | 10 => Format::new().set_num_format("0.0000"),
        _ => Format::new(),
    };
    let mut r = 2u32; // Excel row, from 1
    for c in &res.beads {
        let (a, z) = (r, r + 3);
        let source = info.bead_samples.get(&c.bead_run).cloned().unwrap_or_default();
        for (k, label) in BEAD_LABELS.iter().enumerate() {
            let back = 10f64.powf((c.gmfi[k].log10() - c.intercept) / c.slope);
            let vals = [
                s(&c.bead_run),
                s(&source),
                s(*label),
                V::N(c.pe[k]),
                V::N(c.gmfi[k]),
                V::F(format!("=LOG10(D{r})"), Some(c.pe[k].log10())),
                V::F(format!("=LOG10(E{r})"), Some(c.gmfi[k].log10())),
                V::F(format!("=10^((G{r}-K{r})/J{r})"), Some(back)),
                V::F(format!("=H{r}/D{r}"), Some(c.recovery[k])),
                V::F(format!("=SLOPE($G${a}:$G${z},$F${a}:$F${z})"), Some(c.slope)),
                V::F(
                    format!("=INTERCEPT($G${a}:$G${z},$F${a}:$F${z})"),
                    Some(c.intercept),
                ),
                V::F(format!("=RSQ($G${a}:$G${z},$F${a}:$F${z})"), Some(c.r2)),
                s(&c.qc),
            ];
            for (j, v) in vals.iter().enumerate() {
                put(ws, r - 1, j as u16, v, &fmt_for(j))?;
            }
            r += 1;
        }
    }
    ws.write_string(
        r,
        0,
        "Curve: log10(gMFI) = slope × log10(PE/bead) + intercept;  PE/cell = 10^((log10 gMFI − intercept) / slope).",
    )?;
    Ok(())
}

fn samples_sheet(ws: &mut Worksheet, info: &ReportInfo) -> Result<(), XlsxError> {
    ws.set_name("Samples")?;
    header(
        ws,
        0,
        &["Sample", "Plate", "Well", "Used"],
        &[34.0, 10.0, 8.0, 60.0],
    )?;
    for (i, row) in info.samples.iter().enumerate() {
        for (j, v) in row.iter().enumerate() {
            ws.write_string(1 + i as u32, j as u16, v)?;
        }
    }
    Ok(())
}

fn issues_sheet(ws: &mut Worksheet, res: &Results) -> Result<(), XlsxError> {
    ws.set_name("Issues")?;
    header(
        ws,
        0,
        &["Level", "Where", "Row", "Message"],
        &[9.0, 12.0, 6.0, 120.0],
    )?;
    let warn = Format::new().set_bold().set_font_color("C00000");
    let mut issues: Vec<_> = res.issues.iter().collect();
    issues.sort_by(|a, b| {
        (a.level != Level::Error, &a.section, a.index.unwrap_or(0)).cmp(&(
            b.level != Level::Error,
            &b.section,
            b.index.unwrap_or(0),
        ))
    });
    let mut r = 1u32;
    for i in issues {
        if i.level == Level::Error {
            ws.write_string_with_format(r, 0, "error", &warn)?;
        } else {
            ws.write_string(r, 0, "warning")?;
        }
        ws.write_string(r, 1, &i.section)?;
        if let Some(index) = i.index {
            ws.write_number(r, 2, (index + 1) as f64)?;
        }
        ws.write_string(r, 3, &i.message)?;
        r += 1;
    }
    for note in &res.notes {
        ws.write_string(r, 0, "note")?;
        ws.write_string(r, 1, "Data")?;
        ws.write_string(r, 3, note)?;
        r += 1;
    }
    Ok(())
}

/// The curve of a fit row: 40 points across the data on a log scale, with the saturable part.
pub fn fit_curve(f: &crate::FitRow) -> Vec<(f64, f64, Option<f64>)> {
    let xs: Vec<f64> = f.points.iter().map(|p| p.0).filter(|x| *x > 0.0).collect();
    if f.antigens.is_none() || xs.is_empty() {
        return Vec::new();
    }
    let min = xs.iter().copied().fold(f64::INFINITY, f64::min);
    let max = xs.iter().copied().fold(0.0, f64::max);
    let (lo, hi) = ((min / 1.5).log10(), (max * 1.5).log10());
    (0..40)
        .filter_map(|k| {
            let x = 10f64.powf(lo + (hi - lo) * f64::from(k) / 39.0);
            let y = f.fit.predict(x)?;
            let sat = match (f.model, f.fit.bmax, f.fit.kd) {
                (Model::Ns, Some(b), Some(kd)) => Some(b * x / (kd + x)),
                _ => None,
            };
            Some((x, y, sat))
        })
        .collect()
}

const PLOT_DATA: &str = "Plot_Data";

fn plot_data_sheet(ws: &mut Worksheet, res: &Results) -> Result<(), XlsxError> {
    ws.set_name(PLOT_DATA)?;
    for (i, f) in res.fits.iter().enumerate() {
        let ns = f.model == Model::Ns;
        let c0 = (5 * i) as u16;
        ws.write_string(
            0,
            c0,
            format!(
                "{} {} {}",
                f.cell_line,
                f.reagent,
                if ns { "NS" } else { "Isotype" }
            ),
        )?;
        let labels = [
            "conc",
            if ns { "ABC" } else { "specific ABC" },
            "fit conc",
            "fit",
            "saturable part",
        ];
        for (j, l) in labels.iter().enumerate() {
            ws.write_string(1, c0 + j as u16, *l)?;
        }
        for (k, (x, y)) in f.points.iter().enumerate() {
            ws.write_number(2 + k as u32, c0, *x)?;
            ws.write_number(2 + k as u32, c0 + 1, *y)?;
        }
        for (k, (x, y, sat)) in fit_curve(f).iter().enumerate() {
            ws.write_number(2 + k as u32, c0 + 2, *x)?;
            ws.write_number(2 + k as u32, c0 + 3, *y)?;
            if let Some(sat) = sat {
                ws.write_number(2 + k as u32, c0 + 4, *sat)?;
            }
        }
    }
    ws.set_hidden(true);
    Ok(())
}

fn plots_sheet(ws: &mut Worksheet, res: &Results) -> Result<(), XlsxError> {
    ws.set_name("Plots")?;
    ws.write_string_with_format(
        0,
        0,
        "Left: specific ABC (isotype subtracted) with the one-site fit. Right: total ABC with the NS fit \
         Bmax·C/(Kd+C) + NS·C (dashed: its saturable part). Log concentration axis.",
        &Format::new().set_bold().set_font_size(14),
    )?;
    let pairs = pairs(res);
    for (i, f) in res.fits.iter().enumerate() {
        let ns = f.model == Model::Ns;
        let c0 = (5 * i) as u16;
        let mut chart = Chart::new(ChartType::ScatterSmooth);
        let title = format!(
            "{} · {}: {}{}",
            f.cell_line,
            f.reagent,
            if ns { "NS fit" } else { "isotype subtracted" },
            if f.fit.nd { " (ND)" } else { "" }
        );
        chart.title().set_name(title.as_str());
        chart.x_axis().set_name("Concentration (µg/mL)").set_log_base(10);
        let xs: Vec<f64> = f.points.iter().map(|p| p.0).filter(|x| *x > 0.0).collect();
        if !xs.is_empty() {
            let min = xs.iter().copied().fold(f64::INFINITY, f64::min);
            let max = xs.iter().copied().fold(0.0, f64::max);
            chart
                .x_axis()
                .set_min(10f64.powf(min.log10().floor()))
                .set_max(10f64.powf((max * 1.5).log10().ceil()));
        }
        chart
            .y_axis()
            .set_name(if ns { "ABC (total)" } else { "Specific ABC" })
            .set_num_format("#,##0")
            .set_min(0);
        chart.legend().set_position(ChartLegendPosition::Bottom);
        let n = f.points.len() as u32;
        if n > 0 {
            chart
                .add_series()
                .set_name("data")
                .set_categories((PLOT_DATA, 2, c0, 1 + n, c0))
                .set_values((PLOT_DATA, 2, c0 + 1, 1 + n, c0 + 1))
                .set_marker(
                    ChartMarker::new()
                        .set_type(ChartMarkerType::Circle)
                        .set_size(6)
                        .set_format(
                            rust_xlsxwriter::ChartFormat::new()
                                .set_solid_fill(ChartSolidFill::new().set_color("1F3864"))
                                .set_border(ChartLine::new().set_color("1F3864")),
                        ),
                )
                .set_format(rust_xlsxwriter::ChartFormat::new().set_no_line());
        }
        let m = fit_curve(f).len() as u32;
        if m > 0 {
            chart
                .add_series()
                .set_name("fit")
                .set_categories((PLOT_DATA, 2, c0 + 2, 1 + m, c0 + 2))
                .set_values((PLOT_DATA, 2, c0 + 3, 1 + m, c0 + 3))
                .set_marker(ChartMarker::new().set_none())
                .set_format(
                    rust_xlsxwriter::ChartFormat::new()
                        .set_line(ChartLine::new().set_color("C00000").set_width(1.5)),
                );
            if ns {
                chart
                    .add_series()
                    .set_name("saturable part")
                    .set_categories((PLOT_DATA, 2, c0 + 2, 1 + m, c0 + 2))
                    .set_values((PLOT_DATA, 2, c0 + 4, 1 + m, c0 + 4))
                    .set_marker(ChartMarker::new().set_none())
                    .set_format(
                        rust_xlsxwriter::ChartFormat::new().set_line(
                            ChartLine::new()
                                .set_color("7F7F7F")
                                .set_width(1.0)
                                .set_dash_type(ChartLineDashType::Dash),
                        ),
                    );
            }
        }
        chart.set_width(504).set_height(324);
        let pair = pairs
            .iter()
            .position(|(k, _)| *k == (f.cell_line.as_str(), f.reagent.as_str()))
            .unwrap_or(0) as u32;
        ws.insert_chart(2 + 19 * pair, if ns { 9 } else { 0 }, &chart)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{col_letter, sig3};

    #[test]
    fn three_significant_figures() {
        assert_eq!(sig3(123_456.0), 123_000.0);
        assert_eq!(sig3(0.012345), 0.0123);
        assert_eq!(sig3(-987.6), -988.0);
        assert_eq!(sig3(0.0), 0.0);
    }

    #[test]
    fn column_letters() {
        assert_eq!(col_letter(0), "A");
        assert_eq!(col_letter(25), "Z");
        assert_eq!(col_letter(26), "AA");
        assert_eq!(col_letter(27), "AB");
    }
}
