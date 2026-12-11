//! Proliferation fits on dye dilution histograms built from known generation
//! counts, and FlowJo's statistics against the worked example of FlowJo's
//! documentation.

use flowgo_platforms::Histogram;
use flowgo_platforms::proliferation::{ProliferationError, Settings, fit, indices};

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

/// Log10 fluorescence of `counts[g]` events in each generation `g`, with
/// generation 0 at `10^g0`, each peak `ratio` times the one before, and
/// log-normal peaks of CV `cv`.
fn events(counts: &[usize], g0: f64, ratio: f64, cv: f64, seed: u64) -> Vec<f64> {
    let sd = (1.0 + cv * cv).ln().sqrt() / std::f64::consts::LN_10;
    let mut rng = Rng(seed);
    let mut out = Vec::new();
    for (g, &n) in counts.iter().enumerate() {
        let mu = g0 + g as f64 * ratio.log10();
        for _ in 0..n {
            out.push(mu + sd * rng.normal());
        }
    }
    out
}

fn histogram(values: &[f64]) -> Histogram {
    // Two to six decades, 256 bins, as a log axis of a dye channel.
    Histogram::from_values(values.iter().copied(), 1.0, 6.0, 256)
        .unwrap_or_else(|| unreachable!("valid range"))
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn indices_match_flowjo_documentation_example() {
    // FlowJo's Proliferation page: generations 0 to 3.
    let ix = indices(&[15888.0, 32922.0, 13647.0, 897.0]).expect("valid");
    let start = 35872.875;
    let divisions = 23620.875;
    let responders = 19984.875;
    assert!(close(ix.division_index, divisions / start, 1e-12));
    assert!(close(
        ix.proliferation_index.expect("valid"),
        divisions / responders,
        1e-12
    ));
    assert!(close(ix.expansion_index, 63354.0 / start, 1e-12));
    assert!(close(
        ix.replication_index.expect("valid"),
        47466.0 / responders,
        1e-12
    ));
    assert!(close(ix.percent_divided, 100.0 * responders / start, 1e-12));
    // As the page rounds them.
    assert_eq!(format!("{:.2}", ix.division_index), "0.66");
    assert_eq!(format!("{:.2}", ix.proliferation_index.expect("valid")), "1.18");
    assert_eq!(format!("{:.2}", ix.expansion_index), "1.77");
    assert_eq!(format!("{:.3}", ix.replication_index.expect("valid")), "2.375");
    // FlowJo's FAQ: % divided = division index / proliferation index.
    assert!(close(
        ix.percent_divided / 100.0,
        ix.division_index / ix.proliferation_index.expect("valid"),
        1e-12
    ));
}

#[test]
fn indices_with_no_division() {
    let ix = indices(&[1000.0, 0.0, 0.0]).expect("valid");
    assert_eq!(ix.division_index, 0.0);
    assert_eq!(ix.percent_divided, 0.0);
    assert_eq!(ix.expansion_index, 1.0);
    assert_eq!(ix.proliferation_index, None);
    assert_eq!(ix.replication_index, None);
    assert!(indices(&[]).is_none());
    assert!(indices(&[0.0, 0.0]).is_none());
    assert!(indices(&[1.0, -1.0]).is_none());
}

#[test]
fn fits_known_generations_with_everything_free() {
    let truth = [8000, 15000, 22000, 12000, 5000, 1500];
    let values = events(&truth, 4.6, 0.5, 0.25, 7);
    let fitted = fit(&histogram(&values), &Settings::default()).expect("valid");

    assert!(close(fitted.ratio, 0.5, 0.01), "ratio {}", fitted.ratio);
    assert!(close(fitted.cv, 0.25, 0.02), "cv {}", fitted.cv);
    assert!(close(fitted.generations[0].log_mean, 4.6, 0.01));
    let total: f64 = truth.iter().map(|&n| n as f64).sum();
    for (g, &n) in truth.iter().enumerate() {
        let got = fitted.generations[g].count;
        assert!(
            close(got, n as f64, 0.02 * total),
            "generation {g}: {got} against {n}"
        );
    }
    // Generations past the last real one are close to empty.
    for g in &fitted.generations[truth.len()..] {
        assert!(g.count < 0.01 * total, "generation {}: {}", g.index, g.count);
    }
    let want = indices(&truth.map(|n| n as f64)).expect("valid");
    assert!(close(fitted.indices.division_index, want.division_index, 0.03));
    assert!(close(
        fitted.indices.proliferation_index.expect("valid"),
        want.proliferation_index.expect("valid"),
        0.03
    ));
    assert!(close(fitted.indices.percent_divided, want.percent_divided, 1.0));
    let percent: f64 = fitted.generations.iter().map(|g| g.percent).sum();
    assert!(close(percent, 100.0, 1e-9));
    assert_eq!(fitted.curves.len(), fitted.generations.len());
}

#[test]
fn fixed_constraints_are_kept() {
    let truth = [20000, 10000, 6000, 3000];
    let values = events(&truth, 4.2, 0.48, 0.35, 11);
    let settings = Settings {
        generation0: Some(4.2),
        ratio: Some(0.48),
        cv: Some(0.35),
        peaks: Some(5),
    };
    let fitted = fit(&histogram(&values), &settings).expect("valid");
    assert_eq!(fitted.ratio, 0.48);
    assert_eq!(fitted.cv, 0.35);
    assert_eq!(fitted.generations.len(), 5);
    assert_eq!(fitted.generations[0].log_mean, 4.2);
    for (g, &n) in truth.iter().enumerate() {
        let got = fitted.generations[g].count;
        assert!(
            close(got, n as f64, 0.02 * 39000.0),
            "generation {g}: {got} against {n}"
        );
    }
}

#[test]
fn generation0_from_an_unstimulated_control() {
    // No undivided cells left: the brightest peak is generation 1, so
    // generation 0 has to come from the control's peak.
    let truth = [0, 9000, 14000, 8000, 2000];
    let values = events(&truth, 4.5, 0.5, 0.3, 23);
    let settings = Settings {
        generation0: Some(4.5),
        ..Settings::default()
    };
    let fitted = fit(&histogram(&values), &settings).expect("valid");
    assert!(
        fitted.generations[0].count < 300.0,
        "{}",
        fitted.generations[0].count
    );
    assert!(close(fitted.indices.percent_divided, 100.0, 2.0));
    assert!(close(fitted.generations[2].count, 14000.0, 700.0));
}

#[test]
fn rejects_bad_input() {
    let empty = Histogram::new(1.0, 6.0, vec![0.0; 64]).expect("valid");
    assert_eq!(
        fit(&empty, &Settings::default()),
        Err(ProliferationError::NoEvents)
    );
    let h = histogram(&events(&[1000, 1000], 4.0, 0.5, 0.3, 3));
    for bad in [
        Settings {
            ratio: Some(1.5),
            ..Settings::default()
        },
        Settings {
            cv: Some(0.0),
            ..Settings::default()
        },
        Settings {
            generation0: Some(9.0),
            ..Settings::default()
        },
        Settings {
            peaks: Some(0),
            ..Settings::default()
        },
    ] {
        assert_eq!(fit(&h, &bad), Err(ProliferationError::InvalidSettings));
    }
}
