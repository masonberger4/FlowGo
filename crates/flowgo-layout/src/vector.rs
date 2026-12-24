//! Draws a scene to an SVG or a PDF file.
//!
//! Lines, areas and text are written as shapes, so they stay sharp at any
//! size and can be edited in a drawing program. Text is written as the
//! outlines of the embedded font, which makes the page look the same
//! everywhere without the font installed. The cells of a density plot are
//! one small image per plot, a pixel per bin, drawn without smoothing:
//! a plot of 256 by 256 bins is 65,536 cells, too many to write as shapes.
//!
//! A PDF can hold many pages. [`PdfWriter`] writes each page to the file as
//! it is given, so a batch of pages takes the memory of one.

use std::fmt::Write as _;
use std::io::Write;

use tiny_skia::{Path, PathSegment};

use crate::render::{Painter, RenderError, density_image, draw_plot, draw_text};
use crate::scene::{LayerScene, PlotScene, Scene, SceneItem};
use crate::text::Font;

/// The longest side of a page in a vector file, in points: 200 inches,
/// the most a PDF page can be.
pub const MAX_POINTS: f64 = 14_400.0;

/// A number for a file, with at most three decimals and no trailing zeros.
fn num(value: f32) -> String {
    let value = if value.is_finite() { value } else { 0.0 };
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

fn checked_size(scene: &Scene) -> Result<(f32, f32), RenderError> {
    for side in [scene.width, scene.height] {
        if !(side.is_finite() && (1.0..=MAX_POINTS).contains(&side)) {
            return Err(RenderError::Size(format!(
                "The page would be {side:.0} points on a side. A vector file holds pages of 1 to {MAX_POINTS:.0} points."
            )));
        }
    }
    Ok((scene.width as f32, scene.height as f32))
}

fn draw_items<P: Painter>(painter: &mut P, scene: &Scene) {
    for item in &scene.items {
        match item {
            SceneItem::Plot(plot) => draw_plot(painter, plot),
            SceneItem::Text(text) => draw_text(painter, text),
        }
    }
}

/// The segments of a path, with quadratic curves made cubic, which both
/// formats draw: (command, points).
fn segments(path: &Path, mut each: impl FnMut(char, &[(f32, f32)])) {
    let mut at = (0.0f32, 0.0f32);
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                at = (p.x, p.y);
                each('M', &[at]);
            }
            PathSegment::LineTo(p) => {
                at = (p.x, p.y);
                each('L', &[at]);
            }
            PathSegment::QuadTo(c, p) => {
                let control = |from: f32, via: f32| from + (via - from) * 2.0 / 3.0;
                let one = (control(at.0, c.x), control(at.1, c.y));
                let two = (control(p.x, c.x), control(p.y, c.y));
                at = (p.x, p.y);
                each('C', &[one, two, at]);
            }
            PathSegment::CubicTo(c1, c2, p) => {
                at = (p.x, p.y);
                each('C', &[(c1.x, c1.y), (c2.x, c2.y), at]);
            }
            PathSegment::Close => each('Z', &[]),
        }
    }
}

