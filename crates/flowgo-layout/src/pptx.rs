//! Layout pages as a PowerPoint deck.
//!
//! Each page is drawn to a PNG, exactly as [`render_png`] draws it, and
//! placed on a slide of its own. The deck is an Office Open XML package
//! (ECMA-376), the `.pptx` format of PowerPoint 2007 and later: a ZIP file
//! of XML parts.
//!
//! # Memory
//!
//! A picture goes straight from the renderer into the file, one band of
//! pixels at a time, so a deck of a thousand slides takes the memory of one
//! band and a few bytes per slide. The ZIP entries are stored, not
//! compressed (PNG is compressed already), and each entry's checksum and
//! size are written back into its header once its picture is complete,
//! which is why the output must be seekable.

use std::fmt::Write as _;
use std::io::{self, Seek, SeekFrom, Write};

use crate::render::{Options, RenderError, Rendered, render_png};
use crate::scene::Scene;

/// English Metric Units in a point: PowerPoint measures in EMU.
const EMU_PER_POINT: f64 = 12_700.0;
/// The smallest side of a slide PowerPoint accepts: 1 inch.
const MIN_SLIDE: i64 = 914_400;
/// The largest side of a slide PowerPoint accepts: 56 inches.
const MAX_SLIDE: i64 = 51_206_400;
/// The most slides a deck holds. A ZIP without ZIP64 holds 65,535 entries,
/// and each slide takes three.
pub const MAX_SLIDES: usize = 20_000;

/// What can go wrong while writing a deck.
#[derive(Debug)]
pub enum PptxError {
    /// A page could not be drawn.
    Render(RenderError),
    /// The file could not be written.
    Io(io::Error),
    /// The deck would be larger than the format without ZIP64 allows (4 GB),
    /// or would have more than [`MAX_SLIDES`] slides.
    TooLarge(String),
}

impl std::fmt::Display for PptxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PptxError::Render(error) => error.fmt(f),
            PptxError::Io(error) => write!(f, "The deck could not be written: {error}"),
            PptxError::TooLarge(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for PptxError {}

impl From<io::Error> for PptxError {
    fn from(error: io::Error) -> PptxError {
        PptxError::Io(error)
    }
}

impl From<RenderError> for PptxError {
    fn from(error: RenderError) -> PptxError {
        match error {
            RenderError::Io(error) => PptxError::Io(error),
            other => PptxError::Render(other),
        }
    }
}

/// A slide's size in EMU, from a page's in points, kept inside what
/// PowerPoint accepts.
fn slide_side(points: f64) -> i64 {
    let emu = (points * EMU_PER_POINT).round();
    if emu.is_finite() {
        (emu as i64).clamp(MIN_SLIDE, MAX_SLIDE)
    } else {
        MIN_SLIDE
    }
}

/// Escapes text for an XML attribute.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML 1.0 has no place for most control characters.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// One entry of the ZIP's central directory.
struct Entry {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
}

/// A writer that counts what passes through it and keeps its CRC-32.
struct Counting<'a, W: Write> {
    out: &'a mut W,
    crc: crc32fast::Hasher,
    size: u64,
}

impl<W: Write> Write for Counting<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.out.write(buf)?;
        self.crc.update(&buf[..n]);
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// A ZIP file of stored entries, written front to back.
struct Zip<W: Write + Seek> {
    out: W,
    entries: Vec<Entry>,
    at: u64,
}

/// 1 January 1980, the earliest date a ZIP header holds. Every entry gets
/// it, so the same pages always make the same file.
const DOS_DATE: u16 = (1 << 5) | 1;

fn too_large() -> PptxError {
    PptxError::TooLarge(
        "The deck would be larger than 4 GB. Export fewer slides or fewer dots per inch.".to_owned(),
    )
}

impl<W: Write + Seek> Zip<W> {
    fn new(mut out: W) -> Result<Zip<W>, PptxError> {
        let at = out.stream_position()?;
        Ok(Zip {
            out,
            entries: Vec::new(),
            at,
        })
    }

    fn offset(&self) -> Result<u32, PptxError> {
        u32::try_from(self.at).map_err(|_| too_large())
    }

