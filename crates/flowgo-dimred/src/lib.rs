//! Dimensionality reduction for FlowGo, matching FlowJo's tSNE and UMAP.
//!
//! [`tsne`] maps events with many parameters onto two new parameters,
//! [`TSNE_X`] and [`TSNE_Y`], the names FlowJo gives them. It runs the way
//! FlowJo does by default: exact neighbours from a vantage-point tree,
//! Barnes-Hut gradients and opt-SNE, which ends early exaggeration and the
//! run itself when the KL divergence stops improving. [`downsample`] picks
//! the events to map, as FlowJo's DownSample does before a run.
//!
//! [`umap`] maps events the way umap-learn does, with FlowJo's UMAP
//! defaults: Euclidean distance, 15 neighbours, minimum distance 0.5 and
//! two components, a spectral starting layout and 200 or 500 epochs.
//!
//! A run is repeatable: the same events, settings and seed give the same
//! map on any machine and with any number of threads.
//!
//! FlowJo's other choices, the ANNOY approximate neighbours and FFT
//! gradients, are not built; FlowJo's maps are themselves random, so FlowGo
//! matches its method and settings, not its numbers.

mod affinity;
mod fuzzy;
mod knn;
mod quadtree;
mod rng;
mod sample;
mod spectral;
mod tsne;
mod umap;

pub use sample::downsample;
pub use tsne::{Embedding, Progress, TsneError, TsneSettings, tsne};
pub use umap::{
    MAX_COMPONENTS as UMAP_MAX_COMPONENTS, UmapEmbedding, UmapError, UmapProgress, UmapSettings, umap,
};

/// Name FlowJo gives the first t-SNE parameter.
pub const TSNE_X: &str = "TSNE_X";
/// Name FlowJo gives the second t-SNE parameter.
pub const TSNE_Y: &str = "TSNE_Y";

/// Name of UMAP parameter `i`, from 0: "UMAP_1", "UMAP_2" and so on. Not
/// yet checked against a FlowJo workspace that holds a UMAP run.
pub fn umap_name(i: usize) -> String {
    format!("UMAP_{}", i + 1)
}