fn hex(color: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

fn opacity(alpha: u8) -> String {
    if alpha == 255 {
        String::new()
    } else {
        format!(" fill-opacity=\"{}\"", num(f32::from(alpha) / 255.0))
    }
}

/// Base64, for the density images an SVG carries inside it.
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ABC[(n >> shift & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

struct Svg<'a> {
    out: String,
    font: Option<&'a Font>,
    error: Option<RenderError>,
}

impl Svg<'_> {
    fn path_data(path: &Path) -> String {
        let mut d = String::new();
        segments(path, |command, points| {
            d.push(command);
            for (x, y) in points {
                let _ = write!(d, "{} {} ", num(*x), num(*y));
            }
        });
        d.trim_end().to_owned()
    }
}

impl Painter for Svg<'_> {
    fn font(&self) -> Option<&Font> {
        self.font
    }

    fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: [u8; 3], alpha: u8) {
        if width > 0.0 && height > 0.0 {
            let _ = writeln!(
                self.out,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"{}/>",
                num(x),
                num(y),
                num(width),
                num(height),
                hex(color),
                opacity(alpha)
            );
        }
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: [u8; 3]) {
        let _ = writeln!(
            self.out,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"{}\"/>",
            num(from.0),
            num(from.1),
            num(to.0),
            num(to.1),
            hex(color),
            num(width)
        );
    }

    fn fill(&mut self, path: &Path, color: [u8; 3], alpha: u8) {
        let _ = writeln!(
            self.out,
            "<path d=\"{}\" fill=\"{}\"{}/>",
            Svg::path_data(path),
            hex(color),
            opacity(alpha)
        );
    }

    fn stroke(&mut self, path: &Path, width: f32, color: [u8; 3]) {
        let _ = writeln!(
            self.out,
            "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\"/>",
            Svg::path_data(path),
            hex(color),
            num(width)
        );
    }

    fn density(&mut self, plot: &PlotScene, layer: &LayerScene, bins: usize) {
        let Some(image) = density_image(layer, bins) else {
            return;
        };
        let mut file = Vec::new();
        let encoded = (|| -> Result<(), png::EncodingError> {
            let mut encoder = png::Encoder::new(&mut file, bins as u32, bins as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&image)?;
            writer.finish()
        })();
        if let Err(error) = encoded {
            self.error.get_or_insert(error.into());
            return;
        }
        let _ = writeln!(
            self.out,
            "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" \
             image-rendering=\"pixelated\" style=\"image-rendering:pixelated\" \
             xlink:href=\"data:image/png;base64,{}\"/>",
            num(plot.x as f32),
            num(plot.y as f32),
            num(plot.width as f32),
            num(plot.height as f32),
            base64(&file)
        );
    }
}

/// Draws `scene` to `out` as an SVG file, one point to one SVG unit.
///
/// The page is drawn into memory first and written in one go; a page is a
/// few hundred kilobytes, and a density plot about 100 KB more.
pub fn render_svg<W: Write>(scene: &Scene, mut out: W) -> Result<(), RenderError> {
    let (width, height) = checked_size(scene)?;
    let font = Font::embedded();
    let mut svg = Svg {
        out: String::new(),
        font: font.as_ref(),
        error: None,
    };
    let _ = writeln!(
        svg.out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         version=\"1.1\" width=\"{w}pt\" height=\"{h}pt\" viewBox=\"0 0 {w} {h}\">\n\
         <rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>",
        w = num(width),
        h = num(height)
    );
    draw_items(&mut svg, scene);
    if let Some(error) = svg.error {
        return Err(error);
    }
    svg.out.push_str("</svg>\n");
    out.write_all(svg.out.as_bytes())?;
    Ok(())
}

/// A page's drawing commands as PDF operators, with what they use.
struct PdfPage<'a> {
    ops: String,
    font: Option<&'a Font>,
    /// The fill opacities used, each an ExtGState named /A<alpha>.
    alphas: Vec<u8>,
    /// The density images, each an XObject named /I<index>:
    /// (width in pixels, RGB bytes).
    images: Vec<(usize, Vec<u8>)>,
}

impl PdfPage<'_> {
    fn color(&mut self, color: [u8; 3], operator: &str) {
        let part = |v: u8| num(f32::from(v) / 255.0);
        let _ = writeln!(
            self.ops,
            "{} {} {} {operator}",
            part(color[0]),
            part(color[1]),
            part(color[2])
        );
    }

    fn alpha(&mut self, alpha: u8) {
        if alpha != 255 {
            if !self.alphas.contains(&alpha) {
                self.alphas.push(alpha);
            }
            let _ = writeln!(self.ops, "/A{alpha} gs");
        }
    }

    fn path(&mut self, path: &Path) {
        segments(path, |command, points| {
            for (x, y) in points {
                let _ = write!(self.ops, "{} {} ", num(*x), num(*y));
            }
            let operator = match command {
                'M' => "m",
                'L' => "l",
                'C' => "c",
                _ => "h",
            };
            let _ = writeln!(self.ops, "{operator}");
        });
    }
}

