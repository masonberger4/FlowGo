//! Reads TIFFs built in memory: the A8's layout, the other pixel types and
//! byte order, and the files the reader has to refuse.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::cell::Cell;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::rc::Rc;

use common::{A8_CHANNELS, Data, Page, Value, a8_like, a8_value, build};
use flowgo_image::{EventImage, ImageError, PixelType, ResolutionUnit};

fn open(bytes: Vec<u8>) -> Result<EventImage<Cursor<Vec<u8>>>, ImageError> {
    EventImage::from_reader(Cursor::new(bytes))
}

/// Counts the bytes read through it.
struct Counting<R> {
    inner: R,
    read: Rc<Cell<u64>>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

impl<R: Seek> Seek for Counting<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

#[test]
fn an_a8_file_gives_six_named_channels() {
    let bytes = a8_like();
    // The same size as a real file, to the byte.
    assert_eq!(bytes.len(), 193_676);
    let image = open(bytes).unwrap();
    let names: Vec<_> = image
        .channels()
        .iter()
        .map(|c| c.name.as_deref().unwrap())
        .collect();
    assert_eq!(names, A8_CHANNELS);
    for channel in image.channels() {
        assert_eq!((channel.width, channel.height), (104, 77));
        assert_eq!(channel.pixel_type, PixelType::F32);
        let resolution = channel.resolution.unwrap();
        assert!((resolution.x - 73.333).abs() < 0.001);
        assert_eq!(resolution.y, 88.0);
        assert_eq!(resolution.unit, ResolutionUnit::Centimeter);
    }
    assert_eq!(image.channel_index("SSC (Imaging)"), Some(2));
    assert_eq!(image.channel_index("SSC"), None);
}

#[test]
fn every_pixel_of_every_channel_comes_back_as_stored() {
    let mut image = open(a8_like()).unwrap();
    for c in 0..6 {
        let pixels = image.read_channel(c).unwrap();
        assert_eq!((pixels.width, pixels.height), (104, 77));
        assert_eq!(pixels.data.len(), 104 * 77);
        for y in 0..77 {
            for x in 0..104 {
                assert_eq!(
                    pixels.get(x, y),
                    Some(a8_value(c, x, y)),
                    "channel {c} at {x},{y}"
                );
            }
        }
    }
    // Channels can be read again and in any order.
    assert_eq!(
        image.read_channel(0).unwrap().get(103, 76),
        Some(a8_value(0, 103, 76))
    );
}

#[test]
fn a_buffer_can_be_reused_between_channels() {
    let mut image = open(a8_like()).unwrap();
    let mut buffer = vec![99.0; 5];
    assert_eq!(image.read_channel_into(4, &mut buffer).unwrap(), (104, 77));
    assert_eq!(buffer.len(), 104 * 77);
    assert_eq!(buffer[0], a8_value(4, 0, 0));
    assert_eq!(image.read_channel_into(1, &mut buffer).unwrap(), (104, 77));
    assert_eq!(buffer.len(), 104 * 77);
    assert_eq!(buffer[104], a8_value(1, 0, 1));
}

#[test]
fn opening_reads_the_directories_and_a_channel_reads_only_its_own_pixels() {
    let bytes = a8_like();
    let read = Rc::new(Cell::new(0));
    let reader = Counting {
        inner: Cursor::new(bytes),
        read: Rc::clone(&read),
    };
    let mut image = EventImage::from_reader(reader).unwrap();
    let opening = read.get();
    assert!(opening < 2048, "opening read {opening} bytes");

    image.read_channel(2).unwrap();
    assert_eq!(read.get() - opening, 104 * 77 * 4);
}

#[test]
fn big_endian_whole_number_and_multi_strip_pages_are_read() {
    let u16s: Vec<u16> = (0..7 * 5).map(|i| i * 1000).collect();
    let u8s: Vec<u8> = (0..4 * 3).map(|i| i * 20).collect();
    let floats: Vec<f32> = (0..6 * 4).map(|i| i as f32 - 7.5).collect();
    for big in [false, true] {
        let pages = [
            Page::new("sixteen", 7, 5, Data::U16(u16s.clone())).strips_of(2),
            Page::new("eight", 4, 3, Data::U8(u8s.clone())).strips_of(1),
            Page::new("float", 6, 4, Data::F32(floats.clone())).strips_of(3),
        ];
        let mut image = open(build(&pages, big)).unwrap();
        let kinds: Vec<_> = image.channels().iter().map(|c| c.pixel_type).collect();
        assert_eq!(kinds, [PixelType::U16, PixelType::U8, PixelType::F32]);
        let sixteen = image.read_channel(0).unwrap();
        assert_eq!(
            sixteen.data,
            u16s.iter().map(|&v| f32::from(v)).collect::<Vec<_>>(),
            "big {big}"
        );
        let eight = image.read_channel(1).unwrap();
        assert_eq!(
            eight.data,
            u8s.iter().map(|&v| f32::from(v)).collect::<Vec<_>>(),
            "big {big}"
        );
        assert_eq!(image.read_channel(2).unwrap().data, floats, "big {big}");
    }
}

#[test]
fn a_page_larger_than_one_read_step_is_read_whole() {
    // 300 by 200 floats are 240,000 bytes, several 64 KiB steps.
    let data: Vec<f32> = (0..300 * 200).map(|i| i as f32 * 0.5).collect();
    let mut image = open(build(
        &[Page::new("large", 300, 200, Data::F32(data.clone()))],
        false,
    ))
    .unwrap();
    assert_eq!(image.read_channel(0).unwrap().data, data);
}

#[test]
fn optional_tags_may_be_missing() {
    let data = Data::U8(vec![1, 2, 3, 4, 5, 6]);
    // No name, no resolution, no strip byte counts, no rows per strip, and
    // none of the tags whose default is what a gray page needs.
    let mut page = Page::new("x", 3, 2, data);
    page.name = None;
    for tag in [259, 277, 278, 279, 282, 283, 296, 339] {
        page = page.without(tag);
    }
    let mut image = open(build(&[page], false)).unwrap();
    let channel = &image.channels()[0];
    assert_eq!(channel.name, None);
    assert_eq!(channel.resolution, None);
    assert_eq!(channel.pixel_type, PixelType::U8);
    assert_eq!(
        image.read_channel(0).unwrap().data,
        [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
    );
}

#[test]
fn a_name_or_resolution_that_cannot_be_read_is_left_out() {
    let data = Data::U8(vec![0; 4]);
    let page = Page::new("x", 2, 2, data)
        .with(285, Value::Long(7))
        .with(282, Value::Rational(5, 0))
        .with(296, Value::Short(2));
    let image = open(build(&[page], false)).unwrap();
    assert_eq!(image.channels()[0].name, None);
    assert_eq!(image.channels()[0].resolution, None);

    let inch = Page::new("y", 2, 2, Data::U8(vec![0; 4])).with(296, Value::Short(2));
    let image = open(build(&[inch], false)).unwrap();
    assert_eq!(image.channels()[0].resolution.unwrap().unit, ResolutionUnit::Inch);
}

fn small() -> Page {
    Page::new("small", 4, 3, Data::F32((0..12).map(|i| i as f32).collect()))
}

#[test]
fn files_that_are_not_tiff_are_refused() {
    assert!(matches!(open(Vec::new()), Err(ImageError::NotTiff)));
    assert!(matches!(open(b"FCS3.2  ".to_vec()), Err(ImageError::NotTiff)));
    assert!(matches!(
        open(b"II\x2b\x00\x08\x00\x00\x00".to_vec()),
        Err(ImageError::Unsupported(_))
    ));
    assert!(matches!(
        open(b"II\x2a\x00\x00\x00\x00\x00".to_vec()),
        Err(ImageError::BadFile(_))
    ));
    let mut wrong_version = build(&[small()], false);
    wrong_version[2] = 41;
    assert!(matches!(open(wrong_version), Err(ImageError::NotTiff)));
}

#[test]
fn unsupported_pages_are_named_as_such() {
    let cases = [
        ("compression", small().with(259, Value::Short(5))),
        (
            "color",
            small()
                .with(277, Value::Short(3))
                .with(258, Value::Shorts(vec![8, 8, 8])),
        ),
        ("tiles", small().with(322, Value::Short(16))),
        ("64-bit floats", small().with(258, Value::Short(64))),
        (
            "signed whole numbers",
            small().with(258, Value::Short(16)).with(339, Value::Short(2)),
        ),
        ("one bit per pixel", small().without(258).without(339)),
    ];
    for (what, page) in cases {
        let result = open(build(&[page], false));
        assert!(
            matches!(result, Err(ImageError::Unsupported(_))),
            "{what}: {result:?}"
        );
    }
}

#[test]
fn malformed_pages_are_errors() {
    let cases = [
        ("no width", small().without(256)),
        ("no strips", small().without(273)),
        ("zero height", small().with(257, Value::Short(0))),
        ("zero rows per strip", small().with(278, Value::Short(0))),
        ("too few strips", small().with(278, Value::Short(1))),
        ("too many strips", small().with(273, Value::Longs(vec![16, 32]))),
        ("short strip", small().with(279, Value::Long(47))),
        ("strip past the end", small().with(273, Value::Long(100_000))),
        ("width as text", small().with(256, Value::Ascii("4".to_owned()))),
        (
            "empty width",
            small().with(
                256,
                Value::Raw {
                    kind: 3,
                    count: 0,
                    bytes: Vec::new(),
                },
            ),
        ),
        (
            "value past the end",
            small().with(
                273,
                Value::Raw {
                    kind: 4,
                    count: 1,
                    bytes: vec![0xFF; 4],
                },
            ),
        ),
    ];
    for (what, page) in cases {
        let result = open(build(&[page], false));
        assert!(
            matches!(result, Err(ImageError::BadFile(_))),
            "{what}: {result:?}"
        );
    }
}

#[test]
fn a_page_over_the_pixel_limit_is_refused_before_anything_is_allocated() {
    let page = small()
        .with(256, Value::Long(100_000))
        .with(257, Value::Long(100_000));
    assert!(matches!(
        open(build(&[page], false)),
        Err(ImageError::LimitExceeded(_))
    ));
}

fn le32(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

/// Where a directory keeps the offset of the next one.
fn link_of(bytes: &[u8], directory: usize) -> usize {
    let entries = u16::from_le_bytes([bytes[directory], bytes[directory + 1]]) as usize;
    directory + 2 + entries * 12
}

#[test]
fn a_page_list_that_loops_is_an_error() {
    let mut bytes = build(&[small(), small()], false);
    let first = le32(&bytes, 4);
    let second = le32(&bytes, link_of(&bytes, first));
    let last_link = link_of(&bytes, second);
    assert_eq!(le32(&bytes, last_link), 0);
    // Point the last directory back at the first.
    bytes[last_link..last_link + 4].copy_from_slice(&(first as u32).to_le_bytes());
    assert!(matches!(open(bytes), Err(ImageError::BadFile(m)) if m.contains("loops")));
}

#[test]
fn a_file_with_no_pages_or_too_many_is_an_error() {
    let mut none = build(&[small()], false);
    none[4..8].copy_from_slice(&[0; 4]);
    assert!(matches!(open(none), Err(ImageError::BadFile(_))));

    let pages = vec![Page::new("p", 1, 1, Data::U8(vec![7])); flowgo_image::MAX_CHANNELS + 1];
    assert!(matches!(
        open(build(&pages, false)),
        Err(ImageError::LimitExceeded(_))
    ));
    let at_the_limit = &pages[..flowgo_image::MAX_CHANNELS];
    assert_eq!(
        open(build(at_the_limit, false)).unwrap().channels().len(),
        flowgo_image::MAX_CHANNELS
    );
}

#[test]
fn a_channel_index_past_the_end_is_out_of_range() {
    let mut image = open(build(&[small()], false)).unwrap();
    assert!(matches!(image.read_channel(1), Err(ImageError::OutOfRange(_))));
    assert_eq!(image.read_channel(0).unwrap().data.len(), 12);
}

#[test]
fn a_file_that_shrinks_after_opening_fails_the_read_and_nothing_else() {
    /// Reports the end of the file once `ended` is set.
    struct Ending {
        inner: Cursor<Vec<u8>>,
        ended: Rc<Cell<bool>>,
    }
    impl Read for Ending {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.ended.get() {
                Ok(0)
            } else {
                self.inner.read(buf)
            }
        }
    }
    impl Seek for Ending {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.inner.seek(pos)
        }
    }
    let ended = Rc::new(Cell::new(false));
    let reader = Ending {
        inner: Cursor::new(a8_like()),
        ended: Rc::clone(&ended),
    };
    let mut image = EventImage::from_reader(reader).unwrap();
    image.read_channel(5).unwrap();
    ended.set(true);
    assert!(matches!(image.read_channel(5), Err(ImageError::Io(_))));
    ended.set(false);
    assert_eq!(image.read_channel(5).unwrap().get(0, 0), Some(a8_value(5, 0, 0)));
}
