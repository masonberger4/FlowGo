//! Kinetics curves and range statistics on synthetic events whose answers are
//! known exactly.

use flowgo_platforms::kinetics::{
    KineticsError, Settings, Smoothing, Statistic, Threshold, TimeRange, curve, event_time, seconds,
};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * (1.0 + a.abs().max(b.abs()))
}

/// Ten events per second for 10 seconds; event k of a second has Y = k + 1
/// plus `level(second)`.
fn ramp(level: impl Fn(usize) -> f64) -> (Vec<f64>, Vec<f64>) {
    let mut t = Vec::new();
    let mut y = Vec::new();
    for s in 0..10 {
        for k in 0..10 {
            t.push(s as f64 + 0.05 + k as f64 * 0.09);
            y.push(k as f64 + 1.0 + level(s));
        }
    }
    (t, y)
}

fn settings(statistic: Statistic) -> Settings {
    Settings {
        bins: 10,
        span: Some(TimeRange::new(0.0, 10.0)),
        statistic,
        ..Settings::default()
    }
}

#[test]
fn median_mean_and_percentile_per_bin() {
    let (t, y) = ramp(|s| 10.0 * s as f64);
    let med = curve(&t, &y, &settings(Statistic::Median)).unwrap();
    let p50 = curve(&t, &y, &settings(Statistic::Percentile(50.0))).unwrap();
    let mean = curve(&t, &y, &settings(Statistic::Mean)).unwrap();
    let p90 = curve(&t, &y, &settings(Statistic::Percentile(90.0))).unwrap();
    for s in 0..10 {
        let base = 10.0 * s as f64;
        assert_eq!(med.counts()[s], 10);
        assert!(close(med.raw()[s].unwrap(), base + 5.5));
        assert_eq!(med.raw()[s], p50.raw()[s], "percentile 50 equals the median");
        assert!(close(mean.raw()[s].unwrap(), base + 5.5));
        assert!(close(p90.raw()[s].unwrap(), base + 9.1));
    }
}

#[test]
fn geometric_mean_skips_non_positive() {
    let t = [0.5, 0.5, 0.5, 0.5];
    let y = [2.0, 8.0, 0.0, -3.0];
    let c = curve(
        &t,
        &y,
        &Settings {
            bins: 1,
            span: Some(TimeRange::new(0.0, 1.0)),
            statistic: Statistic::GeometricMean,
            ..Settings::default()
        },
    )
    .unwrap();
    assert!(close(c.raw()[0].unwrap(), 4.0));
}

#[test]
fn percent_over_threshold_and_cells_over_t() {
    let (t, y) = ramp(|_| 0.0);
    let mut s = settings(Statistic::PercentOverThreshold);
    s.threshold = Some(Threshold::Absolute(7.0));
    let c = curve(&t, &y, &s).unwrap();
    assert!(c.raw().iter().all(|v| close(v.unwrap(), 30.0)));

    let mut s = settings(Statistic::Median);
    s.threshold = Some(Threshold::Absolute(7.0));
    s.over_threshold_only = true;
    let c = curve(&t, &y, &s).unwrap();
    assert!(
        c.raw().iter().all(|v| close(v.unwrap(), 9.0)),
        "median of 8, 9, 10"
    );

    s.threshold = Some(Threshold::Absolute(100.0));
    let c = curve(&t, &y, &s).unwrap();
    assert!(
        c.raw().iter().all(Option::is_none),
        "no event over T leaves the bin empty"
    );
}

#[test]
fn threshold_from_background_percentile() {
    // Background (first 3 s) has Y 1..10; a response after it adds 100.
    let (t, y) = ramp(|s| if s >= 3 { 100.0 } else { 0.0 });
    let mut s = settings(Statistic::PercentOverThreshold);
    s.threshold = Some(Threshold::PercentileOf {
        range: TimeRange::new(0.0, 3.0),
        percentile: 95.0,
    });
    let c = curve(&t, &y, &s).unwrap();
    // 95th percentile of 30 values that are 1..10 three times: rank 27.55.
    assert!(close(c.threshold().unwrap(), 10.0));
    assert!(close(c.raw()[0].unwrap(), 0.0));
    assert!(close(c.raw()[5].unwrap(), 100.0));
}