impl Painter for PdfPage<'_> {
    fn font(&self) -> Option<&Font> {
        self.font
    }

    fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: [u8; 3], alpha: u8) {
        if width > 0.0 && height > 0.0 {
            self.ops.push_str("q\n");
            self.alpha(alpha);
            self.color(color, "rg");
            let _ = writeln!(
                self.ops,
                "{} {} {} {} re f Q",
                num(x),
                num(y),
                num(width),
                num(height)
            );
        }
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: [u8; 3]) {
        self.ops.push_str("q\n");
        self.color(color, "RG");
        let _ = writeln!(
            self.ops,
            "{} w 0 J {} {} m {} {} l S Q",
            num(width),
            num(from.0),
            num(from.1),
            num(to.0),
            num(to.1)
        );
    }

    fn fill(&mut self, path: &Path, color: [u8; 3], alpha: u8) {
        self.ops.push_str("q\n");
        self.alpha(alpha);
        self.color(color, "rg");
        self.path(path);
        self.ops.push_str("f Q\n");
    }

    fn stroke(&mut self, path: &Path, width: f32, color: [u8; 3]) {
        self.ops.push_str("q\n");
        self.color(color, "RG");
        let _ = writeln!(self.ops, "{} w 1 j", num(width));
        self.path(path);
        self.ops.push_str("S Q\n");
    }

    fn density(&mut self, plot: &PlotScene, layer: &LayerScene, bins: usize) {
        let Some(image) = density_image(layer, bins) else {
            return;
        };
        let index = self.images.len();
        self.images.push((bins, image));
        // The page's y axis runs down, so the image is turned back up.
        let _ = writeln!(
            self.ops,
            "q {} 0 0 {} {} {} cm /I{index} Do Q",
            num(plot.width as f32),
            num(-plot.height as f32),
            num(plot.x as f32),
            num((plot.y + plot.height) as f32)
        );
    }
}

/// Counts the bytes written, for the PDF's table of where each object is.
struct Counted<W> {
    out: W,
    at: u64,
}

impl<W: Write> Counted<W> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), RenderError> {
        self.out.write_all(bytes)?;
        self.at += bytes.len() as u64;
        Ok(())
    }
}

fn deflate(bytes: &[u8]) -> Result<Vec<u8>, RenderError> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

/// Writes a PDF file a page at a time.
///
/// Objects 1 and 2 are the catalog and the page tree, written last, when
/// every page is known.
pub struct PdfWriter<W: Write> {
    file: Counted<W>,
    /// Where each object starts, by its number less one.
    offsets: Vec<u64>,
    pages: Vec<usize>,
    font: Option<Font>,
}

