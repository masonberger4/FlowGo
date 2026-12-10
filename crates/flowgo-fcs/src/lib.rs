//! Reader for Flow Cytometry Standard (FCS) list-mode files, versions 2.0,
//! 3.0, 3.1 and 3.2.
//!
//! The reader is built around three rules.
//!
//! * **It never crashes on bad input.** Every problem is an [`FcsError`] for
//!   that one file. There is no `unsafe` code and no memory mapping, and the
//!   reader is fuzz-tested.
//! * **It holds almost nothing in memory.** Opening a file scans the TEXT
//!   segment in 64 KiB steps and keeps short keyword values only. Long values,
//!   such as the 340 KB `BDCHORUSDATARECORD` in BD FACSDiscover A8 files, stay
//!   on disk until asked for. Events are read in blocks of about 1 MiB.
//! * **It returns what the file says.** Values come back exactly as stored.
//!   Converting to scale values is a separate, explicit step in [`scale`].
//!
//! # Example
//!
//! ```no_run
//! use flowgo_fcs::FcsFile;
//!
//! # fn main() -> Result<(), flowgo_fcs::FcsError> {
//! let file = FcsFile::open("A01-Sample_001.fcs")?;
//! println!("{} with {} events", file.version(), file.event_count());
//! for p in file.parameters() {
//!     println!("{} ({:?}, {} bits)", p.name, p.data_type, p.bits);
//! }
//! if let Some(well) = file.keyword("$WELLID")? {
//!     println!("well {well}");
//! }
//!
//! // One parameter, whole file.
//! let fsc: Vec<f32> = file.read_column(0)?;
//!
//! // Or block by block, in bounded memory.
//! let mut reader = file.events();
//! let mut column = Vec::<f32>::new();
//! while let Some(block) = reader.next_block()? {
//!     column.clear();
//!     block.column(0, &mut column)?;
//! }
//! # let _ = fsc;
//! # Ok(())
//! # }
//! ```
//!
//! # Dialects handled
//!
//! * Either byte order, and the mixed orders of old 16-bit and 32-bit files.
//! * Integers of 8 to 64 bits in whole bytes, 32-bit and 64-bit floats, and
//!   fixed-width ASCII.
//! * Per-parameter types through `$PnDATATYPE` (FCS 3.2).
//! * Any single-byte delimiter, doubled delimiters as escapes, and the common
//!   non-standard use of doubled delimiters for empty values.
//! * DATA offsets in the HEADER, in TEXT, or both, including files over
//!   99,999,999 bytes and end offsets that are one byte too large.
//! * Supplemental TEXT, and several data sets in one file via `$NEXTDATA`.
//!
//! Not supported, and reported as [`FcsError::Unsupported`]: histogram modes
//! (`$MODE` C and U), integers that are not a whole number of bytes, and
//! delimited ASCII data.
//!
//! # Writing
//!
//! [`write::FcsWriter`] writes FCS 3.1 files of 32-bit floats, one event at
//! a time, for exporting populations.

mod error;
mod file;
mod header;
mod layout;
pub mod scale;
mod source;
mod text;
pub mod write;

pub use error::{FcsError, Warning, WarningKind};
pub use file::{Amplification, EventBlock, EventReader, FcsFile, Parameter, ReadOptions};
pub use header::{Header, Segment, Version};
pub use layout::{DataLayout, DataType, IntegerMask, Sample};
pub use source::ReadAt;
pub use text::{DelimiterMode, Keyword, Keywords, ValueRef};