#[test]
fn moving_average_and_gaussian_smoothing() {
    let (t, y) = ramp(|s| if s == 5 { 30.0 } else { 0.0 });
    let mut s = settings(Statistic::Mean);
    s.smoothing = Smoothing::MovingAverage { half_width: 1 };
    let c = curve(&t, &y, &s).unwrap();
    assert!(close(c.values()[5].unwrap(), 5.5 + 10.0));
    assert!(close(c.values()[4].unwrap(), 5.5 + 10.0));
    assert!(
        close(c.values()[0].unwrap(), 5.5),
        "edge bins average what exists"
    );
    assert!(close(c.raw()[5].unwrap(), 35.5), "raw stays unsmoothed");

    s.smoothing = Smoothing::Gaussian { half_width: 2 };
    let g = curve(&t, &y, &s).unwrap();
    let w1 = (-0.5f64).exp();
    let w2 = (-2.0f64).exp();
    let expect = 5.5 + 30.0 / (1.0 + 2.0 * w1 + 2.0 * w2);
    assert!(close(g.values()[5].unwrap(), expect));
    assert!(g.values()[5].unwrap() > g.values()[4].unwrap());
}

#[test]
fn range_statistics() {
    // Mean per second is 5.5 + 2 s, a straight line.
    let (t, y) = ramp(|s| 2.0 * s as f64);
    let c = curve(&t, &y, &settings(Statistic::Mean)).unwrap();
    let r = c.range_stats(TimeRange::new(2.0, 6.0)).unwrap();
    // Bin centres 2.5, 3.5, 4.5, 5.5 lie in the range.
    assert_eq!((r.start_t, r.end_t, r.dt), (2.0, 6.0, 4.0));
    assert!(close(r.peak_t, 5.5));
    assert!(close(r.peak, 5.5 + 10.0));
    assert!(close(r.mean_y, 5.5 + 7.0));
    assert!(close(r.slope, 2.0));
    // Trapezoid from 2.5 to 5.5 of a line: width 3 times the mean of the ends.
    assert!(close(r.auc, 3.0 * (9.5 + 15.5) / 2.0));
    assert!(c.range_stats(TimeRange::new(20.0, 30.0)).is_none());
}

#[test]
fn empty_bins_are_gaps() {
    let t = [0.5, 2.5];
    let y = [1.0, 3.0];
    let c = curve(
        &t,
        &y,
        &Settings {
            bins: 3,
            span: Some(TimeRange::new(0.0, 3.0)),
            statistic: Statistic::Mean,
            smoothing: Smoothing::MovingAverage { half_width: 1 },
            ..Settings::default()
        },
    )
    .unwrap();
    assert_eq!(c.values()[1], None);
    let r = c.range_stats(TimeRange::new(0.0, 3.0)).unwrap();
    assert!(close(r.auc, 2.0 * (1.0 + 3.0) / 2.0));
}

#[test]
fn default_span_and_time_helpers() {
    assert_eq!(seconds(&[0.0, 100.0], 0.01), vec![0.0, 1.0]);
    let t = event_time(1000);
    let y: Vec<f64> = t.iter().map(|&i| i * 2.0).collect();
    let c = curve(&t, &y, &Settings::default()).unwrap();
    assert_eq!(c.bins(), 256);
    assert_eq!(c.span(), TimeRange::new(0.0, 999.0));
    assert_eq!(
        c.counts().iter().sum::<u64>(),
        1000,
        "last event lands in the last bin"
    );
}

#[test]
fn errors() {
    let s = Settings::default();
    assert_eq!(
        curve(&[1.0], &[], &s),
        Err(KineticsError::LengthMismatch { times: 1, values: 0 })
    );
    assert_eq!(curve(&[], &[], &s), Err(KineticsError::NoEvents));
    assert_eq!(curve(&[1.0, 1.0], &[1.0, 2.0], &s), Err(KineticsError::BadAxis));
    assert_eq!(
        curve(&[0.0, 1.0], &[1.0, 2.0], &settings(Statistic::Percentile(101.0))),
        Err(KineticsError::BadPercentile(101.0))
    );
    assert_eq!(
        curve(
            &[0.0, 1.0],
            &[1.0, 2.0],
            &settings(Statistic::PercentOverThreshold)
        ),
        Err(KineticsError::MissingThreshold)
    );
    let mut b = settings(Statistic::PercentOverThreshold);
    b.threshold = Some(Threshold::PercentileOf {
        range: TimeRange::new(50.0, 60.0),
        percentile: 95.0,
    });
    assert_eq!(
        curve(&[0.0, 1.0], &[1.0, 2.0], &b),
        Err(KineticsError::EmptyThresholdRange)
    );
    assert_eq!(
        curve(
            &[f64::NAN, 0.5],
            &[1.0, f64::INFINITY],
            &settings(Statistic::Mean)
        ),
        Err(KineticsError::NoEvents)
    );
}
