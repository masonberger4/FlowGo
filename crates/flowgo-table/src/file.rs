//! An export file that appears complete or not at all.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A file being written under a temporary name next to its final one.
///
/// [`commit`](PendingFile::commit) renames it into place, replacing an older
/// export of the same name. If the export fails or is abandoned first, the
/// temporary file is removed and an older export is left untouched.
pub(crate) struct PendingFile {
    partial: PathBuf,
    target: PathBuf,
    committed: bool,
}

impl PendingFile {
    pub(crate) fn new(target: &Path) -> PendingFile {
        let mut name = target.file_name().map_or_else(OsString::new, OsString::from);
        name.push(".partial");
        PendingFile {
            partial: target.with_file_name(name),
            target: target.to_owned(),
            committed: false,
        }
    }

    /// Where to write.
    pub(crate) fn partial(&self) -> &Path {
        &self.partial
    }

    /// The folder the export goes into.
    pub(crate) fn folder(&self) -> &Path {
        match self.target.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder,
            _ => Path::new("."),
        }
    }

    /// Moves the finished file to its final name.
    pub(crate) fn commit(&mut self) -> std::io::Result<()> {
        std::fs::rename(&self.partial, &self.target)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) {
        if !self.committed {
            // Nothing useful can be done if this fails too.
            let _ = std::fs::remove_file(&self.partial);
        }
    }
}
