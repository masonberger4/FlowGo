//! Checks the reader against real cell images that are not in the repository.
//!
//! Lab data is private and is never committed. Point this test at it with
//! `FLOWGO_IMAGE_SAMPLE`, the path of one TIFF or of a folder of them (its
//! sub-folders are not searched). With the variable unset the test passes
//! without doing anything.
//!
//! ```text
//! FLOWGO_IMAGE_SAMPLE=/path/to/00000000 cargo test -p flowgo-image --test private_sample -- --nocapture
//! ```
//!
//! Every file must open as an A8 cell image: six named channels of 104 by 77
//! 32-bit floats, every pixel finite. The test prints one line per file.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use flowgo_image::{EventImage, EventImageName, PixelType, Region, automatic_threshold, background};

const A8_CHANNELS: [&str; 6] = [
    "LightLoss (Imaging)",
    "FSC",
    "SSC (Imaging)",
    "Imaging_BP/534/46/LP/505",
    "Imaging_BP/598/60/LP/570",
    "Imaging_BP/788/225/LP/675",
];

fn is_tiff(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tiff") || e.eq_ignore_ascii_case("tif"))
}

fn check(path: &Path) {
    let mut image = EventImage::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let names: Vec<_> = image
        .channels()
        .iter()
        .map(|c| c.name.clone().unwrap_or_default())
        .collect();
    assert_eq!(names, A8_CHANNELS, "{}", path.display());
    let mut ranges = Vec::new();
    for index in 0..image.channels().len() {
        let channel = image.channels()[index].clone();
        assert_eq!((channel.width, channel.height), (104, 77), "{}", path.display());
        assert_eq!(channel.pixel_type, PixelType::F32, "{}", path.display());
        let pixels = image
            .read_channel(index)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(pixels.data.len(), 104 * 77);
        assert!(pixels.data.iter().all(|v| v.is_finite()), "{}", path.display());
        let (low, high) = pixels.min_max().unwrap();
        ranges.push(format!("{low:.3}..{high:.3}"));
    }
    let event =
        EventImageName::parse(path).map_or("no event number".to_owned(), |n| format!("event {}", n.event));
    println!("{event}: {}", ranges.join("  "));

    let side = image.channel_index("SSC (Imaging)").unwrap();
    let shape = image.channels()[side].pixel_shape();
    let pixels = image.read_channel(side).unwrap();
    let threshold = automatic_threshold(&[background(&pixels).unwrap()]).unwrap();
    let region = Region::find(&pixels, threshold);
    let measures = region.measure(&pixels, shape);
    println!(
        "  threshold {threshold:.4}, pixel shape {shape:.2}, size {}, eccentricity {:.2}",
        region.size(),
        measures.eccentricity
    );
}

#[test]
fn private_cell_images_read_as_a8_images() {
    let Some(target) = std::env::var_os("FLOWGO_IMAGE_SAMPLE").map(PathBuf::from) else {
        return;
    };
    let mut files = if target.is_dir() {
        std::fs::read_dir(&target)
            .unwrap()
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|p| is_tiff(p))
            .collect()
    } else {
        vec![target.clone()]
    };
    files.sort();
    assert!(!files.is_empty(), "no TIFF files in {}", target.display());
    for file in &files {
        check(file);
    }
    println!("{} cell image files read", files.len());
}
