//! The setup workbook reader and the results workbook writer, on the committed synthetic plate.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use calamine::{Data, Reader, open_workbook_auto};
use flowgo_qfacs::{
    Level, Measurements, Model, ReportInfo, Setup, analyze, read_setup, sig3, validate, write_blank_setup,
    write_results,
};
use rust_xlsxwriter::{Workbook, Worksheet};
use serde_json::Value;

fn case() -> (Setup, Measurements) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/synthetic.json");
    let case: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    (
        serde_json::from_value(case["setup"].clone()).unwrap(),
        serde_json::from_value(case["data"].clone()).unwrap(),
    )
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flowgo-qfacs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn table(wb: &mut Workbook, name: &str, headers: &[&str], rows: Vec<Vec<Option<String>>>) {
    let mut ws = Worksheet::new();
    ws.set_name(name).unwrap();
    ws.write_string(0, 0, format!("{name} title")).unwrap();
    for (j, h) in headers.iter().enumerate() {
        // Required headers carry " *" in the template.
        ws.write_string(3, j as u16, format!("{h} *")).unwrap();
    }
    for (i, row) in rows.iter().enumerate() {
        for (j, v) in row.iter().enumerate() {
            if let Some(v) = v {
                match v.parse::<f64>() {
                    Ok(n) => ws.write_number(4 + i as u32, j as u16, n).unwrap(),
                    Err(_) => ws.write_string(4 + i as u32, j as u16, v).unwrap(),
                };
            }
        }
    }
    wb.push_worksheet(ws);
}

fn o(v: impl ToString) -> Option<String> {
    Some(v.to_string()).filter(|s| !s.is_empty())
}

fn yn(b: bool) -> Option<String> {
    o(if b { "Y" } else { "N" })
}

