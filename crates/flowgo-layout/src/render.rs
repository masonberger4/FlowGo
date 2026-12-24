//! Draws a scene to a PNG file, in a fixed amount of memory.
//!
//! The page is drawn in horizontal bands from the top down. A band is a
//! strip of pixels of at most [`Options::band_bytes`]; every item that
//! touches the band is drawn into it, the band's rows go to the PNG encoder,
//! and the same strip is used again for the next band. Every processor, up
//! to eight, draws bands of its own. The memory a drawing takes is a few
//! bands and the scene, whatever the resolution.

use std::io::Write;

use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

use crate::model::{TEXT_ASCENT, TEXT_BORDER, TEXT_BOX_PADDING, TEXT_LINE_HEIGHT, YMode};
use crate::scene::{
    AxisScene, Body, LabelScene, LayerScene, OutlineScene, PlotScene, Scene, SceneItem, Shape, ShapeScene,
    ShareScene, TextScene,
};
use crate::text::Font;

/// The longest side of an image, in pixels.
pub const MAX_PIXELS: u32 = 30_000;

/// How the page is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// Dots per inch. 72 draws one pixel per point.
    pub dpi: f64,
    /// The most memory one band of pixels may take, in bytes.
    pub band_bytes: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            dpi: 300.0,
            band_bytes: 8 << 20,
        }
    }
}

/// Why a page could not be drawn.
#[derive(Debug)]
pub enum RenderError {
    /// The image would be larger than [`MAX_PIXELS`] on a side, or has no
    /// size.
    Size(String),
    /// The file could not be written.
    Io(std::io::Error),
    /// The PNG or JPEG encoder failed.
    Encode(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::Size(why) | RenderError::Encode(why) => f.write_str(why),
            RenderError::Io(error) => write!(f, "The image could not be written: {error}"),
        }
    }
}

impl std::error::Error for RenderError {}

impl From<std::io::Error> for RenderError {
    fn from(error: std::io::Error) -> RenderError {
        RenderError::Io(error)
    }
}

impl From<png::EncodingError> for RenderError {
    fn from(error: png::EncodingError) -> RenderError {
        match error {
            png::EncodingError::IoError(error) => RenderError::Io(error),
            other => RenderError::Encode(format!("The image could not be encoded: {other}")),
        }
    }
}

/// What was drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rendered {
    /// The image's width in pixels.
    pub width: u32,
    /// The image's height in pixels.
    pub height: u32,
    /// The bands the page was drawn in.
    pub bands: u32,
    /// The memory of one band of pixels, in bytes.
    pub band_bytes: usize,
}

/// Rows drawn above and below each band and thrown away. Shapes cut by the
/// edge of the strip are smoothed a little differently there, and the spare
/// rows keep that out of the image, so bands leave no seams.
const SPARE_ROWS: u32 = 4;
/// The most threads that draw bands at once.
const MAX_THREADS: u32 = 8;

const BLACK: [u8; 3] = [0, 0, 0];
const GREY: [u8; 3] = [110, 110, 110];
const TICK_TEXT: f32 = 7.0;
const TITLE_TEXT: f32 = 8.0;
const LEGEND_ROW: f32 = 11.0;
/// The height of a line of a gate's label.
const LABEL_ROW: f32 = 8.5;

fn paint(color: [u8; 3], alpha: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], alpha);
    paint.anti_alias = true;
    paint
}

/// One band being drawn: the pixels, and the transform from page points to
/// the band's pixels.
struct Band<'a> {
    pixels: &'a mut Pixmap,
    to_pixels: Transform,
    font: Option<&'a Font>,
    /// Pixels per point, and the band's first row of the image.
    scale: f32,
    first_row: f32,
    /// The band's top and bottom edges in points, for skipping items.
    top: f32,
    bottom: f32,
}

/// What the drawing of a page needs from its target: a band of pixels, or
/// a vector file. Every position is in page points, from the top left.
pub(crate) trait Painter {
    /// The font text is drawn with, `None` to draw no text.
    fn font(&self) -> Option<&Font>;
    /// Whether the part of the page from `top` to `bottom` is left out of
    /// this drawing, so that its items can be skipped.
    fn misses(&self, _top: f32, _bottom: f32) -> bool {
        false
    }
    fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: [u8; 3], alpha: u8);
    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: [u8; 3]);
    /// Fills a closed path, with the non-zero winding rule.
    fn fill(&mut self, path: &Path, color: [u8; 3], alpha: u8);
    /// Strokes a path with round joins.
    fn stroke(&mut self, path: &Path, width: f32, color: [u8; 3]);
    /// Draws the cells of a density plot in the plot's box.
    fn density(&mut self, plot: &PlotScene, layer: &LayerScene, bins: usize);
}

