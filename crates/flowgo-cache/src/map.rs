//! The one place in FlowGo's engine that uses `unsafe`: mapping part of a
//! cache file into memory.

#![allow(unsafe_code)]

use std::fs::File;
use std::io;

use memmap2::{Mmap, MmapOptions};

/// Maps `len` bytes of `file` starting at `offset`, read-only.
///
/// The caller must have checked that the file is at least `offset + len`
/// bytes long, and `len` must not be zero.
pub(crate) fn map_read_only(file: &File, offset: u64, len: usize) -> io::Result<Mmap> {
    // SAFETY: a mapping is sound as long as the mapped part of the file is
    // not changed or cut short while the mapping lives. The files mapped here
    // are the cache's own pack files, and the cache guarantees that:
    //
    // * A pack is written under a temporary name, flushed, and only then
    //   renamed to the name readers look for. After that its bytes are never
    //   written again. (Its modification time is refreshed now and then,
    //   which does not touch the contents.)
    // * The cache deletes a pack only when no `Column` or `Window` refers to
    //   it, after dropping its mappings.
    // * The cache folder belongs to FlowGo. If another program deletes a pack
    //   while it is mapped, Windows refuses, and other systems keep the
    //   mapped pages valid until they are unmapped. Windows also refuses to
    //   shorten a file that has a mapping.
    //
    // What remains is a read error from the drive itself while a mapped page
    // is being loaded. `CacheConfig::access` can be set to plain reads for a
    // drive that may disappear, such as a removable or network drive.
    unsafe { MmapOptions::new().offset(offset).len(len).map(file) }
}