/// A workbook laid out as the qFACS template, from a setup.
fn write_template(setup: &Setup, path: &Path) {
    let mut wb = Workbook::new();
    let mut ws = Worksheet::new();
    ws.set_name("Experiment").unwrap();
    let e = &setup.experiment;
    let kv: Vec<(&str, Option<String>)> = vec![
        ("Experiment ID", o(&e.experiment_id)),
        ("Date (yyyy-mm-dd)", o("2026-01-02")),
        (
            "PE parameter (as in the data, e.g. PE-A or B5 (575)-A)",
            o(&e.pe_parameter),
        ),
        ("Live gate name (last gate of the path)", o(&e.live_gate)),
        ("Cells fixed after staining? (Y/N)", yn(e.fixed_after_staining)),
        (
            "Min live events per well (QC)",
            e.min_live_events.map(|v| v.to_string()),
        ),
        ("Bead curve R² minimum (QC)", e.bead_r2_min.map(|v| v.to_string())),
        (
            "Saturated when top conc ≥ k × Kd (k)",
            e.saturation_k.map(|v| v.to_string()),
        ),
    ];
    for (i, (label, value)) in kv.iter().enumerate() {
        ws.write_string(2 + i as u32, 0, *label).unwrap();
        if let Some(v) = value {
            match v.parse::<f64>() {
                Ok(n) => ws.write_number(2 + i as u32, 1, n).unwrap(),
                Err(_) => ws.write_string(2 + i as u32, 1, v).unwrap(),
            };
        }
    }
    wb.push_worksheet(ws);
    table(
        &mut wb,
        "Beads",
        &[
            "Bead run ID",
            "Kit lot #",
            "PE/bead Low",
            "PE/bead Med-Low",
            "PE/bead Med-High",
            "PE/bead High",
        ],
        setup
            .beads
            .iter()
            .map(|b| {
                let mut row = vec![o(&b.bead_run), o(&b.kit_lot)];
                row.extend(b.pe.iter().map(o));
                row
            })
            .collect(),
    );
    table(
        &mut wb,
        "Reagents",
        &[
            "Name (used in Layout)",
            "Target antigen",
            "Isotype control? (Y/N)",
            "Host species",
            "Isotype / Fc",
            "F/P (PE per antibody)",
            "Valency (antigens per antibody bound)",
            "MW (kDa)",
            "Matched isotype (Name)",
            "Vendor",
        ],
        setup
            .reagents
            .iter()
            .map(|r| {
                vec![
                    o(&r.name),
                    o(&r.target),
                    yn(r.is_isotype),
                    o(&r.host),
                    o(&r.isotype),
                    r.fp_ratio.map(|v| v.to_string()),
                    r.valency.map(|v| v.to_string()),
                    r.mw_kda.map(|v| v.to_string()),
                    r.matched_isotype.clone(),
                    o("ignored"),
                ]
            })
            .collect(),
    );
    table(
        &mut wb,
        "Cell_Lines",
        &["Cell line", "Source / internal ID"],
        setup
            .cell_lines
            .iter()
            .map(|c| vec![o(&c.cell_line), o(&c.source_id)])
            .collect(),
    );
    table(
        &mut wb,
        "Plates",
        &["Plate ID", "Bead run ID"],
        setup
            .plates
            .iter()
            .map(|p| vec![o(&p.plate_id), o(&p.bead_run)])
            .collect(),
    );
    table(
        &mut wb,
        "Layout",
        &[
            "Plate ID",
            "Row (A-H)",
            "Cell line",
            "Reagent (Name)",
            "Top conc, final (µg/mL)",
            "Dilution factor",
            "First column",
            "Number of points",
            "No-antibody column(s)",
        ],
        setup
            .layout
            .iter()
            .map(|l| {
                vec![
                    o(&l.plate_id),
                    o(&l.row),
                    o(&l.cell_line),
                    o(&l.reagent),
                    o(l.top_conc_ug_ml),
                    o(l.dilution_factor),
                    o(l.first_col),
                    o(l.n_points),
                    // Several columns are text, one is a number.
                    o(l.blank_cols
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")),
                ]
            })
            .collect(),
    );
    wb.save(path).unwrap();
}

#[test]
fn setup_workbook_reads_back() {
    let (setup, _) = case();
    let path = temp("setup.xlsx");
    write_template(&setup, &path);
    let (read, issues) = read_setup(&path).unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(read, setup);
}

#[test]
fn setup_workbook_reports_bad_cells_and_missing_sheets() {
    let mut wb = Workbook::new();
    table(
        &mut wb,
        "Layout",
        &["Plate ID", "Row (A-H)", "Top conc, final (µg/mL)"],
        vec![vec![o("P1"), o("Z"), o("lots")]],
    );
    let path = temp("bad.xlsx");
    wb.save(&path).unwrap();
    let (_, issues) = read_setup(&path).unwrap();
    let text: Vec<String> = issues
        .iter()
        .map(|i| format!("{} {}", i.section, i.message))
        .collect();
    assert!(
        text.iter()
            .any(|t| t == "Experiment sheet is missing (start from the qFACS template)"),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.contains("row 5: 'Row (A-H)' must be a row letter A-H, got 'Z'")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.contains("'Top conc, final (µg/mL)' must be a number, got 'lots'")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.contains("required column 'Cell line' not found")),
        "{text:?}"
    );
    assert!(issues.iter().all(|i| i.level == Level::Error));
}

