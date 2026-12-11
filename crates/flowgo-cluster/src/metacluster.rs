//! Consensus metaclustering of the map's nodes, the way FlowSOM's
//! `metaClustering_consensus` calls ConsensusClusterPlus: repeated
//! average-linkage clustering of random subsets of the nodes, then
//! average-linkage clustering of how often each pair ended up together.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::hclust::{Linkage, cut, hclust};
use crate::rng::Rng;
use crate::{ClusterError, Som};

/// Options of [`metacluster`]. The defaults are FlowSOM's.
#[derive(Debug, Clone, PartialEq)]
pub struct MetaclusterOptions {
    /// Number of metaclusters (FlowSOM `nClus`, default 10).
    pub k: usize,
    /// Resampling rounds (default 100).
    pub reps: usize,
    /// Share of the nodes drawn in each round (default 0.9).
    pub p_item: f64,
    /// Linkage inside each round (default average).
    pub inner_linkage: Linkage,
    /// Linkage of the final clustering of the consensus (default average).
    pub final_linkage: Linkage,
    /// Seed of the resampling.
    pub seed: u64,
}

impl Default for MetaclusterOptions {
    fn default() -> Self {
        Self {
            k: 10,
            reps: 100,
            p_item: 0.9,
            inner_linkage: Linkage::Average,
            final_linkage: Linkage::Average,
            seed: 42,
        }
    }
}

/// The metacluster of each node of `som`, numbered from 0.
pub fn metacluster(
    som: &Som,
    options: &MetaclusterOptions,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<u32>, ClusterError> {
    let n = som.nodes();
    let k = options.k;
    if k == 0 || k > n {
        return Err(ClusterError::BadOption(
            "the number of metaclusters must be between 1 and the number of nodes",
        ));
    }
    if options.reps == 0 {
        return Err(ClusterError::BadOption("consensus needs at least one round"));
    }
    if !(options.p_item > 0.0 && options.p_item <= 1.0) {
        return Err(ClusterError::BadOption(
            "the share of nodes per round must be above 0 and at most 1",
        ));
    }
    let dist: Vec<f64> = (0..n)
        .flat_map(|a| {
            (0..n).map(move |b| {
                som.code(a)
                    .iter()
                    .zip(som.code(b))
                    .map(|(x, y)| (x - y) * (x - y))
                    .sum::<f64>()
                    .sqrt()
            })
        })
        .collect();

    let take = ((n as f64 * options.p_item).floor() as usize).max(1);
    let mut together = vec![0u32; n * n];
    let mut sampled = vec![0u32; n * n];
    let mut rng = Rng::new(options.seed);
    let mut sub = Vec::with_capacity(take * take);
    for _ in 0..options.reps {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(ClusterError::Cancelled);
        }
        let mut items = rng.sample(n, take);
        items.sort_unstable();
        sub.clear();
        for &a in &items {
            sub.extend(items.iter().map(|&b| dist[a * n + b]));
        }
        let labels = cut(take, &hclust(take, &sub, options.inner_linkage), k.min(take));
        for (i, &a) in items.iter().enumerate() {
            for (j, &b) in items.iter().enumerate() {
                sampled[a * n + b] += 1;
                if labels[i] == labels[j] {
                    together[a * n + b] += 1;
                }
            }
        }
    }

    let consensus_distance: Vec<f64> = together
        .iter()
        .zip(&sampled)
        .enumerate()
        .map(|(idx, (&t, &s))| {
            if idx / n == idx % n {
                0.0
            } else if s == 0 {
                1.0
            } else {
                1.0 - f64::from(t) / f64::from(s)
            }
        })
        .collect();
    Ok(cut(n, &hclust(n, &consensus_distance, options.final_linkage), k))
}
