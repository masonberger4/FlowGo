//! Compensation and spectral unmixing for FlowGo.
//!
//! A cytometer's detectors each see light from several stains. A
//! [`SpilloverMatrix`] says how much of every stain each detector sees, and
//! applying it turns the raw detector values of an event into one value per
//! stain:
//!
//! * **Compensation** uses as many detectors as stains and inverts the
//!   matrix.
//! * **Spectral unmixing** uses more detectors than stains (all of them, on
//!   an instrument like the BD FACSDiscover A8) and takes the least-squares
//!   fit. Autofluorescence, the glow of the cells themselves, is fitted as
//!   one more signal and so removed from the others.
//!
//! # Where a matrix comes from
//!
//! * The FCS file, when the instrument stored one:
//!   [`keyword::acquisition_matrix`].
//! * FlowJo, from a workspace or a saved matrix file:
//!   [`flowjo::read_matrices`]. [`flowjo::write_matrix`] writes one back.
//! * Single-stain controls, with cells or beads:
//!   [`controls::build_compensation`] and [`controls::build_spectral`].
//!   [`auto::analyze`] finds the stained and unstained events of the
//!   controls for them, with no gates drawn.
//! * Unstained cells, for autofluorescence: [`autofluor`] finds how many
//!   signatures they need, and adds them to a matrix as rows or fits them
//!   cell by cell.
//!
//! # Applying a matrix
//!
//! An [`Unmixer`] is a matrix solved for one file layout. Its results are
//! stored in the event cache as derived columns and read like any other
//! column, a window at a time under the memory budget:
//!
//! ```no_run
//! use flowgo_cache::{CacheConfig, EventCache, MemoryBudget, SourceId};
//! use flowgo_comp::{flowjo, Unmixer};
//! use flowgo_fcs::FcsFile;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let budget = MemoryBudget::default();
//! let cache = EventCache::open("D:/flowgo-cache", CacheConfig::default(), &budget)?;
//! let file = FcsFile::open("A01-Sample_001.fcs")?;
//! let source = SourceId::of(&file)?;
//!
//! let workspace = std::fs::read_to_string("experiment.wsp")?;
//! let matrix = flowjo::read_matrices(&workspace)?.remove(0);
//!
//! let unmixer = Unmixer::for_file(&matrix, &file)?;
//! // Computed in one pass over the file the first time, found in the cache
//! // after that.
//! let columns = unmixer.columns(&cache, &file, source)?;
//! for (name, column) in unmixer.output_names().iter().zip(&columns) {
//!     println!("{name}: {} events", column.len());
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # When the matrix changes
//!
//! A derived column is filed under a hash of the coefficients that produce
//! it. Edit the matrix, make a new [`Unmixer`], and its columns are computed
//! afresh, while columns whose coefficients did not change are reused. The
//! columns of the old matrix are no longer asked for and age out of the
//! cache. Nothing has to be told that the matrix changed.
//!
//! # Matching FlowJo
//!
//! A matrix made in FlowJo is applied as FlowJo declares it: the inverse for
//! a compensation matrix, ordinary least squares for a spectral one, with
//! results named prefix, detector, suffix (`Comp-B5 (575)-A`). Values are
//! computed in 64-bit floats and stored as 32-bit floats unless 64 bits are
//! asked for. FlowJo's own results could not be compared so far, because no
//! workspace written by FlowJo with a matrix in it was available. The
//! arithmetic is checked against an independent least-squares solver in
//! `tools/reference/unmix_reference.py`.

pub mod auto;
pub mod autofluor;
pub mod below_zero;
pub mod borrowed;
pub mod carried;
pub mod controls;
mod derive;
pub mod dyes;
mod error;
pub mod flowjo;
pub mod keyword;
pub mod leftover;
mod linalg;
mod mask;
mod matrix;
pub mod own_light;
pub mod quality;
pub mod suggest;
mod unmix;
mod work;

pub use error::CompError;
pub use mask::EventMask;
pub use matrix::{Output, SpilloverMatrix};
pub use unmix::Unmixer;
pub use work::{DetectorWork, EventWork, GlowRow, GlowWork, StainWork, is_autofluorescence};
