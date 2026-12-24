//! Reading images inside a zip archive, against archives another library
//! writes, and against damaged ones.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Cursor, Write};

use flowgo_image::ImageError;
use flowgo_image::zip::{ZipEntry, list, read};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Three files: deflated, stored, and one with the 64-bit size fields.
fn files() -> Vec<(&'static str, Vec<u8>, SimpleFileOptions)> {
    let options = SimpleFileOptions::default();
    vec![
        (
            "S/00000000/S_00000001.tiff",
            (0..5000_u32).flat_map(|v| (v / 7).to_le_bytes()).collect(),
            options.compression_method(CompressionMethod::Deflated),
        ),
        (
            "S/00000000/S_00000002.tiff",
            vec![7; 300],
            options.compression_method(CompressionMethod::Stored),
        ),
        (
            "S/00010000/S_00010000.tiff",
            vec![9; 70_000],
            options.large_file(true),
        ),
    ]
}

fn archive(comment: &str) -> Vec<u8> {
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    out.set_comment(comment);
    out.add_directory("S/", SimpleFileOptions::default()).unwrap();
    for (name, bytes, options) in files() {
        out.start_file(name, options).unwrap();
        out.write_all(&bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn entries(bytes: &[u8]) -> Result<Vec<(String, ZipEntry)>, ImageError> {
    let mut found = Vec::new();
    list(&mut Cursor::new(bytes), |name, entry| {
        found.push((name.to_owned(), entry));
    })?;
    Ok(found)
}

fn check(bytes: &[u8]) {
    let found = entries(bytes).unwrap();
    let wanted = files();
    assert_eq!(found.len(), wanted.len());
    for ((name, entry), (wanted_name, wanted_bytes, _)) in found.iter().zip(&wanted) {
        assert_eq!(name, wanted_name);
        assert_eq!(&read(&mut Cursor::new(bytes), entry).unwrap(), wanted_bytes);
    }
}

#[test]
fn reads_stored_and_deflated_files() {
    check(&archive(""));
    check(&archive("a comment after the end record"));
}

#[test]
fn reads_an_archive_with_something_in_front() {
    let mut bytes = b"a self-extracting program".to_vec();
    bytes.extend(archive(""));
    check(&bytes);
}

/// The end of an archive too large for 32-bit offsets, on a small one.
#[test]
fn reads_64_bit_end_records_and_offsets() {
    let mut bytes = archive("");
    let end = bytes.len() - 22;
    let field = |at: usize| u64::from(u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()));
    let (size, start) = (field(end + 12), field(end + 16) as usize);
    bytes.truncate(end);
    // The first file's offset moves to a 64-bit field.
    let offset = bytes[start + 42..start + 46].to_vec();
    if u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap()) != 0x0201_4b50 {
        panic!("the directory is not where it was expected");
    }
    let name_len = u16::from_le_bytes([bytes[start + 28], bytes[start + 29]]) as usize;
    assert_eq!(&bytes[start + 30..start + 32], &[0, 0], "no extra field yet");
    bytes[start + 42..start + 46].fill(0xff);
    bytes[start + 30] = 12;
    let mut extra = vec![1, 0, 8, 0];
    extra.extend(offset);
    extra.extend([0; 4]);
    let at = start + 46 + name_len;
    bytes.splice(at..at, extra);

    let record = bytes.len() as u64;
    bytes.extend(0x0606_4b50_u32.to_le_bytes());
    bytes.extend(44_u64.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(4_u64.to_le_bytes());
    bytes.extend(4_u64.to_le_bytes());
    bytes.extend((size + 12).to_le_bytes());
    bytes.extend((start as u64).to_le_bytes());
    bytes.extend(0x0706_4b50_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(record.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(0x0605_4b50_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0xff; 12]);
    bytes.extend([0; 2]);
    check(&bytes);
}

#[test]
fn refuses_what_is_not_a_whole_archive() {
    assert!(matches!(entries(b"plain text"), Err(ImageError::NotZip)));
    assert!(matches!(entries(b""), Err(ImageError::NotZip)));
    let bytes = archive("");
    assert!(matches!(
        entries(&bytes[..bytes.len() / 2]),
        Err(ImageError::NotZip)
    ));
}

/// No damaged byte may crash the reader or give other bytes than were packed.
#[test]
fn damage_gives_an_error_and_never_wrong_bytes() {
    let whole = archive("");
    let wanted = files();
    for at in 0..whole.len() {
        let mut bytes = whole.clone();
        bytes[at] ^= 0x5a;
        let Ok(found) = entries(&bytes) else { continue };
        for (name, entry) in found {
            let Ok(got) = read(&mut Cursor::new(&bytes), &entry) else {
                continue;
            };
            if let Some((_, packed, _)) = wanted.iter().find(|(wanted, _, _)| *wanted == name) {
                assert!(got == *packed, "byte {at} changed {name} without an error");
            }
        }
    }
}
