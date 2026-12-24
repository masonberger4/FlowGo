//! Reads single files out of a zip archive, without unpacking it.
//!
//! A sample's images are tens of gigabytes, so the archive is never unpacked
//! to disk or held in memory. [`list`] goes through the archive's directory,
//! which sits at its end, and hands over one small [`ZipEntry`] per file;
//! [`read`] then reads one file. The directory is streamed, so what is kept
//! of it is up to the caller: 24 bytes per image is enough.
//!
//! Stored and deflated files are read, with or without the 64-bit records
//! that an archive over 4 GB or 65,535 files needs. Encrypted files, other
//! compression methods and archives split over several files are refused.
//! Every file's checksum is compared, so a damaged archive gives an error
//! and never another file's bytes.

use std::io::{BufReader, ErrorKind, Read, Seek, SeekFrom};

use flate2::Crc;
use flate2::read::DeflateDecoder;

use crate::ImageError;

/// The largest file read from an archive, unpacked: 64 MB. An A8 cell image
/// is 0.2 MB.
pub const MAX_FILE_BYTES: u32 = 64 * 1024 * 1024;

const END: u32 = 0x0605_4b50;
const END64: u32 = 0x0606_4b50;
const END64_LOCATOR: u32 = 0x0706_4b50;
const DIRECTORY_ENTRY: u32 = 0x0201_4b50;
const LOCAL_HEADER: u32 = 0x0403_4b50;

const END_BYTES: usize = 22;
const LOCATOR_BYTES: usize = 20;

const STORED: u16 = 0;
const DEFLATED: u16 = 8;
const DEFLATE64: u16 = 9;
/// Stands for any encrypted file, whatever its method.
const ENCRYPTED: u16 = u16::MAX;

/// Where one file is in an archive, and how it is packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    offset: u64,
    /// Sizes past 32 bits are kept as the largest one, which is refused.
    packed: u32,
    size: u32,
    crc: u32,
    method: u16,
}

impl ZipEntry {
    /// Where the file starts in the archive. Reading files in this order is
    /// one pass over the archive.
    pub fn offset(&self) -> u64 {
        self.offset
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at)) | u64::from(u32_at(bytes, at + 4)) << 32
}

/// An end of file where the archive promised more is damage, not an I/O error.
fn cut_short(error: std::io::Error) -> ImageError {
    if error.kind() == ErrorKind::UnexpectedEof {
        ImageError::BadZip("it ends too early".to_owned())
    } else {
        ImageError::Io(error)
    }
}

/// Where the directory is.
struct Directory {
    start: u64,
    size: u64,
    /// What to add to the offsets in it, for an archive with something in
    /// front.
    shift: u64,
}

fn directory<R: Read + Seek>(reader: &mut R) -> Result<Directory, ImageError> {
    let len = reader.seek(SeekFrom::End(0))?;
    // The end record is followed by a comment of at most 65,535 bytes.
    let tail_len = len.min((END_BYTES + LOCATOR_BYTES + usize::from(u16::MAX)) as u64);
    let tail_start = len - tail_len;
    reader.seek(SeekFrom::Start(tail_start))?;
    let mut tail = Vec::new();
    reader.take(tail_len).read_to_end(&mut tail)?;
    let end = (0..(tail.len() + 1).saturating_sub(END_BYTES))
        .rev()
        .find(|&at| {
            u32_at(&tail, at) == END && at + END_BYTES + usize::from(u16_at(&tail, at + 20)) <= tail.len()
        })
        .ok_or(ImageError::NotZip)?;
    let split = || ImageError::Unsupported("a zip archive split over several files".to_owned());

    if let Some(locator) = end.checked_sub(LOCATOR_BYTES)
        && u32_at(&tail, locator) == END64_LOCATOR
    {
        if u32_at(&tail, locator + 16) > 1 {
            return Err(split());
        }
        reader.seek(SeekFrom::Start(u64_at(&tail, locator + 8)))?;
        let mut record = [0_u8; 56];
        reader.read_exact(&mut record).map_err(cut_short)?;
        if u32_at(&record, 0) != END64 {
            return Err(ImageError::BadZip("its 64-bit end record is missing".to_owned()));
        }
        return Ok(Directory {
            start: u64_at(&record, 48),
            size: u64_at(&record, 40),
            shift: 0,
        });
    }

    if u16_at(&tail, end + 4) != 0 || u16_at(&tail, end + 6) != 0 {
        return Err(split());
    }
    let size = u64::from(u32_at(&tail, end + 12));
    let written = u64::from(u32_at(&tail, end + 16));
    let start = (tail_start + end as u64).checked_sub(size);
    match start.and_then(|start| Some((start, start.checked_sub(written)?))) {
        Some((start, shift)) => Ok(Directory { start, size, shift }),
        None => Err(ImageError::BadZip("its directory is missing".to_owned())),
    }
}

