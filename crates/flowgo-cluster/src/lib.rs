//! FlowSOM clustering for FlowGo.
//!
//! FlowSOM (Van Gassen et al., Cytometry A, 2015) clusters events in two
//! steps: a self-organizing map gathers the events into a grid of nodes
//! (100 by default), and consensus hierarchical clustering gathers the
//! nodes into a few metaclusters. The map's minimal spanning tree is what
//! FlowJo's FlowSOM plugin and the R package draw.
//!
//! This crate follows the R package's algorithm and defaults (grid 10 by
//! 10, 10 passes, learning rate 0.05 to 0.01, Chebyshev neighbourhood from
//! the 0.67 quantile of grid distances to 0, consensus over 100 rounds of
//! 90% of the nodes with average linkage). Its random numbers are its own,
//! so results match R's in kind, not to the node: a run is the same for
//! the same seed on every machine.
//!
//! Memory: training holds the map (nodes × parameters) and reads events
//! from borrowed columns; mapping writes one `u32` per event and can be
//! done block by block with [`Som::map_into`]. Long steps read a cancel
//! flag every few thousand events.
//!
//! # Example
//!
//! ```
//! use flowgo_cluster::{Events, FlowSom, FlowSomOptions};
//!
//! # fn main() -> Result<(), flowgo_cluster::ClusterError> {
//! // Two parameters, two well separated groups of events.
//! let x: Vec<f64> = (0..400).map(|i| if i % 2 == 0 { 0.0 } else { 100.0 } + (i % 7) as f64).collect();
//! let y: Vec<f64> = (0..400).map(|i| if i % 2 == 0 { 0.0 } else { 100.0 } + (i % 5) as f64).collect();
//! let columns = [x.as_slice(), y.as_slice()];
//! let events = Events::new(&columns)?;
//!
//! let mut options = FlowSomOptions::default();
//! options.som.xdim = 4;
//! options.som.ydim = 4;
//! options.metacluster.k = 2;
//! let result = FlowSom::run(&events, &options, None)?;
//!
//! // Each event's metacluster: the two groups never share one.
//! let labels = result.event_metaclusters(&result.event_nodes);
//! assert_ne!(labels[0], labels[1]);
//! assert!(labels.iter().step_by(2).all(|&l| l == labels[0]));
//! # Ok(())
//! # }
//! ```

mod data;
mod error;
mod hclust;
mod metacluster;
mod mst;
mod rng;
mod som;

use std::sync::atomic::AtomicBool;

pub use data::Events;
pub use error::ClusterError;
pub use hclust::Linkage;
pub use metacluster::{MetaclusterOptions, metacluster};
pub use mst::{Edge, minimal_spanning_tree};
pub use som::{Som, SomOptions};

/// Options of a full FlowSOM run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlowSomOptions {
    /// The map.
    pub som: SomOptions,
    /// The metaclustering.
    pub metacluster: MetaclusterOptions,
}

/// The result of [`FlowSom::run`].
#[derive(Debug, Clone, PartialEq)]
pub struct FlowSom {
    /// The trained map.
    pub som: Som,
    /// Metacluster of each node.
    pub node_metaclusters: Vec<u32>,
    /// The node of each event that was clustered.
    pub event_nodes: Vec<u32>,
    /// Events in each node.
    pub node_counts: Vec<u64>,
    /// The minimal spanning tree of the nodes.
    pub tree: Vec<Edge>,
}

impl FlowSom {
    /// Trains the map on `events`, maps every event to its node,
    /// metaclusters the nodes and builds the tree.
    pub fn run(
        events: &Events<'_>,
        options: &FlowSomOptions,
        cancel: Option<&AtomicBool>,
    ) -> Result<Self, ClusterError> {
        let som = Som::train(events, &options.som, cancel)?;
        let event_nodes = som.map(events, cancel)?;
        let node_metaclusters = metacluster(&som, &options.metacluster, cancel)?;
        let node_counts = count(&event_nodes, som.nodes());
        let tree = minimal_spanning_tree(&som);
        Ok(Self {
            som,
            node_metaclusters,
            event_nodes,
            node_counts,
            tree,
        })
    }

    /// Number of metaclusters.
    pub fn metaclusters(&self) -> usize {
        self.node_metaclusters.iter().max().map_or(0, |&m| m as usize + 1)
    }

    /// The metacluster of each event, from its node (as [`Som::map`] gives).
    pub fn event_metaclusters(&self, event_nodes: &[u32]) -> Vec<u32> {
        event_nodes
            .iter()
            .map(|&n| self.node_metaclusters[n as usize])
            .collect()
    }

    /// Events in each metacluster.
    pub fn metacluster_counts(&self) -> Vec<u64> {
        let mut counts = vec![0u64; self.metaclusters()];
        for (&m, &c) in self.node_metaclusters.iter().zip(&self.node_counts) {
            counts[m as usize] += c;
        }
        counts
    }
}

/// How many entries of `labels` fall in each of `n` bins.
pub fn count(labels: &[u32], n: usize) -> Vec<u64> {
    let mut counts = vec![0u64; n];
    for &l in labels {
        if let Some(c) = counts.get_mut(l as usize) {
            *c += 1;
        }
    }
    counts
}
