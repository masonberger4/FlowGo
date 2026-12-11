//! End-to-end checks of t-SNE on synthetic events (no sample data).

use flowgo_dimred::{TsneError, TsneSettings, downsample, tsne};

/// `clusters` Gaussian blobs of `per` events in `dims` parameters, centres
/// 10 apart, spread 1, made with a fixed generator.
fn blobs(clusters: usize, per: usize, dims: usize) -> (Vec<f32>, Vec<usize>) {
    let mut state = 12345u64;
    let mut uniform = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut values = Vec::new();
    let mut labels = Vec::new();
    for c in 0..clusters {
        for _ in 0..per {
            for d in 0..dims {
                let centre = if d % clusters == c { 10.0 } else { 0.0 };
                let g = (-2.0 * uniform().ln()).sqrt() * (std::f64::consts::TAU * uniform()).cos();
                values.push((centre + g) as f32);
            }
            labels.push(c);
        }
    }
    (values, labels)
}

fn nearest_label_agreement(coords: &[[f32; 2]], labels: &[usize]) -> f64 {
    let mut same = 0;
    for (i, a) in coords.iter().enumerate() {
        let mut best = (f32::INFINITY, 0);
        for (j, b) in coords.iter().enumerate() {
            let d = (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
            if j != i && d < best.0 {
                best = (d, j);
            }
        }
        same += usize::from(labels[best.1] == labels[i]);
    }
    same as f64 / coords.len() as f64
}

#[test]
fn separates_clusters_and_stops_early_with_opt_sne() {
    let (values, labels) = blobs(3, 250, 8);
    let mut seen = 0;
    let map = tsne(&values, 8, &TsneSettings::default(), |p| {
        seen = p.iteration;
        assert!(p.kl_divergence.is_finite());
        true
    })
    .expect("run");
    assert_eq!(map.coords.len(), 750);
    assert_eq!(seen, map.iterations);
    assert!(map.coords.iter().all(|c| c[0].is_finite() && c[1].is_finite()));
    let agree = nearest_label_agreement(&map.coords, &labels);
    assert!(agree > 0.98, "nearest neighbour keeps its cluster {agree}");
    assert!(
        map.exaggeration_iterations < 250,
        "{}",
        map.exaggeration_iterations
    );
    assert!(map.iterations < 1000, "opt-SNE stopped at {}", map.iterations);
    assert!(
        map.kl_divergence > 0.0 && map.kl_divergence < 3.0,
        "{}",
        map.kl_divergence
    );
}

#[test]
fn same_seed_same_map_on_any_thread_count() {
    let (values, _) = blobs(2, 1500, 5);
    let base = TsneSettings {
        iterations: 120,
        opt_sne: false,
        exaggeration_iterations: 60,
        ..TsneSettings::default()
    };
    let one = tsne(
        &values,
        5,
        &TsneSettings {
            threads: 1,
            ..base.clone()
        },
        |_| true,
    )
    .expect("run");
    let four = tsne(
        &values,
        5,
        &TsneSettings {
            threads: 4,
            ..base.clone()
        },
        |_| true,
    )
    .expect("run");
    assert_eq!(one, four);
    let other = tsne(&values, 5, &TsneSettings { seed: 2, ..base }, |_| true).expect("run");
    assert_ne!(one.coords, other.coords);
    assert_eq!(one.iterations, 120);
    assert_eq!(one.exaggeration_iterations, 60);
}

#[test]
fn rejects_bad_input_and_can_be_cancelled() {
    let s = TsneSettings::default();
    assert_eq!(
        tsne(&[0.0; 7], 2, &s, |_| true),
        Err(TsneError::Shape { values: 7, dims: 2 })
    );
    assert_eq!(
        tsne(&[0.0; 100], 2, &s, |_| true),
        Err(TsneError::TooFewEvents {
            events: 50,
            needed: 91
        })
    );
    let mut v = vec![0.5f32; 200];
    v[13] = f32::NAN;
    assert_eq!(
        tsne(
            &v,
            2,
            &TsneSettings {
                perplexity: 5.0,
                ..s.clone()
            },
            |_| true
        ),
        Err(TsneError::NonFinite {
            event: 6,
            parameter: 1
        })
    );
    let (values, _) = blobs(2, 100, 3);
    assert_eq!(
        tsne(
            &values,
            3,
            &TsneSettings {
                perplexity: 10.0,
                ..s
            },
            |p| p.iteration < 5
        ),
        Err(TsneError::Cancelled)
    );
}

#[test]
fn identical_events_do_not_break_the_run() {
    // Saturated events pile up on one value; the map must stay finite.
    let mut values = vec![1.0f32; 300 * 3];
    let (more, _) = blobs(3, 100, 3);
    values.extend(more);
    let map = tsne(
        &values,
        3,
        &TsneSettings {
            perplexity: 10.0,
            ..TsneSettings::default()
        },
        |_| true,
    )
    .expect("run");
    assert!(map.coords.iter().all(|c| c[0].is_finite() && c[1].is_finite()));
}

#[test]
fn downsample_then_map() {
    let (values, labels) = blobs(3, 2000, 6);
    let keep = downsample(labels.len(), 900, 4);
    let picked: Vec<f32> = keep
        .iter()
        .flat_map(|&i| values[i as usize * 6..(i as usize + 1) * 6].iter().copied())
        .collect();
    let picked_labels: Vec<usize> = keep.iter().map(|&i| labels[i as usize]).collect();
    let map = tsne(&picked, 6, &TsneSettings::default(), |_| true).expect("run");
    assert!(nearest_label_agreement(&map.coords, &picked_labels) > 0.98);
}