/// The 64-bit sizes and offset of an entry, for those that did not fit its
/// 32-bit fields.
fn widen(mut extra: &[u8], mut fields: [&mut u64; 3]) -> Result<(), ImageError> {
    // Some writers (the zip crate's `large_file`) leave a first record that
    // holds the 32-bit marks again and put the sizes in a second one.
    while extra.len() >= 4 && fields.iter().any(|field| **field == u64::from(u32::MAX)) {
        let (id, len) = (u16_at(extra, 0), usize::from(u16_at(extra, 2)));
        let Some(mut body) = extra.get(4..4 + len) else {
            break;
        };
        if id == 1 {
            for field in &mut fields {
                if **field == u64::from(u32::MAX) {
                    if body.len() < 8 {
                        return Err(ImageError::BadZip("a file's 64-bit size is missing".to_owned()));
                    }
                    **field = u64_at(body, 0);
                    body = &body[8..];
                }
            }
        }
        extra = &extra[4 + len..];
    }
    Ok(())
}

/// Goes through the archive's directory, in the order it is stored, and
/// calls `visit` with each file's path in the archive and its place.
/// Folders are left out.
pub fn list<R: Read + Seek>(reader: &mut R, mut visit: impl FnMut(&str, ZipEntry)) -> Result<(), ImageError> {
    let directory = directory(reader)?;
    reader.seek(SeekFrom::Start(directory.start))?;
    let mut left = directory.size;
    let mut records = BufReader::with_capacity(64 * 1024, reader);
    let mut head = [0_u8; 46];
    let mut names = Vec::new();
    while left >= head.len() as u64 {
        records.read_exact(&mut head).map_err(cut_short)?;
        if u32_at(&head, 0) != DIRECTORY_ENTRY {
            return Err(ImageError::BadZip("its directory is damaged".to_owned()));
        }
        let name_len = usize::from(u16_at(&head, 28));
        let extra_len = usize::from(u16_at(&head, 30));
        names.resize(name_len + extra_len + usize::from(u16_at(&head, 32)), 0);
        records.read_exact(&mut names).map_err(cut_short)?;
        left = left.saturating_sub((head.len() + names.len()) as u64);

        let mut packed = u64::from(u32_at(&head, 20));
        let mut size = u64::from(u32_at(&head, 24));
        let mut offset = u64::from(u32_at(&head, 42));
        // The order of the fields in the 64-bit record.
        widen(
            &names[name_len..name_len + extra_len],
            [&mut size, &mut packed, &mut offset],
        )?;
        let name = String::from_utf8_lossy(&names[..name_len]);
        if name.ends_with(['/', '\\']) {
            continue;
        }
        let encrypted = u16_at(&head, 8) & 1 != 0;
        visit(
            &name,
            ZipEntry {
                offset: offset.saturating_add(directory.shift),
                packed: u32::try_from(packed).unwrap_or(u32::MAX),
                size: u32::try_from(size).unwrap_or(u32::MAX),
                crc: u32_at(&head, 16),
                method: if encrypted { ENCRYPTED } else { u16_at(&head, 10) },
            },
        );
    }
    Ok(())
}

/// Reads one file of the archive, unpacked, and compares its checksum.
pub fn read<R: Read + Seek>(reader: &mut R, entry: &ZipEntry) -> Result<Vec<u8>, ImageError> {
    match entry.method {
        STORED | DEFLATED => {}
        ENCRYPTED => {
            return Err(ImageError::Unsupported(
                "the zip file is protected by a password".to_owned(),
            ));
        }
        DEFLATE64 => {
            return Err(ImageError::Unsupported("Deflate64 compression".to_owned()));
        }
        other => {
            return Err(ImageError::Unsupported(format!("zip compression method {other}")));
        }
    }
    if entry.size > MAX_FILE_BYTES || entry.packed > MAX_FILE_BYTES {
        return Err(ImageError::LimitExceeded(format!(
            "a file of {} bytes in the zip file, more than {MAX_FILE_BYTES}",
            entry.size.max(entry.packed)
        )));
    }
    reader.seek(SeekFrom::Start(entry.offset))?;
    let mut head = [0_u8; 30];
    reader.read_exact(&mut head).map_err(cut_short)?;
    if u32_at(&head, 0) != LOCAL_HEADER {
        return Err(ImageError::BadZip(
            "a file is not where its directory says".to_owned(),
        ));
    }
    let skip = i64::from(u16_at(&head, 26)) + i64::from(u16_at(&head, 28));
    reader.seek(SeekFrom::Current(skip))?;

    let mut packed = Vec::new();
    reader.take(u64::from(entry.packed)).read_to_end(&mut packed)?;
    if packed.len() as u64 != u64::from(entry.packed) {
        return Err(ImageError::BadZip("it ends too early".to_owned()));
    }
    let bytes = if entry.method == STORED {
        packed
    } else {
        let mut bytes = Vec::new();
        // One byte more than promised shows a file longer than it says.
        DeflateDecoder::new(packed.as_slice())
            .take(u64::from(entry.size) + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| ImageError::BadZip(format!("a file could not be unpacked ({e})")))?;
        bytes
    };
    let mut crc = Crc::new();
    crc.update(&bytes);
    if bytes.len() as u64 != u64::from(entry.size) || crc.sum() != entry.crc {
        return Err(ImageError::BadZip("a file's checksum is wrong".to_owned()));
    }
    Ok(bytes)
}