impl<W: Write> PdfWriter<W> {
    /// Starts a PDF file in `out`.
    pub fn new(out: W) -> Result<PdfWriter<W>, RenderError> {
        let mut file = Counted { out, at: 0 };
        file.put(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")?;
        Ok(PdfWriter {
            file,
            offsets: vec![0, 0],
            pages: Vec::new(),
            font: Font::embedded(),
        })
    }

    /// The pages written so far.
    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    fn object(&mut self, number: usize, dictionary: &str, stream: Option<&[u8]>) -> Result<(), RenderError> {
        self.offsets[number - 1] = self.file.at;
        self.file
            .put(format!("{number} 0 obj\n{dictionary}").as_bytes())?;
        if let Some(stream) = stream {
            self.file.put(b"\nstream\n")?;
            self.file.put(stream)?;
            self.file.put(b"\nendstream")?;
        }
        self.file.put(b"\nendobj\n")
    }

    fn reserve(&mut self) -> usize {
        self.offsets.push(0);
        self.offsets.len()
    }

    /// Draws `scene` as the next page, the size of the scene in points.
    pub fn page(&mut self, scene: &Scene) -> Result<(), RenderError> {
        let (width, height) = checked_size(scene)?;
        let mut page = PdfPage {
            ops: String::new(),
            font: self.font.as_ref(),
            alphas: Vec::new(),
            images: Vec::new(),
        };
        // Points from the top left, as the scene has them.
        let _ = writeln!(page.ops, "1 0 0 -1 0 {} cm", num(height));
        page.rect(0.0, 0.0, width, height, [255, 255, 255], 255);
        draw_items(&mut page, scene);
        let PdfPage {
            ops, alphas, images, ..
        } = page;

        let mut resources = String::from("<< ");
        if !alphas.is_empty() {
            resources.push_str("/ExtGState << ");
            for alpha in &alphas {
                let _ = write!(
                    resources,
                    "/A{alpha} << /ca {} >> ",
                    num(f32::from(*alpha) / 255.0)
                );
            }
            resources.push_str(">> ");
        }
        let mut image_numbers = Vec::new();
        for (side, pixels) in &images {
            let number = self.reserve();
            let data = deflate(pixels)?;
            self.object(
                number,
                &format!(
                    "<< /Type /XObject /Subtype /Image /Width {side} /Height {side} /ColorSpace /DeviceRGB \
                     /BitsPerComponent 8 /Interpolate false /Filter /FlateDecode /Length {} >>",
                    data.len()
                ),
                Some(&data),
            )?;
            image_numbers.push(number);
        }
        if !image_numbers.is_empty() {
            resources.push_str("/XObject << ");
            for (index, number) in image_numbers.iter().enumerate() {
                let _ = write!(resources, "/I{index} {number} 0 R ");
            }
            resources.push_str(">> ");
        }
        resources.push_str(">>");

        let content = self.reserve();
        let data = deflate(ops.as_bytes())?;
        self.object(
            content,
            &format!("<< /Filter /FlateDecode /Length {} >>", data.len()),
            Some(&data),
        )?;
        let number = self.reserve();
        self.object(
            number,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources {resources} /Contents {content} 0 R >>",
                num(width),
                num(height)
            ),
            None,
        )?;
        self.pages.push(number);
        Ok(())
    }

    /// Writes the page tree, the catalog and the table of objects, and
    /// gives back the output. A PDF needs at least one page.
    pub fn finish(mut self) -> Result<W, RenderError> {
        if self.pages.is_empty() {
            return Err(RenderError::Size("A PDF needs at least one page.".to_owned()));
        }
        let kids: Vec<String> = self.pages.iter().map(|n| format!("{n} 0 R")).collect();
        let tree = format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            self.pages.len()
        );
        self.object(2, &tree, None)?;
        self.object(1, "<< /Type /Catalog /Pages 2 0 R >>", None)?;
        let table = self.file.at;
        let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", self.offsets.len() + 1);
        for offset in &self.offsets {
            let _ = writeln!(xref, "{offset:010} 00000 n ");
        }
        let _ = write!(
            xref,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
            self.offsets.len() + 1
        );
        self.file.put(xref.as_bytes())?;
        self.file.out.flush()?;
        Ok(self.file.out)
    }
}

/// Draws `scene` to `out` as a PDF file of one page.
pub fn render_pdf<W: Write>(scene: &Scene, out: W) -> Result<(), RenderError> {
    let mut writer = PdfWriter::new(out)?;
    writer.page(scene)?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_base64_are_written_plainly() {
        assert_eq!(num(1.0), "1");
        assert_eq!(num(-0.0001), "0");
        assert_eq!(num(2.5), "2.5");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }
}
