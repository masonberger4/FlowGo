//! A made-up LEGENDplex plate: events drawn from known curves, analysed end to end.

use std::collections::BTreeMap;

use calamine::{Reader, Xlsx, open_workbook};
use flowgo_legendplex::{
    Analyte, BeadEvents, BeadSet, Curve, Exclusion, Flag, KITS, Measurements, Model, ModelChoice, SampleWell,
    Setup, StandardWell, analyze, apply_gates, bead_stat, identify_beads, kit, standard_concentration,
    write_results,
};

struct Rng(u64);
impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        let (u, v) = (self.uniform(), self.uniform());
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
    }
    fn lognormal(&mut self, log10_center: f64, sd_decades: f64) -> f64 {
        10f64.powf(log10_center + sd_decades * self.normal())
    }
}

struct Truth {
    analyte: Analyte,
    cls: f64,
    curve: Curve,
}

fn panel() -> Vec<Truth> {
    let mk = |name: &str, set, id, cls, top, a, c, b, g| Truth {
        analyte: Analyte {
            name: name.into(),
            set,
            bead_id: id,
            top_concentration: top,
            units: "pg/mL".into(),
            model: None,
        },
        cls,
        curve: Curve {
            model: Model::FivePl,
            a,
            b,
            c,
            d: 25_000.0,
            g,
            r2: 1.0,
            n: 0,
            f_test_p: None,
        },
    };
    vec![
        mk("IL-6", BeadSet::A, 4, 2.4, 10_000.0, 30.0, 2_500.0, 1.1, 0.8),
        mk("TNF-a", BeadSet::A, 5, 3.0, 10_000.0, 45.0, 4_000.0, 1.0, 1.0),
        mk("IL-1b", BeadSet::A, 6, 3.6, 5_000.0, 25.0, 1_500.0, 1.2, 0.6),
        mk("IL-10", BeadSet::B, 2, 2.6, 10_000.0, 35.0, 3_000.0, 0.9, 1.0),
        mk("IFN-g", BeadSet::B, 3, 3.4, 10_000.0, 50.0, 6_000.0, 1.0, 0.7),
    ]
}

/// One well's events: about `per_bead` per bead, plus debris.
fn well_events(rng: &mut Rng, truth: &[Truth], conc: &[f64], per_bead: usize) -> [Vec<f64>; 4] {
    let mut cols: [Vec<f64>; 4] = Default::default();
    let mut push = |c: [f64; 4]| {
        for (col, v) in cols.iter_mut().zip(c) {
            col.push(v);
        }
    };
    for (t, x) in truth.iter().zip(conc) {
        let (f, s) = if t.analyte.set == BeadSet::A {
            (4.55, 3.75)
        } else {
            (4.95, 4.25)
        };
        let pe = t.curve.mfi(*x);
        for _ in 0..per_bead {
            push([
                rng.lognormal(f, 0.03),
                rng.lognormal(s, 0.04),
                rng.lognormal(t.cls, 0.05),
                rng.lognormal(pe.log10(), 0.06),
            ]);
        }
    }
    for _ in 0..per_bead {
        push([
            rng.lognormal(3.6, 0.3),
            rng.lognormal(3.0, 0.4),
            rng.lognormal(1.5, 0.5),
            rng.lognormal(1.5, 0.5),
        ]);
    }
    cols
}

