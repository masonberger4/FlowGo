//! Text as outlines of the embedded font.

use tiny_skia::{Path, PathBuilder};
use ttf_parser::{Face, OutlineBuilder};

static FONT: &[u8] = include_bytes!("../assets/LiberationSans-Regular.ttf");

/// The embedded font, read once per drawing.
pub(crate) struct Font {
    face: Face<'static>,
    units: f32,
}

struct Outline {
    path: PathBuilder,
    /// Where the glyph starts, and the size of one font unit.
    left: f32,
    scale: f32,
}

impl Outline {
    fn x(&self, x: f32) -> f32 {
        self.left + x * self.scale
    }
    fn y(&self, y: f32) -> f32 {
        -y * self.scale
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.x(x), self.y(y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.x(x), self.y(y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.path.quad_to(self.x(x1), self.y(y1), self.x(x), self.y(y));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.path.cubic_to(
            self.x(x1),
            self.y(y1),
            self.x(x2),
            self.y(y2),
            self.x(x),
            self.y(y),
        );
    }
    fn close(&mut self) {
        self.path.close();
    }
}

impl Font {
    /// Reads the embedded font. `None` only if the file in the crate is
    /// damaged, in which case pages are drawn without text.
    pub(crate) fn embedded() -> Option<Font> {
        let face = Face::parse(FONT, 0).ok()?;
        let units = f32::from(face.units_per_em());
        (units > 0.0).then_some(Font { face, units })
    }

    fn advance(&self, character: char) -> f32 {
        // A character the font lacks is drawn as its "missing" box.
        let glyph = self.face.glyph_index(character).unwrap_or_default();
        f32::from(self.face.glyph_hor_advance(glyph).unwrap_or(0))
    }

    /// The width of one line of text at `size`.
    pub(crate) fn width(&self, text: &str, size: f32) -> f32 {
        text.chars().map(|c| self.advance(c)).sum::<f32>() * size / self.units
    }

    /// How far the tallest letters rise above the baseline at `size`.
    pub(crate) fn ascent(&self, size: f32) -> f32 {
        f32::from(self.face.capital_height().unwrap_or(self.face.ascender())) * size / self.units
    }

    /// The outline of one line of text at `size`, starting at the origin
    /// with the baseline along the x axis. `None` for text with no ink.
    pub(crate) fn outline(&self, text: &str, size: f32) -> Option<Path> {
        let scale = size / self.units;
        let mut outline = Outline {
            path: PathBuilder::new(),
            left: 0.0,
            scale,
        };
        for character in text.chars().filter(|c| !c.is_control()) {
            let glyph = self.face.glyph_index(character).unwrap_or_default();
            let _ = self.face.outline_glyph(glyph, &mut outline);
            outline.left += self.advance(character) * scale;
        }
        outline.path.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_font_reads_and_measures() {
        let font = Font::embedded().unwrap();
        let narrow = font.width("il", 10.0);
        let wide = font.width("MW", 10.0);
        assert!(narrow > 0.0 && wide > narrow * 2.0);
        assert!(font.outline("Count 10K", 8.0).is_some());
        assert!(font.outline("   ", 8.0).is_none());
        let ascent = font.ascent(10.0);
        assert!(ascent > 5.0 && ascent < 10.0);
    }
}
