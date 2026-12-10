//! Damaged files: whatever the bytes are, the reader returns a result and
//! does not panic, hang or ask for more memory than the file's own size.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::Cursor;

use common::{Data, Page, build, last_directory_end};
use flowgo_image::EventImage;

/// Opens the bytes and, when that works, reads every channel. Returns how
/// many channels were read in full.
fn exercise(bytes: Vec<u8>) -> usize {
    let size = bytes.len();
    let Ok(mut image) = EventImage::from_reader(Cursor::new(bytes)) else {
        return 0;
    };
    let mut read = 0;
    for index in 0..image.channels().len() {
        if let Ok(pixels) = image.read_channel(index) {
            assert_eq!(pixels.data.len(), pixels.width as usize * pixels.height as usize);
            // Pixels come from the file, so there cannot be more than bytes.
            assert!(pixels.data.len() <= size);
            read += 1;
        }
    }
    read
}

fn sample(big: bool) -> Vec<u8> {
    let pages = [
        Page::new(
            "LightLoss (Imaging)",
            5,
            4,
            Data::F32((0..20).map(|i| i as f32 * 0.1).collect()),
        ),
        Page::new("FSC", 3, 4, Data::U16((0..12).collect())).strips_of(2),
        Page::new("SSC (Imaging)", 2, 2, Data::U8(vec![1, 2, 3, 4])),
    ];
    build(&pages, big)
}

#[test]
fn the_undamaged_sample_reads_in_full() {
    assert_eq!(exercise(sample(false)), 3);
    assert_eq!(exercise(sample(true)), 3);
}

#[test]
fn a_file_cut_at_any_length_is_handled() {
    for big in [false, true] {
        let whole = sample(big);
        let directories_end = last_directory_end(&whole, big);
        for len in 0..whole.len() {
            let read = exercise(whole[..len].to_vec());
            if len < directories_end {
                // A page's pixels or its directory are gone.
                assert_eq!(read, 0, "cut at {len}");
            } else {
                // Only the last page's name or resolution is gone, and the
                // reader does without those.
                assert_eq!(read, 3, "cut at {len}");
            }
        }
    }
}

#[test]
fn any_single_damaged_byte_is_handled() {
    for big in [false, true] {
        let whole = sample(big);
        for at in 0..whole.len() {
            for value in [
                0x00,
                0x01,
                0x7F,
                0x80,
                0xFF,
                whole[at] ^ 0x01,
                whole[at] ^ 0x10,
                whole[at].wrapping_add(1),
            ] {
                let mut damaged = whole.clone();
                damaged[at] = value;
                exercise(damaged);
            }
        }
    }
}

#[test]
fn random_damage_is_handled() {
    // A fixed-seed xorshift generator, so a failure can be run again.
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for big in [false, true] {
        let whole = sample(big);
        for _ in 0..20_000 {
            let mut damaged = whole.clone();
            for _ in 0..=(next() % 6) {
                let at = (next() % damaged.len() as u64) as usize;
                damaged[at] = (next() >> 24) as u8;
            }
            if next() % 4 == 0 {
                damaged.truncate((next() % (damaged.len() as u64 + 1)) as usize);
            }
            exercise(damaged);
        }
    }
}

#[test]
fn random_bytes_after_a_tiff_header_are_handled() {
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..5_000 {
        let len = 8 + (next() % 600) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| (next() >> 32) as u8).collect();
        bytes[..4].copy_from_slice(if round % 2 == 0 {
            b"II\x2a\x00"
        } else {
            b"MM\x00\x2a"
        });
        // Keep the first directory inside the file, so that it is parsed.
        let first = 8 + (next() % (len as u64 - 7)) as u32;
        let first = if round % 2 == 0 {
            first.to_le_bytes()
        } else {
            first.to_be_bytes()
        };
        bytes[4..8].copy_from_slice(&first);
        exercise(bytes);
    }
}
