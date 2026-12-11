//! The numerical pieces on their own, as the Python qFACS tests them.

#![allow(clippy::unwrap_used, missing_docs)]

use flowgo_qfacs::{fit_beads, ns_fit, one_site_fit};

fn doses() -> Vec<f64> {
    (0..11).map(|k| 50.0 / 1.8f64.powi(k)).collect()
}

#[test]
fn bead_curve_matches_bd_example() {
    let pe = [474.0, 5359.0, 23843.0, 62336.0];
    let g = [1661.0, 16383.0, 72239.0, 197572.0];
    let c = fit_beads("S", pe, g, 0.98).unwrap();
    assert_eq!(c.qc, "PASS");
    assert!(c.recovery.iter().all(|v| (0.9..1.1).contains(v)));
    let pe_high = c.pe_per_cell(g[3]).unwrap();
    assert!((pe_high / 65199.6 - 1.0).abs() < 1e-4, "{pe_high}");
}

#[test]
fn one_site_fit_recovers_parameters() {
    let x = doses();
    let y: Vec<f64> = x
        .iter()
        .enumerate()
        .map(|(i, c)| 120000.0 * c / (3.0 + c) * (1.0 + 0.01 * (i as f64).sin()))
        .collect();
    let f = one_site_fit(&x, &y);
    assert!((f.bmax.unwrap() / 120000.0 - 1.0).abs() < 0.02);
    assert!((f.kd.unwrap() / 3.0 - 1.0).abs() < 0.05);
    assert!(!f.nd && f.r2.unwrap() > 0.99);
}

#[test]
fn straight_line_is_all_non_specific() {
    let x: Vec<f64> = doses().into_iter().chain([0.0]).collect();
    let y: Vec<f64> = x.iter().map(|c| 40.0 * c).collect();
    let f = ns_fit(&x, &y);
    assert!(f.nd);
    assert!((f.ns.unwrap() / 40.0 - 1.0).abs() < 1e-6);
}

#[test]
fn too_few_points_is_nd() {
    let f = one_site_fit(&[1.0, 2.0, 3.0], &[1.0, 2.0, 3.0]);
    assert!(f.nd && f.flags == ["too few points to fit"]);
}
