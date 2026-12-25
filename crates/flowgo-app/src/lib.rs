//! The engine behind the FlowGo window.
//!
//! This crate is everything the app does between the interface and the
//! engine's building blocks (the FCS reader, the event cache, the workspace
//! journal), and nothing about windows or web views. The Tauri shell is a
//! thin wrapper around it, which keeps two things true:
//!
//! * **The app can be tested without a window.** The tests here drive a
//!   [`Session`] directly, and the browser tests of the interface run
//!   against the same [`dispatch`] through a small test host
//!   (`examples/devhost.rs`).
//! * **The interface holds no event data.** It asks for a sample list, a
//!   state, or a plot [`Frame`] of binned counts. Events stay in the engine,
//!   inside its memory budget.
//!
//! # What is here
//!
//! * [`Session`]: one open workspace, its samples, undo and redo, the event
//!   cache and the memory budget.
//! * [`dispatch`]: the session's commands by name, with JSON in and out.
//!   The module [`api`] lists them.
//! * [`sample`]: how samples are stored in the workspace journal.
//! * [`plot`]: plot frames, the counts of a plot with its axes ready to draw.
//! * [`gating`]: gates, axis scales and statistics in the form the interface
//!   sends and receives, and [`analysis`]: the session's commands for them.
//! * [`groups`]: named sample groups, their rules and their gates.
//! * [`layout`]: layouts, pages of plots and overlays, and their PNG export.
//! * [`plate`]: plate heat maps, one statistic of one population per well.
//! * [`plate_picture`]: a heat map written as a picture file (`plate.export`).
//! * [`picture`]: a plot with its gates as a PNG (`plot.picture`).
//! * [`flowjo`]: opening a FlowJo workspace and saving one for FlowJo.
//! * [`comp`]: a compensation or unmixing matrix from control samples.
//! * [`cellcycle`]: cell cycle analysis of a population (`platforms.cellcycle`).
//! * [`proliferation`]: dye dilution analysis of a population (`platforms.proliferation`).
//! * [`kinetics`]: a statistic of a population against time (`platforms.kinetics`).
//!
//! # Adding a feature
//!
//! Store the feature's objects in the journal under kinds of its own, change
//! them through a [`flowgo_journal::Command`], and add its commands to
//! [`api`]. Undo, redo, and saving need nothing more.

pub mod analysis;
pub mod api;
pub mod assistant;
pub mod auto;
pub mod auto_beads;
pub mod auto_record;
mod binned;
pub mod cellcycle;
pub mod comp;
pub mod conditions;
pub mod controlmap;
pub mod derived;
pub mod doubtful;
pub mod embed;
mod error;
pub mod export;
pub mod fit;
pub mod flowjo;
pub mod gate_copies;
mod gate_marks;
pub mod gating;
pub mod groups;
mod image_files;
pub mod image_measure;
pub mod images;
pub mod keywords;
pub mod kinetics;
pub mod layout;
pub mod legendplex;
pub mod live_elsewhere;
pub mod live_lines;
pub mod lost_gates;
pub mod map_controls;
pub mod math;
pub mod math_cellcycle;
mod math_event;
mod math_export;
mod math_fit;
pub mod math_kinetics;
pub mod math_legendplex;
pub mod math_proliferation;
pub mod math_qfacs;
pub mod off_scale;
pub mod off_scale_results;
pub mod overlays;
mod page_data;
mod page_titles;
pub mod picture;
pub mod plate;
pub mod plate_far;
pub mod plate_picture;
pub mod platemap;
pub mod platemap_read;
pub mod plot;
pub mod positive;
pub mod proliferation;
pub mod qfacs;
pub mod sample;
mod session;
pub mod tables;
mod template_layouts;
pub mod templates;
mod unsteady;
pub mod versions;

pub use api::{Reply, dispatch};
pub use error::AppError;
pub use gating::{GateReport, GateSpec, PopulationRow, ScaleRow, ScaleSpec, Span, StatSpec, TreeReply};
pub use plot::Frame;
pub use sample::{PanelParameter, PanelRecord, SampleRecord};
pub use session::{
    AddReport, AppInfo, HistoryRow, MemoryReport, Recent, SampleRow, Session, SessionConfig, Skipped,
    StepReport, WORKSPACE_EXTENSION, WorkspaceState,
};