impl Painter for Band<'_> {
    fn font(&self) -> Option<&Font> {
        self.font
    }

    fn misses(&self, top: f32, bottom: f32) -> bool {
        bottom < self.top || top > self.bottom
    }

    fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: [u8; 3], alpha: u8) {
        if let Some(rect) = Rect::from_xywh(x, y, width, height) {
            self.pixels
                .fill_rect(rect, &paint(color, alpha), self.to_pixels, None);
        }
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: [u8; 3]) {
        let mut path = PathBuilder::new();
        path.move_to(from.0, from.1);
        path.line_to(to.0, to.1);
        if let Some(path) = path.finish() {
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pixels
                .stroke_path(&path, &paint(color, 255), &stroke, self.to_pixels, None);
        }
    }

    fn fill(&mut self, path: &Path, color: [u8; 3], alpha: u8) {
        self.pixels.fill_path(
            path,
            &paint(color, alpha),
            FillRule::Winding,
            self.to_pixels,
            None,
        );
    }

    fn stroke(&mut self, path: &Path, width: f32, color: [u8; 3]) {
        let stroke = Stroke {
            width,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        self.pixels
            .stroke_path(path, &paint(color, 255), &stroke, self.to_pixels, None);
    }

    fn density(&mut self, plot: &PlotScene, layer: &LayerScene, bins: usize) {
        draw_density(self, plot, layer, bins);
    }
}

/// Draws one line of text. `anchor` is 0 to start at `x`, 0.5 to centre
/// on it and 1 to end at it; `y` is the baseline. `turned` draws the
/// text upwards, for the title of a y axis.
// Every argument is a plain number of one drawing call.
#[allow(clippy::too_many_arguments)]
fn text<P: Painter + ?Sized>(
    painter: &mut P,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    anchor: f32,
    turned: bool,
    color: [u8; 3],
) {
    let Some(font) = painter.font() else { return };
    let Some(path) = font.outline(text, size) else {
        return;
    };
    let shift = -font.width(text, size) * anchor;
    let place = if turned {
        Transform::from_translate(shift, 0.0)
            .post_rotate(-90.0)
            .post_translate(x, y)
    } else {
        Transform::from_translate(x + shift, y)
    };
    if let Some(path) = path.transform(place) {
        painter.fill(&path, color, 255);
    }
}

/// Text cut short with "..." so that it fits in `room`.
fn fitted<P: Painter + ?Sized>(painter: &P, text: &str, size: f32, room: f32) -> String {
    let Some(font) = painter.font() else {
        return text.to_owned();
    };
    if font.width(text, size) <= room {
        return text.to_owned();
    }
    let mut kept: Vec<char> = text.chars().collect();
    while !kept.is_empty() {
        kept.pop();
        let candidate: String = kept.iter().collect::<String>() + "...";
        if font.width(&candidate, size) <= room {
            return candidate;
        }
    }
    String::new()
}

/// Smooths the counts of a histogram a little, as FlowJo's histograms are:
/// each bin becomes a weighted mean of itself and two neighbours each side.
pub fn smoothed(counts: &[u32]) -> Vec<f32> {
    const WEIGHTS: [f32; 5] = [1.0, 4.0, 6.0, 4.0, 1.0];
    (0..counts.len())
        .map(|bin| {
            let (mut sum, mut weight) = (0.0f32, 0.0f32);
            for (offset, w) in WEIGHTS.iter().enumerate() {
                if let Some(count) = (bin + offset).checked_sub(2).and_then(|at| counts.get(at)) {
                    sum += *count as f32 * w;
                    weight += w;
                }
            }
            if weight > 0.0 { sum / weight } else { 0.0 }
        })
        .collect()
}

/// A round number at or above `peak` for the top of a count axis, and the
/// step between its labels.
pub fn count_axis(peak: f32) -> (f32, f32) {
    let peak = if peak.is_finite() && peak > 0.0 { peak } else { 1.0 };
    let power = 10f32.powf(peak.log10().floor());
    let lead = peak / power;
    let (top, step) = if lead <= 1.0 {
        (1.0, 0.25)
    } else if lead <= 2.0 {
        (2.0, 0.5)
    } else if lead <= 5.0 {
        (5.0, 1.0)
    } else {
        (10.0, 2.5)
    };
    (top * power, step * power)
}

fn count_label(value: f32) -> String {
    if value >= 1_000_000.0 {
        format!("{}M", trimmed(value / 1_000_000.0))
    } else if value >= 10_000.0 {
        format!("{}K", trimmed(value / 1000.0))
    } else {
        trimmed(value)
    }
}

