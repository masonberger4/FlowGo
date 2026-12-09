//! The CSV exporter.
//!
//! The file holds the same cells as the Excel export, one row per line,
//! fields separated by commas, lines ended by a carriage return and a line
//! feed, in UTF-8. A field with a comma, a quote or a line break in it is
//! quoted, with its quotes doubled.
//!
//! No CSV file exported by FlowJo has been compared with this one, so the
//! layout follows FlowJo's Excel export and the details of the format do
//! not claim to match FlowJo's.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::error::TableError;
use crate::file::PendingFile;
use crate::format::Cell;
use crate::sink::TableSink;

/// Writes a table as CSV to any writer, a row at a time.
pub struct CsvSink<W: Write> {
    writer: W,
    /// Whether a byte-order mark is still to be written.
    mark: bool,
    /// The line being built, reused from row to row.
    line: String,
}

impl<W: Write> CsvSink<W> {
    /// A CSV export into `writer`.
    pub fn new(writer: W) -> CsvSink<W> {
        CsvSink {
            writer,
            mark: false,
            line: String::new(),
        }
    }

    /// Starts the file with a UTF-8 byte-order mark. Excel needs it to read
    /// characters outside ASCII, such as µ, correctly when it opens the
    /// file. Most other programs do not expect it.
    #[must_use]
    pub fn with_byte_order_mark(mut self) -> CsvSink<W> {
        self.mark = true;
        self
    }

    /// The writer, once the export is finished.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

impl<W: Write> TableSink for CsvSink<W> {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        self.line.clear();
        if self.mark {
            self.line.push('\u{feff}');
            self.mark = false;
        }
        for (at, cell) in cells.iter().enumerate() {
            if at > 0 {
                self.line.push(',');
            }
            let text = cell.text();
            if text.contains([',', '"', '\n', '\r']) {
                self.line.push('"');
                self.line.push_str(&text.replace('"', "\"\""));
                self.line.push('"');
            } else {
                self.line.push_str(text);
            }
        }
        self.line.push_str("\r\n");
        self.writer.write_all(self.line.as_bytes())?;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), TableError> {
        self.writer.flush()?;
        Ok(())
    }
}

/// Writes a table to a CSV file.
///
/// The file is written under a temporary name and takes its real name when
/// the export finishes, so a failed export never leaves half a table behind
/// or damages an older export.
pub struct CsvFile {
    sink: Option<CsvSink<BufWriter<File>>>,
    pending: PendingFile,
}

impl CsvFile {
    /// Starts a CSV export to `path`.
    pub fn create(path: impl AsRef<Path>) -> Result<CsvFile, TableError> {
        let pending = PendingFile::new(path.as_ref());
        let file = File::create(pending.partial())?;
        Ok(CsvFile {
            sink: Some(CsvSink::new(BufWriter::new(file))),
            pending,
        })
    }

    /// Starts the file with a UTF-8 byte-order mark. See
    /// [`CsvSink::with_byte_order_mark`].
    #[must_use]
    pub fn with_byte_order_mark(mut self) -> CsvFile {
        self.sink = self.sink.map(CsvSink::with_byte_order_mark);
        self
    }
}

impl TableSink for CsvFile {
    fn write_row(&mut self, cells: &[Cell]) -> Result<(), TableError> {
        match &mut self.sink {
            Some(sink) => sink.write_row(cells),
            None => Err(already_finished()),
        }
    }

    fn finish(&mut self) -> Result<(), TableError> {
        // The file is closed before it is renamed.
        let mut sink = self.sink.take().ok_or_else(already_finished)?;
        sink.finish()?;
        drop(sink);
        self.pending.commit()?;
        Ok(())
    }
}

fn already_finished() -> TableError {
    TableError::Io(std::io::Error::other("the export is already finished"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(value: f64, text: &str) -> Cell {
        Cell::Number {
            value,
            text: text.into(),
        }
    }

    #[test]
    fn fields_are_quoted_only_when_they_must_be() {
        let mut sink = CsvSink::new(Vec::new());
        sink.write_row(&[
            Cell::Empty,
            Cell::Text("A, B | Count".into()),
            Cell::Text("plain".into()),
        ])
        .unwrap();
        sink.write_row(&[Cell::Text("say \"hi\"".into()), number(12.5, "12.5"), Cell::Empty])
            .unwrap();
        sink.write_row(&[
            Cell::Text("two\nlines".into()),
            Cell::Text("83.0 %".into()),
            number(7.0, "7"),
        ])
        .unwrap();
        sink.finish().unwrap();
        assert_eq!(
            String::from_utf8(sink.into_inner()).unwrap(),
            ",\"A, B | Count\",plain\r\n\"say \"\"hi\"\"\",12.5,\r\n\"two\nlines\",83.0 %,7\r\n"
        );
    }

    #[test]
    fn the_byte_order_mark_is_written_once() {
        let mut sink = CsvSink::new(Vec::new()).with_byte_order_mark();
        sink.write_row(&[Cell::Text("µ".into())]).unwrap();
        sink.write_row(&[Cell::Text("b".into())]).unwrap();
        assert_eq!(sink.into_inner(), "\u{feff}µ\r\nb\r\n".as_bytes());
    }
}
