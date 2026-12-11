//! Cell cycle fits on DNA histograms built from known shares, with debris
//! below G1 and doublets above G2 as real samples have.

use flowgo_platforms::Histogram;
use flowgo_platforms::cell_cycle::{CellCycleError, Model, Settings, fit};

/// A small deterministic generator (xorshift64*), so the tests need no
/// dependency and always see the same events.
struct Rng(u64);

impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        let u = self.uniform().max(1e-300);
        let v = self.uniform();
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
    }
}

struct Sample {
    g1: f64,
    s: f64,
    g1_mean: f64,
    ratio: f64,
    cv: f64,
}

/// Events of a sample: the phases in the given shares, the rest in G2, then 6% debris and
/// 2% doublets on top that no model should count.
fn events(sample: &Sample, n: usize, seed: u64) -> Vec<f64> {
    let mut rng = Rng(seed);
    let mu1 = sample.g1_mean;
    let mu2 = mu1 * sample.ratio;
    let mut out = Vec::with_capacity(n + n / 10);
    for _ in 0..n {
        let r = rng.uniform();
        let x = if r < sample.g1 {
            mu1 * (1.0 + sample.cv * rng.normal())
        } else if r < sample.g1 + sample.s {
            let t = mu1 + rng.uniform() * (mu2 - mu1);
            t * (1.0 + sample.cv * rng.normal())
        } else {
            mu2 * (1.0 + sample.cv * rng.normal())
        };
        out.push(x);
    }
    for _ in 0..n * 6 / 100 {
        out.push(rng.uniform() * 0.4 * mu1);
    }
    for _ in 0..n * 2 / 100 {
        out.push(2.0 * mu2 * (1.0 + sample.cv * rng.normal()));
    }
    out
}

fn typical() -> Sample {
    Sample {
        g1: 0.55,
        s: 0.25,
        g1_mean: 50_000.0,
        ratio: 1.95,
        cv: 0.04,
    }
}

fn histogram(sample: &Sample, bins: usize) -> Histogram {
    Histogram::from_values(events(sample, 200_000, 7), 0.0, 262_144.0, bins)
        .unwrap_or_else(|| unreachable!("valid range"))
}

fn assert_close(what: &str, got: f64, want: f64, tol: f64) {
    assert!(
        (got - want).abs() <= tol,
        "{what}: got {got:.3}, want {want:.3} ± {tol}"
    );
}

#[test]
fn dean_jett_fox_recovers_known_shares() {
    let sample = typical();
    for bins in [256, 1024] {
        let settings = Settings {
            model: Model::DeanJettFox,
            ..Settings::default()
        };
        let r = fit(&histogram(&sample, bins), &settings).expect("fits");
        assert_close("G1 %", r.g1.percent, 55.0, 1.5);
        assert_close("S %", r.s_percent, 25.0, 1.5);
        assert_close("G2 %", r.g2.percent, 20.0, 1.5);
        assert_close("G1 mean", r.g1.mean, 50_000.0, 300.0);
        assert_close("G2/G1", r.g2_g1_ratio, 1.95, 0.02);
        assert_close("G1 CV", r.g1.cv, 4.0, 0.3);
        let sum = r.g1.percent + r.s_percent + r.g2.percent;
        assert_close("sum", sum, 100.0, 1e-9);
    }
}

#[test]
fn watson_recovers_known_shares() {
    let sample = typical();
    for bins in [256, 1024] {
        let r = fit(&histogram(&sample, bins), &Settings::default()).expect("fits");
        assert_eq!(r.model, Model::Watson);
        // Watson gives the S phase cells under each peak to that peak, so
        // it reads S lower than the truth when S reaches into the peaks, as
        // it does here, and never higher.
        assert_close("G1 %", r.g1.percent, 55.0, 3.0);
        assert_close("S %", r.s_percent, 25.0, 6.0);
        assert!(r.s_percent < 25.5, "Watson S above the truth");
        assert_close("G2 %", r.g2.percent, 20.0, 4.5);
        assert_close("G1 mean", r.g1.mean, 50_000.0, 500.0);
        assert_close("G2 mean", r.g2.mean, 97_500.0, 1_000.0);
    }
}

#[test]
fn low_s_phase_and_wide_peaks() {
    let sample = Sample {
        g1: 0.80,
        s: 0.08,
        g1_mean: 30_000.0,
        ratio: 2.0,
        cv: 0.06,
    };
    let h = histogram(&sample, 1024);
    for (model, tol) in [(Model::DeanJettFox, 2.0), (Model::Watson, 3.5)] {
        let r = fit(
            &h,
            &Settings {
                model,
                ..Settings::default()
            },
        )
        .expect("fits");
        assert_close("G1 %", r.g1.percent, 80.0, tol);
        assert_close("S %", r.s_percent, 8.0, tol);
        assert_close("G2 %", r.g2.percent, 12.0, tol);
    }
}

#[test]
fn constraints_hold_exactly() {
    let h = histogram(&typical(), 1024);
    for model in [Model::Watson, Model::DeanJettFox] {
        let r = fit(
            &h,
            &Settings {
                model,
                g2_g1_ratio: Some(2.0),
                equal_cv: true,
                ..Settings::default()
            },
        )
        .expect("fits");
        assert_close("ratio", r.g2_g1_ratio, 2.0, 1e-12);
        assert_close("CV", r.g2.cv, r.g1.cv, 1e-9);
    }
}

#[test]
fn ranges_choose_the_peaks() {
    // Without a range the debris could be taken for G1 if it were taller;
    // with ranges the fit looks only where it is told.
    let h = histogram(&typical(), 1024);
    let r = fit(
        &h,
        &Settings {
            model: Model::DeanJettFox,
            g1_range: Some((40_000.0, 60_000.0)),
            g2_range: Some((85_000.0, 110_000.0)),
            ..Settings::default()
        },
    )
    .expect("fits");
    assert_close("G1 mean", r.g1.mean, 50_000.0, 300.0);
    assert_close("G2 mean", r.g2.mean, 97_500.0, 600.0);
}

#[test]
fn curves_cover_the_histogram() {
    let h = histogram(&typical(), 512);
    let settings = Settings {
        model: Model::DeanJettFox,
        ..Settings::default()
    };
    let r = fit(&h, &settings).expect("fits");
    assert_eq!(r.curves.g1.len(), 512);
    let g1: f64 = r.curves.g1.iter().sum();
    assert_close("G1 curve", g1, r.g1.count, r.g1.count * 1e-3);
    assert!(r.rmsd.is_finite() && r.rmsd > 0.0);
    assert!(r.fit_range.0 > 0.0 && r.fit_range.1 < 262_144.0);
}

#[test]
fn bad_histograms_are_errors() {
    let empty = Histogram::new(0.0, 1.0, vec![0.0; 64]).expect("valid");
    assert_eq!(fit(&empty, &Settings::default()), Err(CellCycleError::NoEvents));

    // A G1 peak near the top of the scale leaves no room for G2.
    let mut counts = vec![0.0; 256];
    for (i, c) in counts.iter_mut().enumerate().skip(200).take(30) {
        *c = 100.0 - (i as f64 - 215.0).powi(2) / 3.0;
    }
    let high = Histogram::new(0.0, 256.0, counts).expect("valid");
    assert_eq!(fit(&high, &Settings::default()), Err(CellCycleError::NoG2Window));

    assert!(Histogram::new(1.0, 1.0, vec![1.0]).is_none());
    assert!(Histogram::new(0.0, 1.0, vec![-1.0]).is_none());
    assert!(Histogram::new(0.0, 1.0, vec![]).is_none());
}