fn trimmed(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// A colour for a density from 0 to 1: blue through green and yellow to red.
fn heat(level: f32) -> [u8; 3] {
    const STOPS: [[f32; 3]; 5] = [
        [40.0, 60.0, 200.0],
        [30.0, 190.0, 220.0],
        [60.0, 200.0, 80.0],
        [245.0, 220.0, 50.0],
        [225.0, 45.0, 40.0],
    ];
    let place = level.clamp(0.0, 1.0) * (STOPS.len() - 1) as f32;
    let low = (place.floor() as usize).min(STOPS.len() - 2);
    let share = place - low as f32;
    let mut color = [0u8; 3];
    for (channel, out) in color.iter_mut().enumerate() {
        *out = (STOPS[low][channel] + (STOPS[low + 1][channel] - STOPS[low][channel]) * share).round() as u8;
    }
    color
}

/// The cells of a density plot as an image of `bins` by `bins` RGB pixels,
/// the top row first, white where a cell is empty. `None` when the layer has
/// no events or its counts are not `bins` squared.
pub(crate) fn density_image(layer: &LayerScene, bins: usize) -> Option<Vec<u8>> {
    if bins == 0 || layer.counts.len() != bins * bins {
        return None;
    }
    let peak = layer.counts.iter().copied().max().unwrap_or(0);
    if peak == 0 {
        return None;
    }
    let scale = (peak as f32 + 1.0).ln();
    let mut image = Vec::with_capacity(bins * bins * 3);
    for row in (0..bins).rev() {
        for &count in &layer.counts[row * bins..(row + 1) * bins] {
            let color = if count == 0 {
                [255, 255, 255]
            } else {
                heat((count as f32 + 1.0).ln() / scale)
            };
            image.extend_from_slice(&color);
        }
    }
    Some(image)
}

fn legend_height(plot: &PlotScene) -> f32 {
    if plot.legend {
        6.0 + LEGEND_ROW * plot.layers().len() as f32
    } else {
        0.0
    }
}

/// How far a plot's ticks, titles and legend reach below its box, in points.
pub fn below_box(plot: &PlotScene) -> f64 {
    f64::from(30.0 + legend_height(plot))
}

fn draw_histograms<P: Painter + ?Sized>(
    band: &mut P,
    plot: &PlotScene,
    layers: &[LayerScene],
    mode: YMode,
) -> AxisScene {
    let (x, y, width, height) = (
        plot.x as f32,
        plot.y as f32,
        plot.width as f32,
        plot.height as f32,
    );
    let curves: Vec<Vec<f32>> = layers.iter().map(|layer| smoothed(&layer.counts)).collect();
    let peaks: Vec<f32> = curves
        .iter()
        .map(|curve| curve.iter().copied().fold(0.0, f32::max))
        .collect();
    let (top, step) = match mode {
        YMode::Count => count_axis(peaks.iter().copied().fold(0.0, f32::max)),
        YMode::Modal => (100.0, 20.0),
    };
    for ((layer, curve), peak) in layers.iter().zip(&curves).zip(&peaks) {
        if curve.is_empty() || *peak <= 0.0 {
            continue;
        }
        // The top of the tallest curve stays a little under the box's edge.
        let full = match mode {
            YMode::Count => top,
            YMode::Modal => *peak / 0.97,
        };
        let bins = curve.len() as f32;
        let point = |bin: usize, value: f32| {
            (
                x + (bin as f32 + 0.5) / bins * width,
                y + height - (value / full).clamp(0.0, 1.0) * height,
            )
        };
        let mut line = PathBuilder::new();
        let mut area = PathBuilder::new();
        area.move_to(x, y + height);
        area.line_to(x, point(0, curve[0]).1);
        line.move_to(x, point(0, curve[0]).1);
        for (bin, value) in curve.iter().enumerate() {
            let (px, py) = point(bin, *value);
            line.line_to(px, py);
            area.line_to(px, py);
        }
        let last = point(curve.len() - 1, curve[curve.len() - 1]).1;
        line.line_to(x + width, last);
        area.line_to(x + width, last);
        area.line_to(x + width, y + height);
        area.close();
        if let Some(area) = area.finish() {
            band.fill(&area, layer.color, 102);
        }
        if let Some(line) = line.finish() {
            band.stroke(&line, 1.0, layer.color);
        }
    }
    let mut ticks = Vec::new();
    let mut value = 0.0f32;
    while value <= top * 1.0001 {
        ticks.push(crate::scene::TickScene {
            at: f64::from(value / top),
            label: Some(count_label(value)),
        });
        value += step;
    }
    AxisScene {
        title: match mode {
            YMode::Count => "Count".to_owned(),
            YMode::Modal => "Normalized To Mode".to_owned(),
        },
        ticks,
    }
}

fn draw_density(band: &mut Band<'_>, plot: &PlotScene, layer: &LayerScene, bins: usize) {
    if bins == 0 || layer.counts.len() != bins * bins {
        return;
    }
    let peak = layer.counts.iter().copied().max().unwrap_or(0);
    if peak == 0 {
        return;
    }
    let scale = (peak as f32 + 1.0).ln();
    let mut fill = Paint {
        anti_alias: false,
        ..Paint::default()
    };
    // Cells are placed on whole pixels of the page, so that neighbours
    // share an edge exactly: no seams, and the same in every band.
    let (x, width) = (plot.x as f32 * band.scale, plot.width as f32 * band.scale);
    let (bottom, height) = (
        (plot.y + plot.height) as f32 * band.scale,
        plot.height as f32 * band.scale,
    );
    let column_edge = |column: usize| (x + column as f32 / bins as f32 * width).round();
    let row_edge = |row: usize| (bottom - row as f32 / bins as f32 * height).round();
    let (first, last) = (band.first_row, band.first_row + band.pixels.height() as f32);
    for row in 0..bins {
        let (top, base) = (row_edge(row + 1), row_edge(row));
        if base <= first || top >= last || base <= top {
            continue;
        }
        for column in 0..bins {
            let count = layer.counts[row * bins + column];
            let (left, right) = (column_edge(column), column_edge(column + 1));
            if count == 0 || right <= left {
                continue;
            }
            let color = heat((count as f32 + 1.0).ln() / scale);
            fill.set_color_rgba8(color[0], color[1], color[2], 255);
            if let Some(rect) = Rect::from_ltrb(left, top - first, right, base - first) {
                band.pixels.fill_rect(rect, &fill, Transform::identity(), None);
            }
        }
    }
}

/// A line of dashes along `corners`, or a whole line.
fn outline_line<P: Painter + ?Sized>(band: &mut P, corners: &[(f32, f32)], color: [u8; 3], dashed: bool) {
    const DASH: f32 = 4.0;
    const GAP: f32 = 2.5;
    // How far into the pattern the line is, so that it runs on around corners.
    let mut phase = 0.0f32;
    for pair in corners.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        if !dashed {
            band.line(from, to, 1.0, color);
            continue;
        }
        let length = (to.0 - from.0).hypot(to.1 - from.1);
        let at = |along: f32| {
            let part = along / length;
            (from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part)
        };
        let mut start = -phase;
        while start < length {
            let (first, last) = (start.max(0.0), (start + DASH).min(length));
            if last > first {
                band.line(at(first), at(last), 1.0, color);
            }
            start += DASH + GAP;
        }
        phase = (phase + length) % (DASH + GAP);
    }
}

