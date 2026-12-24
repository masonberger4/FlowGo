//! FlowGo's analysis platforms: models fitted to a population's histogram, as
//! FlowJo's platforms fit them.
//!
//! * [`cell_cycle`]: the share of a population in G0/G1, S and G2/M, from a
//!   histogram of DNA content, with FlowJo's two models, Watson (pragmatic)
//!   and Dean-Jett-Fox.
//! * [`proliferation`]: how far a population has divided, from a histogram of
//!   a dye that halves with each division, with FlowJo's generation model
//!   and statistics (division, proliferation, expansion and replication
//!   indices, percent divided).
//! * [`kinetics`]: a statistic of a parameter against acquisition time, with
//!   FlowJo's thresholds, smoothing and time range statistics.
//!
//! The histogram platforms work on a [`Histogram`] of binned counts and never on events,
//! so a fit takes the same memory for a thousand events or a hundred million.
//! Each platform also gives the working behind its numbers, from the code that
//! gives the numbers: [`cell_cycle::work`], [`proliferation::work`], and
//! [`kinetics::Curve::range_work`] with its neighbours.
//!
//! Nothing here panics on bad input: an empty or flat histogram is an error.

pub mod cell_cycle;
mod fit;
mod histogram;
pub mod kinetics;
pub mod proliferation;

pub use fit::Searched;
pub use histogram::Histogram;