    /// Writes an entry whose bytes `body` writes, then puts its checksum and
    /// size into its header.
    fn entry<T>(
        &mut self,
        name: &str,
        body: impl FnOnce(&mut Counting<'_, W>) -> Result<T, PptxError>,
    ) -> Result<T, PptxError> {
        let offset = self.offset()?;
        let mut header = Vec::with_capacity(30 + name.len());
        header.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        header.extend_from_slice(&20u16.to_le_bytes()); // version needed
        header.extend_from_slice(&0u16.to_le_bytes()); // flags
        header.extend_from_slice(&0u16.to_le_bytes()); // stored
        header.extend_from_slice(&0u16.to_le_bytes()); // time
        header.extend_from_slice(&DOS_DATE.to_le_bytes());
        header.extend_from_slice(&[0; 12]); // checksum and sizes, filled in below
        header.extend_from_slice(&(name.len() as u16).to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes()); // extra
        header.extend_from_slice(name.as_bytes());
        self.out.write_all(&header)?;
        let mut counting = Counting {
            out: &mut self.out,
            crc: crc32fast::Hasher::new(),
            size: 0,
        };
        let result = body(&mut counting)?;
        let (crc, size) = (counting.crc.finalize(), counting.size);
        let size32 = u32::try_from(size).map_err(|_| too_large())?;
        self.at += header.len() as u64 + size;
        self.offset()?;
        self.out.seek(SeekFrom::Start(u64::from(offset) + 14))?;
        let mut sums = [0u8; 12];
        sums[..4].copy_from_slice(&crc.to_le_bytes());
        sums[4..8].copy_from_slice(&size32.to_le_bytes());
        sums[8..].copy_from_slice(&size32.to_le_bytes());
        self.out.write_all(&sums)?;
        self.out.seek(SeekFrom::Start(self.at))?;
        self.entries.push(Entry {
            name: name.to_owned(),
            crc,
            size: size32,
            offset,
        });
        Ok(result)
    }

    fn text(&mut self, name: &str, text: &str) -> Result<(), PptxError> {
        self.entry(name, |out| Ok(out.write_all(text.as_bytes())?))
    }

    /// Writes the central directory and gives back the output.
    fn finish(mut self) -> Result<W, PptxError> {
        let start = self.offset()?;
        let mut directory = Vec::new();
        for entry in &self.entries {
            directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            directory.extend_from_slice(&20u16.to_le_bytes()); // made by
            directory.extend_from_slice(&20u16.to_le_bytes()); // needed
            directory.extend_from_slice(&0u16.to_le_bytes()); // flags
            directory.extend_from_slice(&0u16.to_le_bytes()); // stored
            directory.extend_from_slice(&0u16.to_le_bytes()); // time
            directory.extend_from_slice(&DOS_DATE.to_le_bytes());
            directory.extend_from_slice(&entry.crc.to_le_bytes());
            directory.extend_from_slice(&entry.size.to_le_bytes());
            directory.extend_from_slice(&entry.size.to_le_bytes());
            directory.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&[0; 12]); // extra, comment, disk, attributes
            directory.extend_from_slice(&entry.offset.to_le_bytes());
            directory.extend_from_slice(entry.name.as_bytes());
        }
        let size = u32::try_from(directory.len()).map_err(|_| too_large())?;
        if u64::from(start) + u64::from(size) > u64::from(u32::MAX) {
            return Err(too_large());
        }
        let count = u16::try_from(self.entries.len())
            .map_err(|_| PptxError::TooLarge("The deck has too many slides for one file.".to_owned()))?;
        directory.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        directory.extend_from_slice(&[0; 4]); // disks
        directory.extend_from_slice(&count.to_le_bytes());
        directory.extend_from_slice(&count.to_le_bytes());
        directory.extend_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&start.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes()); // comment
        self.out.write_all(&directory)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

/// What a slide's picture was drawn at.
#[derive(Debug, Clone, Copy)]
pub struct Slide {
    /// The picture as the renderer drew it.
    pub rendered: Rendered,
    /// The size of the picture's PNG, in bytes.
    pub bytes: u64,
}

/// A PowerPoint deck being written, a slide per page.
///
/// Make it with [`Deck::new`], add pages with [`Deck::add`], and end it
/// with [`Deck::finish`]; a deck that is not finished is not a valid file.
pub struct Deck<W: Write + Seek> {
    zip: Zip<W>,
    width: i64,
    height: i64,
    slides: usize,
}

impl<W: Write + Seek> Deck<W> {
    /// Starts a deck whose slides are `width` by `height` points, the size
    /// of a layout's page. A side under 1 inch or over 56 inches is held to
    /// those limits, which are PowerPoint's.
    pub fn new(out: W, width: f64, height: f64) -> Result<Deck<W>, PptxError> {
        Ok(Deck {
            zip: Zip::new(out)?,
            width: slide_side(width),
            height: slide_side(height),
            slides: 0,
        })
    }