/// The gates over the data: all outlines, then their names and shares, so
/// that no line runs through a number.
fn draw_outlines<P: Painter + ?Sized>(band: &mut P, plot: &PlotScene) {
    let (x, y, width, height) = (
        plot.x as f32,
        plot.y as f32,
        plot.width as f32,
        plot.height as f32,
    );
    let (right, bottom) = (x + width, y + height);
    let placed: Vec<Vec<(f32, f32)>> = plot
        .outlines
        .iter()
        .map(|outline| {
            let mut corners: Vec<(f32, f32)> = outline
                .points
                .iter()
                .filter(|point| point[0].is_finite() && point[1].is_finite())
                .map(|point| {
                    (
                        x + point[0].clamp(0.0, 1.0) as f32 * width,
                        bottom - point[1].clamp(0.0, 1.0) as f32 * height,
                    )
                })
                .collect();
            if let (true, Some(first)) = (outline.closed, corners.first().copied()) {
                corners.push(first);
            }
            corners
        })
        .collect();
    for (outline, corners) in plot.outlines.iter().zip(&placed) {
        outline_line(band, corners, outline.color, outline.dashed);
    }

    let ascent = band.font().map_or(TICK_TEXT * 0.7, |font| font.ascent(TICK_TEXT));
    let mut taken: Vec<[f32; 4]> = Vec::new();
    for (outline, corners) in plot.outlines.iter().zip(&placed) {
        if corners.is_empty() || (outline.label.is_empty() && outline.shares.is_empty()) {
            continue;
        }
        let gate = corners.iter().fold(
            [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY],
            |[l, t, r, b], at| [l.min(at.0), t.min(at.1), r.max(at.0), b.max(at.1)],
        );
        let (rows, place) = place_label(band, outline, gate, [x, y, right, bottom], &taken);
        // Paper behind the letters, thin enough to see the data through.
        let [left, top, end, base] = place;
        band.rect(left, top, end - left, base - top, [255, 255, 255], 190);
        for (row, (words, color)) in rows.iter().enumerate() {
            let line = top + LABEL_ROW * row as f32 + ascent + 0.5;
            text(band, words, left + 1.0, line, TICK_TEXT, 0.0, false, *color);
        }
        taken.push(place);
    }
}