/// The blank workbook is the template: every sheet and column the reader looks for, no records.
#[test]
fn blank_setup_workbook_reads_back_empty() {
    let path = temp("blank.xlsx");
    write_blank_setup(&path).unwrap();
    let (setup, issues) = read_setup(&path).unwrap();
    assert_eq!(issues, Vec::new(), "a sheet or a required column is missing");
    assert_eq!(setup, Setup::default());

    let mut wb = open_workbook_auto(&path).unwrap();
    assert_eq!(
        wb.sheet_names(),
        [
            "Experiment",
            "Beads",
            "Reagents",
            "Cell_Lines",
            "Plates",
            "Layout"
        ]
    );
    let text = |range: &calamine::Range<Data>, row: u32, col: u32| cell(range, row, col).to_string();
    // The Experiment sheet's labels are in column A, with the values' column left empty.
    let experiment = wb.worksheet_range("Experiment").unwrap();
    assert_eq!(text(&experiment, 2, 0), "Experiment ID *");
    assert_eq!(text(&experiment, 8, 0), "Saturated when top conc ≥ k × Kd (k)");
    assert!((2..9).all(|row| cell(&experiment, row, 1) == Data::Empty));
    assert_eq!(
        text(&experiment, 6, 2),
        "Blank = 1000. Wells with fewer live events are flagged."
    );
    // The tables' headers are on row 4, required ones starred, optional ones too.
    let reagents = wb.worksheet_range("Reagents").unwrap();
    assert_eq!(text(&reagents, 3, 0), "Name (used in Layout) *");
    assert_eq!(text(&reagents, 3, 5), "Clone");
    assert_eq!(text(&reagents, 3, 11), "Matched isotype (Name)");
    let layout = wb.worksheet_range("Layout").unwrap();
    assert_eq!(text(&layout, 3, 8), "No-antibody column(s)");
    assert_eq!(layout.end(), Some((3, 8)));
    // Nothing filled in is a setup the checks refuse, not one that runs on nothing.
    assert!(validate(&setup).iter().any(|i| i.level == Level::Error));
}

fn cell(range: &calamine::Range<Data>, row: u32, col: u32) -> Data {
    range.get_value((row, col)).cloned().unwrap_or(Data::Empty)
}

#[test]
fn results_workbook_has_every_sheet_and_value() {
    let (setup, data) = case();
    let res = analyze(&setup, &data);
    let path = temp("results.xlsx");
    let info = ReportInfo {
        program: "FlowGo test".into(),
        created: "now".into(),
        source: "synthetic".into(),
        ..ReportInfo::default()
    };
    write_results(&setup, &res, &info, &path).unwrap();
    let mut wb = open_workbook_auto(&path).unwrap();
    assert_eq!(
        wb.sheet_names(),
        [
            "Summary",
            "Plots",
            "Method",
            "Fits",
            "Wells",
            "Beads",
            "Samples",
            "Issues",
            "Plot_Data"
        ]
    );
    let fits = wb.worksheet_range("Fits").unwrap();
    assert_eq!(fits.end().unwrap().0 as usize, res.fits.len());
    for (i, f) in res.fits.iter().enumerate() {
        let row = i as u32 + 1;
        assert_eq!(cell(&fits, row, 0), Data::String(f.cell_line.clone()));
        let model = if f.model == Model::Ns {
            "NS fit"
        } else {
            "Isotype subtracted"
        };
        assert_eq!(cell(&fits, row, 2), Data::String(model.into()));
        match (f.fit.nd, f.antigens) {
            (true, _) => assert_eq!(cell(&fits, row, 11), Data::String("ND".into())),
            (false, Some(a)) => assert_eq!(cell(&fits, row, 11), Data::Float(sig3(a))),
            (false, None) => assert_eq!(cell(&fits, row, 11), Data::Empty),
        }
    }
    let wells = wb.worksheet_range("Wells").unwrap();
    assert_eq!(wells.end().unwrap().0 as usize, res.wells.len());
    // Formulas carry FlowGo's value until Excel recalculates.
    let formulas = wb.worksheet_formula("Wells").unwrap();
    for (i, w) in res.wells.iter().enumerate() {
        let row = i as u32 + 1;
        if let Some(abc) = w.abc {
            assert_eq!(
                formulas.get_value((row, 13)).cloned().unwrap_or_default(),
                format!("R{}/S{}", row + 1, row + 1)
            );
            match cell(&wells, row, 13) {
                Data::Float(v) => assert!((v - abc).abs() <= 1e-9 * abc.abs().max(1.0)),
                other => panic!("ABC of row {row}: {other:?}"),
            }
        }
    }
}
