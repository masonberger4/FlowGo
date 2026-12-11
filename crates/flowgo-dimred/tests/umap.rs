//! End-to-end checks of UMAP on synthetic events (no sample data).

use flowgo_dimred::{UmapError, UmapSettings, umap, umap_name};

/// `clusters` Gaussian blobs of `per` events in `dims` parameters, centres
/// `gap` apart, spread 1, made with a fixed generator.
fn blobs(clusters: usize, per: usize, dims: usize, gap: f64) -> (Vec<f32>, Vec<usize>) {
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
                let centre = if d % clusters == c { gap } else { 0.0 };
                let g = (-2.0 * uniform().ln()).sqrt() * (std::f64::consts::TAU * uniform()).cos();
                values.push((centre + g) as f32);
            }
            labels.push(c);
        }
    }
    (values, labels)
}

/// Share of events whose nearest other event in the map has their label.
fn agreement(coords: &[f32], dim: usize, labels: &[usize]) -> f64 {
    let n = labels.len();
    let mut same = 0;
    for i in 0..n {
        let mut best = (f32::INFINITY, 0);
        for j in 0..n {
            let d: f32 = (0..dim)
                .map(|c| (coords[i * dim + c] - coords[j * dim + c]).powi(2))
                .sum();
            if j != i && d < best.0 {
                best = (d, j);
            }
        }
        same += usize::from(labels[best.1] == labels[i]);
    }
    same as f64 / n as f64
}

#[test]
fn flowjo_defaults() {
    let s = UmapSettings::default();
    assert_eq!((s.neighbors, s.min_dist, s.components), (15, 0.5, 2));
    assert_eq!(umap_name(0), "UMAP_1");
    assert_eq!(umap_name(1), "UMAP_2");
}

#[test]
fn separates_clusters_from_spectral_start() {
    // Touching blobs, so the graph is one component.
    let (values, labels) = blobs(3, 300, 6, 6.0);
    let mut seen = 0;
    let map = umap(&values, 6, &UmapSettings::default(), |p| {
        seen = p.epoch;
        true
    })
    .expect("run");
    assert_eq!(map.epochs, 500);
    assert_eq!(seen, 500);
    assert!(map.spectral);
    assert_eq!(map.coords.len(), 900 * 2);
    assert!(map.coords.iter().all(|v| v.is_finite()));
    let agree = agreement(&map.coords, 2, &labels);
    assert!(agree > 0.97, "nearest neighbour keeps its cluster {agree}");
    // min_dist 0.5, spread 1 gives umap-learn's curve parameters.
    assert!(
        (map.a - 0.583).abs() < 0.01 && (map.b - 1.334).abs() < 0.01,
        "{} {}",
        map.a,
        map.b
    );
}

#[test]
fn separate_components_and_three_dimensions() {
    // Far-apart blobs: the neighbour graph has one component per blob.
    let (values, labels) = blobs(4, 150, 8, 40.0);
    let settings = UmapSettings {
        components: 3,
        epochs: Some(150),
        ..UmapSettings::default()
    };
    let map = umap(&values, 8, &settings, |_| true).expect("run");
    assert!(map.spectral);
    assert_eq!(map.event(0).len(), 3);
    assert!(agreement(&map.coords, 3, &labels) > 0.99);
}

#[test]
fn same_map_for_any_thread_count() {
    let (values, _) = blobs(3, 120, 5, 6.0);
    let run = |threads| {
        let s = UmapSettings {
            threads,
            epochs: Some(60),
            ..UmapSettings::default()
        };
        umap(&values, 5, &s, |_| true).expect("run").coords
    };
    let one = run(1);
    assert_eq!(one, run(3));
    assert_eq!(one, run(8));
    let other = umap(
        &values,
        5,
        &UmapSettings {
            seed: 2,
            epochs: Some(60),
            ..UmapSettings::default()
        },
        |_| true,
    )
    .expect("run")
    .coords;
    assert_ne!(one, other);
}

#[test]
fn rejects_bad_input_and_stops_when_asked() {
    let s = UmapSettings::default();
    assert!(matches!(
        umap(&[1.0; 7], 2, &s, |_| true),
        Err(UmapError::Shape { .. })
    ));
    assert!(matches!(
        umap(&[1.0; 6], 2, &s, |_| true),
        Err(UmapError::TooFewEvents { .. })
    ));
    let (mut values, _) = blobs(2, 20, 3, 6.0);
    values[7] = f32::NAN;
    assert_eq!(
        umap(&values, 3, &s, |_| true),
        Err(UmapError::NonFinite {
            event: 2,
            parameter: 1
        })
    );
    values[7] = 0.0;
    let bad = UmapSettings {
        min_dist: 2.0,
        ..UmapSettings::default()
    };
    assert!(matches!(
        umap(&values, 3, &bad, |_| true),
        Err(UmapError::Setting(_))
    ));
    assert_eq!(umap(&values, 3, &s, |p| p.epoch < 3), Err(UmapError::Cancelled));
    // Fewer events than neighbours still runs.
    let small = umap(&values[..8 * 3], 3, &s, |_| true).expect("run");
    assert_eq!(small.coords.len(), 16);
}