/// The lines of a gate's label, each with its colour, and the rectangle they
/// take as left, top, right and bottom.
///
/// The label stands inside the gate at its upper left where it leaves most of
/// the gate free. A small gate has it outside, above first, so that its
/// events stay in sight. It keeps clear of the labels in `taken`.
fn place_label<P: Painter + ?Sized>(
    band: &P,
    outline: &OutlineScene,
    gate: [f32; 4],
    area: [f32; 4],
    taken: &[[f32; 4]],
) -> (Vec<(String, [u8; 3])>, [f32; 4]) {
    /// The room between an outline or the box and a label.
    const INSET: f32 = 2.0;
    /// The width under which a gate is too narrow for a cut name.
    const NARROW: f32 = 36.0;
    type Rows = Vec<(String, [u8; 3])>;
    let wide = |text: &str| band.font().map_or(0.0, |font| font.width(text, TICK_TEXT));
    let size = |rows: &Rows| {
        let widest = rows.iter().map(|row| wide(&row.0)).fold(0.0, f32::max);
        (widest + 2.0, LABEL_ROW * rows.len() as f32)
    };
    let (gate_width, gate_height) = (gate[2] - gate[0] - 2.0 * INSET, gate[3] - gate[1] - INSET);
    let (area_width, area_height) = (area[2] - area[0] - 2.0 * INSET, area[3] - area[1] - 2.0 * INSET);

    // The name over the shares. Only the name is ever cut.
    let stacked = |room: f32| -> Rows {
        let mut rows = Rows::new();
        if !outline.label.is_empty() {
            rows.push((fitted(band, &outline.label, TICK_TEXT, room - 2.0), outline.color));
        }
        rows.extend(
            outline
                .shares
                .iter()
                .map(|share| (share.text.clone(), share.color)),
        );
        // The shares of many layers would hide the curves they are of: the
        // lowest and the highest stand for them.
        let most = ((area_height / 2.0 / LABEL_ROW) as usize).max(4);
        let by_size = |a: &&ShareScene, b: &&ShareScene| a.percent.total_cmp(&b.percent);
        if rows.len() > most
            && let (Some(low), Some(high)) = (
                outline.shares.iter().min_by(by_size),
                outline.shares.iter().max_by(by_size),
            )
        {
            rows.truncate(usize::from(!outline.label.is_empty()));
            rows.push((
                if low.text == high.text {
                    low.text.clone()
                } else {
                    format!("{} to {}", low.text, high.text)
                },
                BLACK,
            ));
            rows.push((format!("{} layers", outline.shares.len()), BLACK));
        }
        rows
    };
    // One share stands beside the name where there is width for both.
    let short: Rows = match outline.shares.as_slice() {
        [share] if !outline.label.is_empty() => {
            let line = format!("{} {}", outline.label, share.text);
            if wide(&line) + 2.0 <= area_width {
                vec![(line, share.color)]
            } else {
                stacked(area_width)
            }
        }
        _ => stacked(area_width),
    };
    let full = stacked(area_width);
    let cut = stacked(gate_width.min(area_width));

    let mut choices: Vec<(Rows, f32, f32)> = Vec::new();
    let (inside_x, inside_y) = (gate[0] + INSET, gate[1] + INSET);
    // Down from the top of the gate, so that gates which share an edge or a
    // place each keep their label inside. A name is cut to stay inside a
    // gate that is not narrow, such as a quadrant: outside it, the label
    // would stand in the quadrant next to it.
    for (rows, least) in [(&short, 0.0), (&full, 0.0), (&cut, NARROW)] {
        let (width, height) = size(rows);
        if width <= gate_width && gate_width >= least && 2.5 * height <= gate_height {
            let mut down = 0.0;
            while down + height <= gate_height {
                choices.push((rows.clone(), inside_x, inside_y + down));
                down += LABEL_ROW;
            }
        }
    }
    let (short_width, short_height) = size(&short);
    let slid = inside_x.min(area[2] - INSET - short_width).max(area[0] + INSET);
    choices.push((short.clone(), slid, gate[1] - INSET - short_height));
    let (cut_width, cut_height) = size(&cut);
    if cut_width <= gate_width && cut_height <= gate_height {
        choices.push((cut, inside_x, inside_y));
    }
    choices.push((short.clone(), slid, gate[3] + INSET));
    choices.push((short.clone(), gate[2] + INSET, inside_y));
    choices.push((short.clone(), gate[0] - INSET - short_width, inside_y));

    let rectangle = |rows: &Rows, left: f32, top: f32| {
        let (width, height) = size(rows);
        [left, top, left + width, top + height]
    };
    let within = |r: &[f32; 4]| r[0] >= area[0] && r[1] >= area[1] && r[2] <= area[2] && r[3] <= area[3];
    let free = |r: &[f32; 4]| {
        taken
            .iter()
            .all(|t| r[2] <= t[0] || r[0] >= t[2] || r[3] <= t[1] || r[1] >= t[3])
    };
    for (rows, left, top) in &choices {
        let place = rectangle(rows, *left, *top);
        if within(&place) && free(&place) {
            return (rows.clone(), place);
        }
    }
    // Nowhere beside the gate: the first free line down from its top, or
    // over another label when the box is full of them.
    let start = inside_y.min(area[3] - INSET - short_height).max(area[1] + INSET);
    let mut top = start;
    while top + short_height <= area[3] {
        let place = rectangle(&short, slid, top);
        if free(&place) {
            return (short, place);
        }
        top += LABEL_ROW;
    }
    let place = rectangle(&short, slid, start);
    (short, place)
}

