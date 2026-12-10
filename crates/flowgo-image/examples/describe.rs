//! Prints a short summary of cell image files: the event the name gives, and
//! each channel's name, size and range of values.
//!
//! ```text
//! cargo run -p flowgo-image --example describe -- Sample_001_00002934.tiff
//! ```

use std::process::ExitCode;

use flowgo_image::{EventImage, EventImageName, ImageError};

fn describe(path: &str) -> Result<(), ImageError> {
    let mut image = EventImage::open(path)?;
    match EventImageName::parse(path) {
        Some(name) => println!("{path}: event {} of {}", name.event, name.sample),
        None => println!("{path}: no event number in the name"),
    }
    for index in 0..image.channels().len() {
        let pixels = image.read_channel(index)?;
        let Some(channel) = image.channels().get(index) else {
            continue;
        };
        let range = match pixels.min_max() {
            Some((low, high)) => format!("{low:.4} to {high:.4}"),
            None => "no finite values".to_owned(),
        };
        println!(
            "  {:<28} {} by {} {:?}, {range}",
            channel.name.as_deref().unwrap_or("(no name)"),
            channel.width,
            channel.height,
            channel.pixel_type
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: describe <cell image .tiff>...");
        return ExitCode::FAILURE;
    }
    let mut code = ExitCode::SUCCESS;
    for path in &paths {
        if let Err(error) = describe(path) {
            eprintln!("{path}: {error}");
            code = ExitCode::FAILURE;
        }
    }
    code
}
