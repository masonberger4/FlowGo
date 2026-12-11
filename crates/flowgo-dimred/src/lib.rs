//! Dimensionality reduction for FlowGo, matching FlowJo's tSNE platform.
//!
//! [`tsne`] maps events with many parameters onto two new parameters,
//! [`TSNE_X`] and [`TSNE_Y`], the names FlowJo gives them. It runs the way
//! FlowJo does by default: exact neighbours from a vantage-point tree,
//! Barnes-Hut gradients and opt-SNE, which ends early exaggeration and the
//! run itself when the KL divergence stops improving. [`downsample`] picks
//! the events to map, as FlowJo's DownSample does before a run.
//!
//! A run is repeatable: the same events, settings and seed give the same
//! map on any machine and with any number of threads.
//!
//! FlowJo's other choices, the ANNOY approximate neighbours and FFT
//! gradients, are not built; FlowJo's maps are themselves random, so FlowGo
//! matches its method and settings, not its numbers.

mod affinity;
mod knn;
mod quadtree;
mod rng;
mod sample;
mod tsne;

pub use sample::downsample;
pub use tsne::{Embedding, Progress, TsneError, TsneSettings, tsne};

/// Name FlowJo gives the first t-SNE parameter.
pub const TSNE_X: &str = "TSNE_X";
/// Name FlowJo gives the second t-SNE parameter.
pub const TSNE_Y: &str = "TSNE_Y";