fn draw_plot<P: Painter + ?Sized>(band: &mut P, plot: &PlotScene) {
    let (x, y, width, height) = (
        plot.x as f32,
        plot.y as f32,
        plot.width as f32,
        plot.height as f32,
    );
    if band.misses(y - 12.0, y + height + below_box(plot) as f32) {
        return;
    }
    band.rect(x, y, width, height, [255, 255, 255], 255);
    let y_axis = match &plot.body {
        Body::Histograms { layers, mode } => draw_histograms(band, plot, layers, *mode),
        Body::Density { layer, bins, y } => {
            band.density(plot, layer, *bins);
            y.clone()
        }
    };
    if let Some(note) = &plot.note {
        let note = fitted(band, note, TITLE_TEXT, width - 8.0);
        text(
            band,
            &note,
            x + width / 2.0,
            y + height / 2.0,
            TITLE_TEXT,
            0.5,
            false,
            GREY,
        );
    }

    let (right, bottom) = (x + width, y + height);
    draw_outlines(band, plot);

    // The box, over the data so that its edge stays crisp.
    for (from, to) in [
        ((x, y), (right, y)),
        ((right, y), (right, bottom)),
        ((right, bottom), (x, bottom)),
        ((x, bottom), (x, y)),
    ] {
        band.line(from, to, 0.75, BLACK);
    }

    let ascent = band.font().map_or(TICK_TEXT * 0.7, |font| font.ascent(TICK_TEXT));
    for tick in &plot.x_axis.ticks {
        let at = x + tick.at.clamp(0.0, 1.0) as f32 * width;
        let reach = if tick.label.is_some() { 4.0 } else { 2.0 };
        band.line((at, bottom), (at, bottom + reach), 0.5, BLACK);
        if let Some(label) = &tick.label {
            text(
                band,
                label,
                at,
                bottom + 6.0 + ascent,
                TICK_TEXT,
                0.5,
                false,
                BLACK,
            );
        }
    }
    let title = fitted(band, &plot.x_axis.title, TITLE_TEXT, width + 40.0);
    text(
        band,
        &title,
        x + width / 2.0,
        bottom + 25.0,
        TITLE_TEXT,
        0.5,
        false,
        BLACK,
    );

    let mut widest = 0.0f32;
    for tick in &y_axis.ticks {
        let at = bottom - tick.at.clamp(0.0, 1.0) as f32 * height;
        let reach = if tick.label.is_some() { 4.0 } else { 2.0 };
        band.line((x - reach, at), (x, at), 0.5, BLACK);
        if let Some(label) = &tick.label {
            text(
                band,
                label,
                x - 6.0,
                at + ascent / 2.0,
                TICK_TEXT,
                1.0,
                false,
                BLACK,
            );
            widest = widest.max(band.font().map_or(0.0, |font| font.width(label, TICK_TEXT)));
        }
    }
    let title = fitted(band, &y_axis.title, TITLE_TEXT, height + 40.0);
    text(
        band,
        &title,
        x - 10.0 - widest,
        y + height / 2.0,
        TITLE_TEXT,
        0.5,
        true,
        BLACK,
    );

    if plot.legend {
        let mut row = bottom + 30.0 + 6.0;
        for layer in plot.layers() {
            band.rect(x, row, 8.0, 8.0, layer.color, 102);
            for (from, to) in [
                ((x, row), (x + 8.0, row)),
                ((x + 8.0, row), (x + 8.0, row + 8.0)),
                ((x + 8.0, row + 8.0), (x, row + 8.0)),
                ((x, row + 8.0), (x, row)),
            ] {
                band.line(from, to, 0.75, layer.color);
            }
            let count = layer.events.to_string();
            let count_width = band.font().map_or(0.0, |font| font.width(&count, TICK_TEXT));
            let label = fitted(band, &layer.label, TICK_TEXT, width - 12.0 - count_width - 6.0);
            text(band, &label, x + 12.0, row + 7.0, TICK_TEXT, 0.0, false, BLACK);
            text(band, &count, right, row + 7.0, TICK_TEXT, 1.0, false, BLACK);
            row += LEGEND_ROW;
        }
    }
}

