//! The results workbook.

use std::path::Path;

use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};

use crate::analysis::{Flag, Results, Setup};
use crate::curve::Model;

fn header(ws: &mut Worksheet, labels: &[&str]) -> Result<(), XlsxError> {
    let bold = Format::new().set_bold().set_background_color("D9E1F2");
    for (j, l) in labels.iter().enumerate() {
        ws.write_string_with_format(0, j as u16, *l, &bold)?;
        ws.set_column_width(j as u16, (l.len() as f64 + 4.0).max(11.0))?;
    }
    ws.set_freeze_panes(1, 0)?;
    Ok(())
}

fn num(ws: &mut Worksheet, r: u32, c: u16, v: Option<f64>) -> Result<(), XlsxError> {
    if let Some(v) = v.filter(|v| v.is_finite()) {
        ws.write_number(r, c, v)?;
    }
    Ok(())
}

fn flags(f: &[Flag]) -> String {
    f.iter().map(|f| f.label()).collect::<Vec<_>>().join("; ")
}

/// Writes the results workbook: Summary (each sample's concentration per analyte, flagged
/// cells shaded), Wells, Standards, Curves, Issues and Method.
pub fn write_results(setup: &Setup, res: &Results, path: &Path) -> Result<(), XlsxError> {
    let mut wb = Workbook::new();
    let warn = Format::new().set_background_color("FFF2CC");
    let names: Vec<&str> = res.analytes.iter().map(|a| a.name.as_str()).collect();

    // Summary: one row per sample, one column per analyte.
    let ws = wb.add_worksheet().set_name("Summary")?;
    let mut labels = vec!["Sample"];
    let cols: Vec<String> = res
        .analytes
        .iter()
        .map(|a| format!("{} ({})", a.name, a.units))
        .collect();
    labels.extend(cols.iter().map(String::as_str));
    labels.push("Flags");
    header(ws, &labels)?;
    let mut samples: Vec<&str> = Vec::new();
    for s in &res.samples {
        if !samples.contains(&s.sample.as_str()) {
            samples.push(&s.sample);
        }
    }
    for (i, name) in samples.iter().enumerate() {
        let r = i as u32 + 1;
        ws.write_string(r, 0, *name)?;
        let mut notes = Vec::new();
        for (j, an) in names.iter().enumerate() {
            let c = j as u16 + 1;
            let Some(s) = res.samples.iter().find(|s| s.sample == *name && s.analyte == *an) else {
                continue;
            };
            let flagged = !s.flags.is_empty();
            match s.mean {
                Some(m) if flagged => ws.write_number_with_format(r, c, m, &warn).map(|_| ())?,
                Some(m) => ws.write_number(r, c, m).map(|_| ())?,
                None if s.flags.contains(&Flag::BelowLod) => {
                    let t = s.lod.map_or("<LOD".to_string(), |l| format!("<{}", sig(l)));
                    ws.write_string_with_format(r, c, t, &warn).map(|_| ())?
                }
                None if s.flags.contains(&Flag::AboveCurve) => {
                    ws.write_string_with_format(r, c, ">curve", &warn).map(|_| ())?
                }
                None => ws.write_string_with_format(r, c, "n/a", &warn).map(|_| ())?,
            }
            if flagged {
                notes.push(format!("{an}: {}", flags(&s.flags)));
            }
        }
        ws.write_string(r, labels.len() as u16 - 1, notes.join(" | "))?;
    }

    // Wells.
    let ws = wb.add_worksheet().set_name("Wells")?;
    header(
        ws,
        &[
            "Well",
            "Sample",
            "Type",
            "Analyte",
            "Median MFI",
            "Beads",
            "Concentration in well",
            "Dilution",
            "Concentration",
            "Flags",
        ],
    )?;
    for (i, w) in res.wells.iter().enumerate() {
        let r = i as u32 + 1;
        ws.write_string(r, 0, &w.well)?;
        ws.write_string(r, 1, &w.sample)?;
        ws.write_string(r, 2, if w.is_standard { "standard" } else { "sample" })?;
        ws.write_string(r, 3, &w.analyte)?;
        num(ws, r, 4, w.mfi)?;
        ws.write_number(r, 5, w.count as f64)?;
        num(ws, r, 6, w.concentration)?;
        ws.write_number(r, 7, w.dilution)?;
        num(ws, r, 8, w.final_concentration)?;
        ws.write_string(r, 9, flags(&w.flags))?;
    }

    // Standards.
    let ws = wb.add_worksheet().set_name("Standards")?;
    header(
        ws,
        &[
            "Analyte",
            "Level",
            "Expected",
            "Replicates",
            "Mean MFI",
            "MFI CV %",
            "Back-calculated",
            "Recovery %",
            "Flags",
        ],
    )?;
    let mut r = 1;
    for a in &res.analytes {
        for p in &a.standards {
            ws.write_string(r, 0, &a.name)?;
            ws.write_string(r, 1, format!("C{}", p.level))?;
            ws.write_number(r, 2, p.expected)?;
            ws.write_number(r, 3, p.replicates as f64)?;
            num(ws, r, 4, Some(p.mfi_mean))?;
            num(ws, r, 5, Some(p.mfi_cv))?;
            num(ws, r, 6, p.back_calculated)?;
            num(ws, r, 7, p.recovery)?;
            ws.write_string(r, 8, flags(&p.flags))?;
            r += 1;
        }
    }

    // Curves.
    let ws = wb.add_worksheet().set_name("Curves")?;
    header(
        ws,
        &[
            "Analyte",
            "Units",
            "Model",
            "a (bottom)",
            "b (slope)",
            "c (inflection)",
            "d (top)",
            "g (asymmetry)",
            "R² (log MFI)",
            "F-test p (5PL vs 4PL)",
            "Points",
            "LOD MFI",
            "LOD",
            "LOQ MFI",
            "LOQ",
            "Lowest standard",
            "Top standard",
        ],
    )?;
    for (i, a) in res.analytes.iter().enumerate() {
        let r = i as u32 + 1;
        ws.write_string(r, 0, &a.name)?;
        ws.write_string(r, 1, &a.units)?;
        if let Some(c) = &a.curve {
            ws.write_string(r, 2, if c.model == Model::FivePl { "5PL" } else { "4PL" })?;
            for (j, v) in [c.a, c.b, c.c, c.d, c.g, c.r2].iter().enumerate() {
                num(ws, r, 3 + j as u16, Some(*v))?;
            }
            num(ws, r, 9, c.f_test_p)?;
            ws.write_number(r, 10, c.n as f64)?;
        } else {
            ws.write_string(r, 2, "none")?;
        }
        num(ws, r, 11, a.lod_mfi)?;
        num(ws, r, 12, a.lod)?;
        num(ws, r, 13, a.loq_mfi)?;
        num(ws, r, 14, a.loq)?;
        num(ws, r, 15, Some(a.lowest_standard))?;
        num(ws, r, 16, Some(a.top_standard))?;
    }

    // Issues.
    let ws = wb.add_worksheet().set_name("Issues")?;
    header(ws, &["Analyte", "Issue"])?;
    ws.set_column_width(1, 90)?;
    for (i, is) in res.issues.iter().enumerate() {
        ws.write_string(i as u32 + 1, 0, is.analyte.as_deref().unwrap_or(""))?;
        ws.write_string(i as u32 + 1, 1, &is.message)?;
    }

    // Method.
    let ws = wb.add_worksheet().set_name("Method")?;
    ws.set_column_width(0, 120)?;
    let s = &setup.settings;
    let lines = [
        "LEGENDplex analysis by FlowGo.".to_string(),
        "Reporter: median MFI of each bead population.".to_string(),
        format!(
            "Standards: top level C{} diluted {}-fold per level; C0 is the blank and is not fitted.",
            setup.top_level, setup.standard_dilution
        ),
        format!(
            "Curve: {} fitted by least squares on log10 MFI; Auto keeps 5PL when an F-test against 4PL gives p < 0.05.",
            match s.model {
                crate::curve::ModelChoice::Auto => "Auto (5PL or 4PL)",
                crate::curve::ModelChoice::FourPl => "4PL",
                crate::curve::ModelChoice::FivePl => "5PL",
            }
        ),
        format!(
            "Limit of detection: blank mean MFI + {} sd, read off the curve.",
            s.lod_sd
        ),
        format!(
            "Limit of quantification: blank mean MFI + {} sd, read off the curve.",
            s.loq_sd
        ),
        {
            let own: Vec<String> = setup
                .analytes
                .iter()
                .filter_map(|a| {
                    a.model.map(|m| {
                        let m = match m {
                            crate::curve::ModelChoice::Auto => "Auto",
                            crate::curve::ModelChoice::FourPl => "4PL",
                            crate::curve::ModelChoice::FivePl => "5PL",
                        };
                        format!("{} {m}", a.name)
                    })
                })
                .collect();
            if own.is_empty() {
                "Every analyte uses the plate's curve form.".to_string()
            } else {
                format!("Curve form set per analyte: {}.", own.join(", "))
            }
        },
        if setup.excluded.is_empty() {
            "No wells excluded.".to_string()
        } else {
            format!(
                "Excluded (not fitted or averaged): {}.",
                setup
                    .excluded
                    .iter()
                    .map(|e| match &e.analyte {
                        Some(a) => format!("{} ({a})", e.well),
                        None => e.well.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
        format!(
            "Flags: fewer than {} beads; replicate CV above {}%; standard recovery outside {}-{}%.",
            s.min_beads, s.max_cv, s.recovery.0, s.recovery.1
        ),
        if s.show_below_lod {
            "Concentrations below the LOD are shown and averaged, flagged <LOD; values outside the standards are extrapolated and flagged.".to_string()
        } else {
            "Concentrations below the LOD are shown as <LOD x dilution and are not averaged; values outside the standards are extrapolated and flagged.".to_string()
        },
    ];
    for (i, l) in lines.iter().enumerate() {
        ws.write_string(i as u32, 0, l)?;
    }

    wb.save(path)
}

/// Three significant figures.
fn sig(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return format!("{v}");
    }
    let digits = (2 - v.abs().log10().floor() as i32).max(0) as usize;
    format!("{v:.digits$}")
}