#[test]
fn analyses_a_synthetic_plate() {
    let truth = panel();
    let mut rng = Rng(7);
    let mut setup = Setup {
        analytes: truth.iter().map(|t| t.analyte.clone()).collect(),
        ..Setup::default()
    };
    let ids: Vec<(BeadSet, u32)> = truth.iter().map(|t| (t.analyte.set, t.analyte.bead_id)).collect();
    let mut wells: Vec<(String, Vec<f64>)> = Vec::new();
    // Standards C0 to C7 in duplicate, columns 1 and 2.
    for level in 0..=7u8 {
        for col in 1..=2 {
            let well = format!("{}{col}", (b'A' + level) as char);
            setup.standards.push(StandardWell {
                well: well.clone(),
                level,
            });
            let conc: Vec<f64> = truth
                .iter()
                .map(|t| standard_concentration(t.analyte.top_concentration, 4.0, 7, level))
                .collect();
            wells.push((well, conc));
        }
    }
    // Samples in duplicate, columns 3 and 4: mid range, low, above the top standard, blank.
    let samples = [
        ("S1", 150.0, 2.0),
        ("S2", 2.0, 1.0),
        ("S3", 2_000.0, 1.0),
        ("S4", 0.0, 1.0),
    ];
    for (row, (name, conc, dil)) in samples.iter().enumerate() {
        for col in 3..=4 {
            let well = format!("{}{col}", (b'A' + row as u8) as char);
            setup.samples.push(SampleWell {
                well: well.clone(),
                sample: (*name).into(),
                dilution: *dil,
            });
            // S3 is above the top standard for IL-1b only (top 5000; 2000 x 4 in the well).
            let c = if *name == "S3" { 8_000.0 } else { *conc };
            wells.push((well, vec![c; truth.len()]));
        }
    }

    let mut data: Measurements = BTreeMap::new();
    for (well, conc) in &wells {
        let cols = well_events(&mut rng, &truth, conc, 300);
        let found = identify_beads(
            BeadEvents {
                fsc: &cols[0],
                ssc: &cols[1],
                classification: &cols[2],
                reporter: &cols[3],
            },
            &ids,
        )
        .expect("beads found");
        // The same gates applied again find the same beads, give or take an edge event.
        let again = apply_gates(
            BeadEvents {
                fsc: &cols[0],
                ssc: &cols[1],
                classification: &cols[2],
                reporter: &cols[3],
            },
            &found.gates,
            &ids,
        );
        for (set, id, rep) in &found.beads {
            let b = again.beads.iter().find(|b| b.0 == *set && b.1 == *id).unwrap();
            assert!(
                b.2.len().abs_diff(rep.len()) <= rep.len() / 20,
                "{well} {set:?}{id}"
            );
        }
        let mut m = BTreeMap::new();
        for (set, id, rep) in &found.beads {
            let name = &truth
                .iter()
                .find(|t| t.analyte.set == *set && t.analyte.bead_id == *id)
                .unwrap()
                .analyte
                .name;
            let stat = bead_stat(rep);
            assert!(
                (280..=305).contains(&stat.count),
                "{well} {name}: {} beads",
                stat.count
            );
            m.insert(name.clone(), stat);
        }
        data.insert(well.clone(), m);
    }

    let res = analyze(&setup, &data);
    for a in &res.analytes {
        let c = a.curve.as_ref().expect("curve");
        assert!(c.r2 > 0.99, "{}: R² {}", a.name, c.r2);
        for p in a.standards.iter().filter(|p| p.level >= 2) {
            let r = p.recovery.unwrap();
            assert!(
                (80.0..120.0).contains(&r),
                "{} C{}: recovery {r}",
                a.name,
                p.level
            );
        }
        assert!(
            a.lod.is_some_and(|l| l > 0.0 && l < a.lowest_standard * 4.0),
            "{}: LOD {:?}",
            a.name,
            a.lod
        );
    }
    let get = |s: &str, a: &str| {
        res.samples
            .iter()
            .find(|r| r.sample == s && r.analyte == a)
            .unwrap()
    };
    for t in &truth {
        let s1 = get("S1", &t.analyte.name);
        let m = s1.mean.unwrap();
        assert!((m / 300.0 - 1.0).abs() < 0.15, "S1 {}: {m}", t.analyte.name);
        assert!(get("S4", &t.analyte.name).flags.contains(&Flag::BelowLod));
    }
    let il1b = get("S3", "IL-1b");
    assert!(
        il1b.flags.contains(&Flag::AboveTopStandard) || il1b.flags.contains(&Flag::AboveCurve),
        "{il1b:?}"
    );
    assert!(!get("S3", "TNF-a").flags.contains(&Flag::AboveTopStandard));

    let dir = std::env::temp_dir().join("flowgo-legendplex-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("results.xlsx");
    write_results(&setup, &res, &path).unwrap();
    let mut wb: Xlsx<_> = open_workbook(&path).unwrap();
    assert_eq!(
        wb.sheet_names(),
        ["Summary", "Wells", "Standards", "Curves", "Issues", "Method"]
    );
    let summary = wb.worksheet_range("Summary").unwrap();
    assert_eq!(summary.height(), 5);
    assert_eq!(summary.width(), truth.len() + 2);

    // LOQ sits above the LOD.
    for a in &res.analytes {
        assert!(
            a.loq.zip(a.lod).is_some_and(|(q, d)| q > d),
            "{}: LOQ {:?}",
            a.name,
            a.loq
        );
    }

    // Curve editing: exclude a C7 well for TNF-a and an S1 replicate everywhere; 4PL for IL-1b.
    let mut edited = setup.clone();
    edited.excluded = vec![
        Exclusion {
            well: "H1".into(),
            analyte: Some("TNF-a".into()),
        },
        Exclusion {
            well: "A3".into(),
            analyte: None,
        },
    ];
    edited
        .analytes
        .iter_mut()
        .find(|a| a.name == "IL-1b")
        .unwrap()
        .model = Some(ModelChoice::FourPl);
    let res2 = analyze(&edited, &data);
    let tnf = res2.analytes.iter().find(|a| a.name == "TNF-a").unwrap();
    let top = tnf.standards.iter().find(|p| p.level == 7).unwrap();
    assert_eq!(top.replicates, 1);
    assert_eq!(tnf.curve.as_ref().unwrap().n, 13);
    let h1 = res2
        .wells
        .iter()
        .find(|w| w.well == "H1" && w.analyte == "TNF-a")
        .unwrap();
    assert_eq!(h1.flags, [Flag::Excluded]);
    assert!(
        res2.wells
            .iter()
            .any(|w| w.well == "H1" && w.analyte == "IL-1b" && w.flags.is_empty())
    );
    let il1b = res2.analytes.iter().find(|a| a.name == "IL-1b").unwrap();
    assert_eq!(il1b.curve.as_ref().unwrap().model, Model::FourPl);
    let s1 = res2
        .samples
        .iter()
        .find(|r| r.sample == "S1" && r.analyte == "TNF-a")
        .unwrap();
    assert!(s1.flags.contains(&Flag::Excluded) && s1.cv.is_none() && s1.mean.is_some());

    // Showing values below the LOD averages them.
    let mut shown = setup.clone();
    shown.settings.show_below_lod = true;
    let res3 = analyze(&shown, &data);
    let s4 = res3
        .samples
        .iter()
        .find(|r| r.sample == "S4" && r.analyte == "TNF-a")
        .unwrap();
    assert!(s4.flags.contains(&Flag::BelowLod));
}

#[test]
fn kit_panels_load() {
    let k = kit("Human Inflammation Panel 1 (13-plex)").unwrap();
    let a = k.analytes();
    assert_eq!(a.len(), 13);
    assert_eq!(
        (a[5].name.as_str(), a[5].set, a[5].bead_id),
        ("IL-6", BeadSet::A, 10)
    );
    assert!(KITS.len() >= 10);
}
