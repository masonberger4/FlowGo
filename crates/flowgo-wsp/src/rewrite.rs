//! Writing a workspace back with only the edited parts replaced.
//!
//! FlowGo does not rebuild a FlowJo workspace from its own model, which
//! would lose whatever it does not model. It copies the file FlowJo wrote
//! and swaps in new XML for the spans that changed, so every byte it did
//! not touch goes back to FlowJo exactly as it came.

use std::io::{Read, Seek, SeekFrom, Write};

use crate::error::WspError;
use crate::model::Span;

/// New content for one span of the workspace file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// The bytes replaced. An empty span inserts at its start.
    pub span: Span,
    /// What takes their place.
    pub replacement: Vec<u8>,
}

/// Copies the `source_len` bytes of `source` to `out`, replacing the span of
/// each edit with its replacement. With no edits the copy is identical.
///
/// Edits may come in any order but must not overlap or reach past the end
/// of the file.
pub fn rewrite<R: Read + Seek, W: Write>(
    source: &mut R,
    source_len: u64,
    edits: &[Edit],
    out: &mut W,
) -> Result<(), WspError> {
    let mut order: Vec<&Edit> = edits.iter().collect();
    order.sort_by_key(|e| (e.span.start, e.span.end));
    let mut at = 0;
    for edit in &order {
        if edit.span.end < edit.span.start || edit.span.start < at || edit.span.end > source_len {
            return Err(WspError::Span(format!(
                "an edit of bytes {} to {} overlaps another or leaves the file",
                edit.span.start, edit.span.end
            )));
        }
        at = edit.span.end;
    }
    let mut at = 0;
    for edit in order {
        copy(
            source,
            Span {
                start: at,
                end: edit.span.start,
            },
            out,
        )?;
        out.write_all(&edit.replacement)?;
        at = edit.span.end;
    }
    copy(
        source,
        Span {
            start: at,
            end: source_len,
        },
        out,
    )
}

/// Copies one span of the workspace file to `out`, as it is written.
pub fn copy<R: Read + Seek, W: Write>(source: &mut R, span: Span, out: &mut W) -> Result<(), WspError> {
    source.seek(SeekFrom::Start(span.start))?;
    let copied = std::io::copy(&mut source.take(span.len()), out)?;
    if copied == span.len() {
        Ok(())
    } else {
        Err(WspError::Span(format!(
            "the file ends at byte {}, before byte {}",
            span.start + copied,
            span.end
        )))
    }
}