/// The width and the height of a text's box as it is drawn, in points:
/// what `width` and `height` say, and never less than the words need at
/// `size`, which is every line at its full length with
/// [`TEXT_BOX_PADDING`] around the lines. FlowJo keeps a text box at least
/// this large too.
pub fn text_box_size(text: &str, size: f64, width: Option<f64>, height: Option<f64>) -> [f64; 2] {
    let longest = match Font::embedded() {
        Some(font) => text
            .lines()
            .map(|line| f64::from(font.width(line, size as f32)))
            .fold(0.0, f64::max),
        None => text.lines().map(|line| line.chars().count()).max().unwrap_or(0) as f64 * size * 0.6,
    };
    let lines = text.lines().count().max(1) as f64;
    let least = [
        longest + 2.0 * TEXT_BOX_PADDING,
        lines * size * TEXT_LINE_HEIGHT + 2.0 * TEXT_BOX_PADDING,
    ];
    [
        width.map_or(least[0], |width| width.max(least[0])),
        height.map_or(least[1], |height| height.max(least[1])),
    ]
}

fn draw_text<P: Painter + ?Sized>(band: &mut P, item: &TextScene) {
    let size = item.size as f32;
    let (x, y) = (item.x as f32, item.y as f32);
    let [width, height] =
        text_box_size(&item.text, item.size, item.width, item.height).map(|side| side as f32);
    let half = TEXT_BORDER as f32 / 2.0;
    if band.misses(y - half, y + height + half) {
        return;
    }
    if let Some(color) = item.border {
        let (right, bottom) = (x + width, y + height);
        // Each side runs half a line's width past the corners, so that
        // the corners are square.
        for (from, to) in [
            ((x - half, y), (right + half, y)),
            ((x - half, bottom), (right + half, bottom)),
            ((x, y - half), (x, bottom + half)),
            ((right, y - half), (right, bottom + half)),
        ] {
            band.line(from, to, TEXT_BORDER as f32, color);
        }
    }
    let padding = TEXT_BOX_PADDING as f32;
    for (index, line) in item.text.lines().enumerate() {
        let baseline = (TEXT_ASCENT as f32 + index as f32 * TEXT_LINE_HEIGHT as f32) * size;
        text(
            band,
            line,
            x + padding,
            y + padding + baseline,
            size,
            0.0,
            false,
            item.color,
        );
    }
}

fn draw_shape<P: Painter + ?Sized>(band: &mut P, item: &ShapeScene) {
    let half = item.line.map_or(0.0, |(_, width)| width / 2.0);
    if band.misses((item.y - half) as f32, (item.y + item.height + half) as f32) {
        return;
    }
    let Some(place) = Rect::from_xywh(
        item.x as f32,
        item.y as f32,
        item.width as f32,
        item.height as f32,
    ) else {
        return;
    };
    let path = match item.shape {
        Shape::Rectangle => Some(PathBuilder::from_rect(place)),
        Shape::Ellipse => PathBuilder::from_oval(place),
    };
    let Some(path) = path else { return };
    if let Some(color) = item.fill {
        band.fill(&path, color, 255);
    }
    if let Some((color, width)) = item.line {
        band.stroke(&path, width as f32, color);
    }
}

fn draw_label<P: Painter + ?Sized>(band: &mut P, item: &LabelScene) {
    let (y, size) = (item.y as f32, item.size as f32);
    if band.misses(y - size * 1.2, y + size * 0.5) {
        return;
    }
    let words = fitted(band, &item.text, size, item.room as f32);
    text(
        band,
        &words,
        item.x as f32,
        y,
        size,
        item.anchor as f32,
        false,
        item.color,
    );
}

pub(crate) fn draw_item<P: Painter + ?Sized>(band: &mut P, item: &SceneItem) {
    match item {
        SceneItem::Plot(plot) => draw_plot(band, plot),
        SceneItem::Text(text) => draw_text(band, text),
        SceneItem::Shape(shape) => draw_shape(band, shape),
        SceneItem::Label(label) => draw_label(band, label),
    }
}

/// The width and height in pixels of `scene` drawn at `dpi`.
pub(crate) fn pixel_size(scene: &Scene, dpi: f64) -> Result<(u32, u32), RenderError> {
    let per_point = dpi / 72.0;
    let size = |points: f64| -> Result<u32, RenderError> {
        let pixels = (points * per_point).round();
        if pixels.is_finite() && pixels >= 1.0 && pixels <= f64::from(MAX_PIXELS) {
            Ok(pixels as u32)
        } else {
            Err(RenderError::Size(format!(
                "The image would be {pixels:.0} pixels on a side. FlowGo draws images of 1 to {MAX_PIXELS} pixels; choose fewer dots per inch."
            )))
        }
    };
    Ok((size(scene.width)?, size(scene.height)?))
}

