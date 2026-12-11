//! End-to-end checks of FlowSOM on synthetic data.

use std::sync::atomic::AtomicBool;

use flowgo_cluster::{ClusterError, Events, FlowSom, FlowSomOptions, Som, SomOptions};

/// Four Gaussian-like blobs in three parameters, from a fixed LCG so the
/// test needs no dependency.
fn blobs(per_blob: usize) -> (Vec<Vec<f64>>, Vec<usize>) {
    let centres = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [0.0, 10.0, 5.0],
        [10.0, 10.0, 10.0],
    ];
    let mut state: u64 = 12345;
    let mut unif = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut cols = vec![Vec::new(), Vec::new(), Vec::new()];
    let mut truth = Vec::new();
    for i in 0..per_blob * 4 {
        let b = i % 4;
        for (d, col) in cols.iter_mut().enumerate() {
            // Sum of uniforms: roughly normal, sd about 0.5.
            let noise: f64 = (0..6).map(|_| unif()).sum::<f64>() - 3.0;
            col.push(centres[b][d] + noise * 0.7);
        }
        truth.push(b);
    }
    (cols, truth)
}

fn options(k: usize) -> FlowSomOptions {
    let mut o = FlowSomOptions::default();
    o.som.xdim = 5;
    o.som.ydim = 5;
    o.metacluster.k = k;
    o
}

#[test]
fn recovers_four_blobs() -> Result<(), ClusterError> {
    let (cols, truth) = blobs(500);
    let refs: Vec<&[f64]> = cols.iter().map(Vec::as_slice).collect();
    let events = Events::new(&refs)?;
    let result = FlowSom::run(&events, &options(4), None)?;
    let labels = result.event_metaclusters(&result.event_nodes);

    // Every blob maps to exactly one metacluster and no two blobs share one.
    let mut blob_label = [u32::MAX; 4];
    for (&b, &l) in truth.iter().zip(&labels) {
        if blob_label[b] == u32::MAX {
            blob_label[b] = l;
        }
        assert_eq!(blob_label[b], l, "blob {b} split");
    }
    let mut distinct = blob_label.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 4);

    assert_eq!(result.metaclusters(), 4);
    assert_eq!(result.metacluster_counts(), vec![500; 4]);
    assert_eq!(result.node_counts.iter().sum::<u64>(), 2000);
    assert_eq!(result.tree.len(), 24);
    Ok(())
}

#[test]
fn same_seed_same_result() -> Result<(), ClusterError> {
    let (cols, _) = blobs(200);
    let refs: Vec<&[f64]> = cols.iter().map(Vec::as_slice).collect();
    let events = Events::new(&refs)?;
    let a = FlowSom::run(&events, &options(4), None)?;
    let b = FlowSom::run(&events, &options(4), None)?;
    assert_eq!(a, b);
    Ok(())
}

#[test]
fn scaled_training_keeps_codes_on_data_scale() -> Result<(), ClusterError> {
    let (cols, _) = blobs(200);
    let refs: Vec<&[f64]> = cols.iter().map(Vec::as_slice).collect();
    let events = Events::new(&refs)?;
    let som = Som::train(
        &events,
        &SomOptions {
            xdim: 3,
            ydim: 3,
            scale: true,
            ..SomOptions::default()
        },
        None,
    )?;
    for node in 0..som.nodes() {
        let code = som.code_unscaled(node);
        assert!(code.iter().all(|&v| (-3.0..=13.0).contains(&v)), "{code:?}");
    }
    Ok(())
}

#[test]
fn block_mapping_equals_whole_mapping() -> Result<(), ClusterError> {
    let (cols, _) = blobs(100);
    let refs: Vec<&[f64]> = cols.iter().map(Vec::as_slice).collect();
    let events = Events::new(&refs)?;
    let som = Som::train(
        &events,
        &SomOptions {
            xdim: 3,
            ydim: 3,
            ..SomOptions::default()
        },
        None,
    )?;
    let whole = som.map(&events, None)?;
    let mut blocks = Vec::new();
    for start in (0..events.len()).step_by(64) {
        let end = (start + 64).min(events.len());
        let part: Vec<&[f64]> = cols.iter().map(|c| &c[start..end]).collect();
        blocks.extend(som.map(&Events::new(&part)?, None)?);
    }
    assert_eq!(whole, blocks);
    Ok(())
}

#[test]
fn rejects_bad_input_and_cancels() {
    let a = [1.0, 2.0];
    let b = [1.0];
    assert!(matches!(
        Events::new(&[&a, &b]),
        Err(ClusterError::UnevenColumns { .. })
    ));
    let nan = [1.0, f64::NAN];
    assert!(matches!(
        Events::new(&[&nan]),
        Err(ClusterError::NotFinite { column: 0, event: 1 })
    ));
    assert!(matches!(Events::new(&[]), Err(ClusterError::NoColumns)));

    let cols: [&[f64]; 1] = [&a];
    let Ok(events) = Events::new(&cols) else { return };
    assert!(matches!(
        Som::train(&events, &SomOptions::default(), None),
        Err(ClusterError::TooFewEvents { .. })
    ));

    let (data, _) = blobs(50);
    let refs: Vec<&[f64]> = data.iter().map(Vec::as_slice).collect();
    let Ok(events) = Events::new(&refs) else { return };
    let stop = AtomicBool::new(true);
    assert_eq!(
        FlowSom::run(&events, &options(4), Some(&stop)),
        Err(ClusterError::Cancelled)
    );
}