    /// The number of slides so far.
    pub fn slides(&self) -> usize {
        self.slides
    }

    /// Draws a page onto a new slide. `name` is the picture's description,
    /// which PowerPoint shows as its alternative text.
    ///
    /// The picture is as large as the page when the slide holds it, and is
    /// made smaller to fit when it does not. It sits at the top of the
    /// slide, centred across it.
    pub fn add(&mut self, scene: &Scene, options: Options, name: &str) -> Result<Slide, PptxError> {
        if self.slides >= MAX_SLIDES {
            return Err(PptxError::TooLarge(format!(
                "A deck holds at most {MAX_SLIDES} slides."
            )));
        }
        let number = self.slides + 1;
        let (rendered, bytes) = self.zip.entry(&format!("ppt/media/image{number}.png"), |out| {
            let rendered = render_png(scene, options, &mut *out)?;
            Ok((rendered, out.size))
        })?;

        let (page_width, page_height) = (scene.width * EMU_PER_POINT, scene.height * EMU_PER_POINT);
        let fit = (self.width as f64 / page_width)
            .min(self.height as f64 / page_height)
            .min(1.0);
        let fit = if fit.is_finite() && fit > 0.0 { fit } else { 1.0 };
        let cx = ((page_width * fit).round() as i64).max(1);
        let cy = ((page_height * fit).round() as i64).max(1);
        let x = ((self.width - cx) / 2).max(0);

        let mut slide = String::with_capacity(1500);
        slide.push_str(XML);
        slide.push_str(r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree>"#);
        slide.push_str(GROUP);
        let _ = write!(
            slide,
            r#"<p:pic><p:nvPicPr><p:cNvPr id="2" name="Layout {number}" descr="{name}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{x}" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
            name = escape(name),
        );
        slide.push_str(r#"</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#);
        self.zip.text(&format!("ppt/slides/slide{number}.xml"), &slide)?;
        self.zip.text(
            &format!("ppt/slides/_rels/slide{number}.xml.rels"),
            &format!(
                r#"{XML}<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{OFFICE}/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="{OFFICE}/image" Target="../media/image{number}.png"/></Relationships>"#
            ),
        )?;
        self.slides = number;
        Ok(Slide { rendered, bytes })
    }

    /// Writes the parts that name every slide and closes the package.
    pub fn finish(mut self) -> Result<W, PptxError> {
        let n = self.slides;
        let mut types = format!(
            r#"{XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/ppt/presProps.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presProps+xml"/><Override PartName="/ppt/viewProps.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.viewProps+xml"/><Override PartName="/ppt/tableStyles.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#
        );
        for number in 1..=n {
            let _ = write!(
                types,
                r#"<Override PartName="/ppt/slides/slide{number}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#
            );
        }
        types.push_str("</Types>");
        self.zip.text("[Content_Types].xml", &types)?;

        self.zip.text(
            "_rels/.rels",
            &format!(
                r#"{XML}<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{OFFICE}/officeDocument" Target="ppt/presentation.xml"/><Relationship Id="rId2" Type="{OFFICE}/extended-properties" Target="docProps/app.xml"/></Relationships>"#
            ),
        )?;
        self.zip.text(
            "docProps/app.xml",
            &format!(
                r#"{XML}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>FlowGo</Application><Slides>{n}</Slides></Properties>"#
            ),
        )?;

        // Slides take relationship ids after the six fixed parts.
        let mut presentation = format!(
            r#"{XML}<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" saveSubsetFonts="1"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>"#
        );
        if n > 0 {
            presentation.push_str("<p:sldIdLst>");
            for number in 1..=n {
                let _ = write!(
                    presentation,
                    r#"<p:sldId id="{}" r:id="rId{}"/>"#,
                    255 + number,
                    5 + number
                );
            }
            presentation.push_str("</p:sldIdLst>");
        }
        let _ = write!(
            presentation,
            r#"<p:sldSz cx="{}" cy="{}"/><p:notesSz cx="6858000" cy="9144000"/><p:defaultTextStyle/></p:presentation>"#,
            self.width, self.height
        );
        self.zip.text("ppt/presentation.xml", &presentation)?;

        let mut rels = format!(
            r#"{XML}<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{OFFICE}/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rId2" Type="{OFFICE}/theme" Target="theme/theme1.xml"/><Relationship Id="rId3" Type="{OFFICE}/presProps" Target="presProps.xml"/><Relationship Id="rId4" Type="{OFFICE}/viewProps" Target="viewProps.xml"/><Relationship Id="rId5" Type="{OFFICE}/tableStyles" Target="tableStyles.xml"/>"#
        );
        for number in 1..=n {
            let _ = write!(
                rels,
                r#"<Relationship Id="rId{}" Type="{OFFICE}/slide" Target="slides/slide{number}.xml"/>"#,
                5 + number
            );
        }
        rels.push_str("</Relationships>");
        self.zip.text("ppt/_rels/presentation.xml.rels", &rels)?;

        self.zip.text(
            "ppt/presProps.xml",
            &format!(r#"{XML}<p:presentationPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#),
        )?;
        self.zip.text(
            "ppt/viewProps.xml",
            &format!(r#"{XML}<p:viewPr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:normalViewPr><p:restoredLeft sz="15620"/><p:restoredTop sz="94660"/></p:normalViewPr><p:gridSpacing cx="76200" cy="76200"/></p:viewPr>"#),
        )?;
        self.zip.text(
            "ppt/tableStyles.xml",
            &format!(r#"{XML}<a:tblStyleLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" def="{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}"/>"#),
        )?;

        let mut master = String::from(XML);
        master.push_str(r#"<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>"#);
        master.push_str(GROUP);
        master.push_str(r#"</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#);
        self.zip.text("ppt/slideMasters/slideMaster1.xml", &master)?;
        self.zip.text(
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            &format!(
                r#"{XML}<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{OFFICE}/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="{OFFICE}/theme" Target="../theme/theme1.xml"/></Relationships>"#
            ),
        )?;

        let mut layout = String::from(XML);
        layout.push_str(r#"<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank" preserve="1"><p:cSld name="Blank"><p:spTree>"#);
        layout.push_str(GROUP);
        layout.push_str(
            r#"</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#,
        );
        self.zip.text("ppt/slideLayouts/slideLayout1.xml", &layout)?;
        self.zip.text(
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            &format!(
                r#"{XML}<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{OFFICE}/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#
            ),
        )?;

        self.zip.text("ppt/theme/theme1.xml", &format!("{XML}{THEME}"))?;
        self.zip.finish()
    }
}

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The properties every shape tree starts with.
const GROUP: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;

/// A plain theme: black on white, Arial, no effects. The format requires a
/// theme with every part present, though the slides use none of it.
const THEME: &str = concat!(
    r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="FlowGo"><a:themeElements>"#,
    r#"<a:clrScheme name="FlowGo">"#,
    r#"<a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>"#,
    r#"<a:dk2><a:srgbClr val="1F2937"/></a:dk2><a:lt2><a:srgbClr val="F3F4F6"/></a:lt2>"#,
    r#"<a:accent1><a:srgbClr val="2563EB"/></a:accent1><a:accent2><a:srgbClr val="DC2626"/></a:accent2>"#,
    r#"<a:accent3><a:srgbClr val="16A34A"/></a:accent3><a:accent4><a:srgbClr val="9333EA"/></a:accent4>"#,
    r#"<a:accent5><a:srgbClr val="EA580C"/></a:accent5><a:accent6><a:srgbClr val="0891B2"/></a:accent6>"#,
    r#"<a:hlink><a:srgbClr val="2563EB"/></a:hlink><a:folHlink><a:srgbClr val="7C3AED"/></a:folHlink>"#,
    r#"</a:clrScheme>"#,
    r#"<a:fontScheme name="FlowGo"><a:majorFont><a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme>"#,
    r#"<a:fmtScheme name="FlowGo"><a:fillStyleLst>"#,
    r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#,
    r#"</a:fillStyleLst><a:lnStyleLst>"#,
    r#"<a:ln w="6350"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="12700"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>"#,
    r#"</a:lnStyleLst><a:effectStyleLst>"#,
    r#"<a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle>"#,
    r#"</a:effectStyleLst><a:bgFillStyleLst>"#,
    r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#,
    r#"</a:bgFillStyleLst></a:fmtScheme>"#,
    r#"</a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"#,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_attribute_text() {
        assert_eq!(
            escape(r#"A<B & "C" 'D'"#),
            "A&lt;B &amp; &quot;C&quot; &apos;D&apos;"
        );
        assert_eq!(escape("a\u{1}b"), "a b");
    }

    #[test]
    fn slide_sides_stay_in_powerpoints_range() {
        assert_eq!(slide_side(72.0), MIN_SLIDE);
        assert_eq!(slide_side(720.0), 9_144_000);
        assert_eq!(slide_side(1e9), MAX_SLIDE);
        assert_eq!(slide_side(f64::NAN), MIN_SLIDE);
    }
}