/// Draws `scene` to `out` as a PNG.
///
/// The image is the page at [`Options::dpi`] on white. Memory use is about
/// three bands of at most [`Options::band_bytes`] (and never less than nine
/// rows of pixels) for each thread that draws, plus the scene.
pub fn render_png<W: Write>(scene: &Scene, options: Options, out: W) -> Result<Rendered, RenderError> {
    let (width, height) = pixel_size(scene, options.dpi)?;
    let mut encoder = png::Encoder::new(out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let per_metre = (options.dpi / 0.0254).round() as u32;
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: per_metre,
        yppu: per_metre,
        unit: png::Unit::Meter,
    }));
    let mut writer = encoder.write_header()?;
    let mut stream = writer.stream_writer()?;
    let rendered = draw_rgb_bands(scene, options, width, height, |rows| {
        stream.write_all(rows).map_err(RenderError::Io)
    })?;
    stream.finish()?;
    writer.finish()?;
    Ok(rendered)
}

/// Draws `scene` band by band and hands `sink` each band's rows as packed
/// RGB, top to bottom.
///
/// The bands are drawn on a few threads, each with a band of its own, while
/// this one passes on what is ready: thread `t` of `n` draws every `n`th
/// band from the `t`th, so the bands are taken from the threads in turn.
pub(crate) fn draw_rgb_bands(
    scene: &Scene,
    options: Options,
    width: u32,
    height: u32,
    mut sink: impl FnMut(&[u8]) -> Result<(), RenderError>,
) -> Result<Rendered, RenderError> {
    let row_bytes = width as usize * 4;
    let band_rows = (options.band_bytes / row_bytes)
        .saturating_sub(2 * SPARE_ROWS as usize)
        .clamp(1, height as usize) as u32;
    let bands = height.div_ceil(band_rows);
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| u32::try_from(n.get()).unwrap_or(MAX_THREADS))
        .min(MAX_THREADS)
        .min(bands);
    // The bands of one thread, in order. Ends early when nobody takes them.
    let draw = |from: u32, step: u32, give: &mut dyn FnMut(Vec<u8>) -> bool| -> Result<(), RenderError> {
        let mut pixels = Pixmap::new(width, band_rows + 2 * SPARE_ROWS)
            .ok_or_else(|| RenderError::Size("The image has no size.".to_owned()))?;
        let font = Font::embedded();
        for band in (from..bands).step_by(step as usize) {
            let first_row = band * band_rows;
            let rows = band_rows.min(height - first_row);
            if !give(draw_band(
                scene,
                options,
                &mut pixels,
                font.as_ref(),
                first_row,
                rows,
            )) {
                break;
            }
        }
        Ok(())
    };
    let mut failed = None;
    if threads <= 1 {
        draw(0, 1, &mut |rgb| {
            failed = sink(&rgb).err();
            failed.is_none()
        })?;
    } else {
        std::thread::scope(|scope| -> Result<(), RenderError> {
            let (workers, ready): (Vec<_>, Vec<_>) = (0..threads)
                .map(|t| {
                    // One band waits while the next is drawn.
                    let (give, take) = std::sync::mpsc::sync_channel::<Vec<u8>>(1);
                    let draw = &draw;
                    let worker = scope.spawn(move || draw(t, threads, &mut |rgb| give.send(rgb).is_ok()));
                    (worker, take)
                })
                .unzip();
            for band in 0..bands {
                // A thread that stopped says why when it is joined.
                let Ok(rgb) = ready[(band % threads) as usize].recv() else {
                    break;
                };
                if let Err(error) = sink(&rgb) {
                    failed = Some(error);
                    break;
                }
            }
            drop(ready);
            for worker in workers {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
            }
            Ok(())
        })?;
    }
    if let Some(error) = failed {
        return Err(error);
    }
    Ok(Rendered {
        width,
        height,
        bands,
        band_bytes: (band_rows + 2 * SPARE_ROWS) as usize * row_bytes,
    })
}

/// The rows of one band as packed RGB. `pixels` is the thread's own band,
/// with the spare rows above and below.
fn draw_band(
    scene: &Scene,
    options: Options,
    pixels: &mut Pixmap,
    font: Option<&Font>,
    first_row: u32,
    rows: u32,
) -> Vec<u8> {
    let scale = (options.dpi / 72.0) as f32;
    pixels.fill(Color::WHITE);
    let mut band = Band {
        pixels,
        to_pixels: Transform::from_scale(scale, scale)
            .post_translate(0.0, (SPARE_ROWS as f32) - first_row as f32),
        font,
        scale,
        first_row: first_row as f32 - SPARE_ROWS as f32,
        top: (first_row as f32 - SPARE_ROWS as f32) / scale,
        bottom: (first_row + rows + SPARE_ROWS) as f32 / scale,
    };
    for item in &scene.items {
        draw_item(&mut band, item);
    }
    // The page is white and opaque, so the colours are stored as drawn.
    let row_bytes = pixels.width() as usize * 4;
    let skip = SPARE_ROWS as usize * row_bytes;
    pixels.data()[skip..skip + rows as usize * row_bytes]
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect()
}
