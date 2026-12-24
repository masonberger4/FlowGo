//! Measurements of a cell from its images: its outline, and the size,
//! shape, brightness and position of its light in each channel.
//!
//! The measurements carry the names and follow the one-line definitions of
//! the A8 user's guide (p111 to 113). What the guide leaves open is chosen
//! here and unverified against the A8's own numbers:
//!
//! * **The outline** ([`Region`]) is the guide's Region of Analysis. It
//!   comes from one channel and is used for all of them. On the one A8 image
//!   measured, the fluorescence channels are noisy across the whole height
//!   of the laser beam, far beyond the cell, so they cannot give an outline
//!   of their own; the side scatter image can. The image is smoothed over 3
//!   by 3 pixels, its background taken away, and the pixels above a
//!   threshold are the cell. Specks are dropped and holes filled.
//! * **Brightness** is measured above the background: the median of the
//!   channel outside the outline. For [`ChannelMeasures::total`] every pixel
//!   counts, also those below the background.
//! * **Shape and position** weigh every pixel by its brightness above the
//!   background; pixels below it weigh nothing. The long and short axis
//!   moments are standard deviations along the light's own axes, the radial
//!   moment is the mean distance from its center. Distances are in pixel
//!   heights and use the pixel shape the file declares (see
//!   [`Resolution`](crate::Resolution)), or a round cell would not
//!   measure as round.

use crate::{Channel, Pixels};

/// How wide the border is that gives an image's background, in pixels.
const EDGE: usize = 4;
/// The smallest patch that counts as part of a cell, in pixels.
const MIN_PATCH: usize = 12;
/// Patches smaller than this share of the largest one are dropped.
const MIN_SHARE: usize = 10;
/// The automatic threshold, in standard deviations of the smoothed border.
/// On the one A8 image measured, 8 to 15 gave one clean outline and 6 let
/// specks of the background in.
const NOISE_TIMES: f64 = 10.0;

/// The background of a smoothed image, read from its border.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Background {
    /// The median of the border.
    pub level: f64,
    /// The border's spread as a standard deviation, from the median
    /// absolute deviation, so that a cell touching the border matters
    /// little.
    pub noise: f64,
}

/// The pixels of an image that are the cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    width: usize,
    height: usize,
    inside: Vec<bool>,
}

/// What one channel shows inside a region. A measurement that the light
/// cannot give, such as the shape of a channel without any, is NaN.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChannelMeasures {
    /// The sum of the pixels in the region, above the background.
    pub total: f64,
    /// The brightest pixel of the whole image, above the background.
    pub max: f64,
    /// `total` over `max`.
    pub diffusivity: f64,
    /// One minus the short axis moment over the long one: 0 when round.
    pub eccentricity: f64,
    /// The mean distance of the light from its center, in pixel heights.
    pub radial_moment: f64,
    /// The spread of the light along its longest axis, in pixel heights.
    pub long_axis: f64,
    /// The spread of the light along its shortest axis, in pixel heights.
    pub short_axis: f64,
    /// The column of the light's center, counted from 0 at the left.
    pub center_x: f64,
    /// The row of the light's center, counted from 0 at the top.
    pub center_y: f64,
}

impl ChannelMeasures {
    const NONE: ChannelMeasures = ChannelMeasures {
        total: f64::NAN,
        max: f64::NAN,
        diffusivity: f64::NAN,
        eccentricity: f64::NAN,
        radial_moment: f64::NAN,
        long_axis: f64::NAN,
        short_axis: f64::NAN,
        center_x: f64::NAN,
        center_y: f64::NAN,
    };

    /// The distance between the centers of two channels' light, in pixel
    /// heights.
    pub fn center_distance(&self, other: &ChannelMeasures, pixel_shape: f64) -> f64 {
        ((self.center_x - other.center_x) * pixel_shape).hypot(self.center_y - other.center_y)
    }
}

impl Channel {
    /// How many times wider than tall a pixel is, by the resolution the
    /// file declares: 1.2 for the A8. 1 when it declares none that is
    /// usable.
    pub fn pixel_shape(&self) -> f64 {
        self.resolution
            .map(|r| r.y / r.x)
            .filter(|shape| (0.1..=10.0).contains(shape))
            .unwrap_or(1.0)
    }
}

fn median(values: &mut [f64]) -> Option<f64> {
    let middle = values.len() / 2;
    (!values.is_empty()).then(|| *values.select_nth_unstable_by(middle, f64::total_cmp).1)
}

/// The image's sides, when its pixels fill them.
fn sides(pixels: &Pixels) -> Option<(usize, usize)> {
    let (width, height) = (pixels.width as usize, pixels.height as usize);
    (width > 0 && height > 0 && pixels.data.len() == width * height).then_some((width, height))
}

/// The image averaged over 3 by 3 pixels, fewer at its border. Pixels that
/// are not finite are left out of the averages.
fn smooth(pixels: &Pixels, width: usize, height: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(width * height);
    for y in 0..height {
        let rows = y.saturating_sub(1)..(y + 2).min(height);
        for x in 0..width {
            let columns = x.saturating_sub(1)..(x + 2).min(width);
            let (mut sum, mut count) = (0.0, 0.0);
            for row in rows.clone() {
                for value in &pixels.data[row * width + columns.start..row * width + columns.end] {
                    if value.is_finite() {
                        sum += f64::from(*value);
                        count += 1.0;
                    }
                }
            }
            out.push(sum / count);
        }
    }
    out
}

fn border(smoothed: &[f64], width: usize, height: usize) -> Option<Background> {
    let mut edge: Vec<f64> = smoothed
        .iter()
        .enumerate()
        .filter(|(at, value)| {
            let (x, y) = (at % width, at / width);
            value.is_finite() && (x < EDGE || y < EDGE || x + EDGE >= width || y + EDGE >= height)
        })
        .map(|(_, value)| *value)
        .collect();
    let level = median(&mut edge)?;
    for value in &mut edge {
        *value = (*value - level).abs();
    }
    Some(Background {
        level,
        noise: median(&mut edge)? * 1.4826,
    })
}

/// The background of an image after smoothing. `None` for an image without
/// a finite pixel in its border.
pub fn background(pixels: &Pixels) -> Option<Background> {
    let (width, height) = sides(pixels)?;
    border(&smooth(pixels, width, height), width, height)
}

/// The threshold that suits images with these backgrounds: ten times their
/// median noise. One threshold serves a whole sample, as on the A8, so
/// that sizes of its cells can be compared. `None` without any noise to go
/// by.
pub fn automatic_threshold(backgrounds: &[Background]) -> Option<f64> {
    let mut noise: Vec<f64> = backgrounds.iter().map(|b| b.noise).collect();
    median(&mut noise)
        .map(|noise| noise * NOISE_TIMES)
        .filter(|threshold| *threshold > 0.0)
}

/// Marks the patch of `wanted` pixels that holds `start`, by their sides,
/// and returns its pixels.
fn patch(start: usize, wanted: &[bool], seen: &mut [bool], width: usize) -> Vec<usize> {
    seen[start] = true;
    let mut found = vec![start];
    let mut next = 0;
    while let Some(&at) = found.get(next) {
        next += 1;
        let x = at % width;
        let sides = [
            (x > 0).then(|| at - 1),
            (x + 1 < width).then_some(at + 1),
            at.checked_sub(width),
            Some(at + width).filter(|below| *below < wanted.len()),
        ];
        for side in sides.into_iter().flatten() {
            if wanted[side] && !seen[side] {
                seen[side] = true;
                found.push(side);
            }
        }
    }
    found
}

impl Region {
    /// The cell in an image: what lies more than `threshold` above the
    /// image's background after smoothing. Specks are dropped and holes
    /// filled. The region is empty when nothing is that bright.
    pub fn find(pixels: &Pixels, threshold: f64) -> Region {
        let empty = |width, height| Region {
            width,
            height,
            inside: vec![false; width * height],
        };
        let Some((width, height)) = sides(pixels) else {
            return empty(0, 0);
        };
        let smoothed = smooth(pixels, width, height);
        let Some(background) = border(&smoothed, width, height) else {
            return empty(width, height);
        };
        let bright: Vec<bool> = smoothed
            .iter()
            .map(|value| value - background.level > threshold)
            .collect();

        let mut seen = vec![false; bright.len()];
        let mut patches = Vec::new();
        for at in 0..bright.len() {
            if bright[at] && !seen[at] {
                patches.push(patch(at, &bright, &mut seen, width));
            }
        }
        let largest = patches.iter().map(Vec::len).max().unwrap_or(0);
        let mut region = empty(width, height);
        for patch in patches {
            if patch.len() >= MIN_PATCH && patch.len() * MIN_SHARE >= largest {
                patch.into_iter().for_each(|at| region.inside[at] = true);
            }
        }

        // A hole is a patch of the rest that does not reach the border.
        let outside: Vec<bool> = region.inside.iter().map(|inside| !inside).collect();
        let mut seen = vec![false; outside.len()];
        for at in 0..outside.len() {
            if outside[at] && !seen[at] {
                let rest = patch(at, &outside, &mut seen, width);
                let open = rest.iter().any(|&at| {
                    let (x, y) = (at % width, at / width);
                    x == 0 || y == 0 || x + 1 == width || y + 1 == height
                });
                if !open {
                    rest.into_iter().for_each(|at| region.inside[at] = true);
                }
            }
        }
        region
    }

    /// Whether each pixel is in the region, top row first.
    pub fn inside(&self) -> &[bool] {
        &self.inside
    }

    /// The number of pixels in the region.
    pub fn size(&self) -> usize {
        self.inside.iter().filter(|inside| **inside).count()
    }

    /// The finite pixels of `pixels` in the region: column, row and value.
    fn values<'a>(&'a self, pixels: &'a Pixels) -> impl Iterator<Item = (usize, usize, f64)> + 'a {
        self.inside
            .iter()
            .zip(&pixels.data)
            .enumerate()
            .filter(|(_, (inside, value))| **inside && value.is_finite())
            .map(|(at, (_, value))| (at % self.width, at / self.width, f64::from(*value)))
    }

    fn fits(&self, pixels: &Pixels) -> bool {
        sides(pixels) == Some((self.width, self.height))
    }

    /// Measures one channel inside the region. Everything is NaN when the
    /// region is empty or the channel has another size.
    pub fn measure(&self, pixels: &Pixels, pixel_shape: f64) -> ChannelMeasures {
        if !self.fits(pixels) || self.size() == 0 {
            return ChannelMeasures::NONE;
        }
        let mut outside: Vec<f64> = self
            .inside
            .iter()
            .zip(&pixels.data)
            .filter(|(inside, value)| !**inside && value.is_finite())
            .map(|(_, value)| f64::from(*value))
            .collect();
        let background = median(&mut outside).unwrap_or(0.0);
        let total = self.values(pixels).map(|(_, _, v)| v - background).sum::<f64>();
        let max = pixels
            .min_max()
            .map_or(f64::NAN, |(_, max)| f64::from(max) - background);

        let light = || {
            self.values(pixels)
                .map(|(x, y, v)| (x as f64, y as f64, (v - background).max(0.0)))
        };
        let (mut weight, mut sum_x, mut sum_y) = (0.0, 0.0, 0.0);
        for (x, y, w) in light() {
            weight += w;
            sum_x += w * x;
            sum_y += w * y;
        }
        let mut measures = ChannelMeasures {
            total,
            max,
            diffusivity: if max > 0.0 { total / max } else { f64::NAN },
            ..ChannelMeasures::NONE
        };
        if weight <= 0.0 {
            return measures;
        }
        let (center_x, center_y) = (sum_x / weight, sum_y / weight);
        let (mut xx, mut yy, mut xy, mut distance) = (0.0, 0.0, 0.0, 0.0);
        for (x, y, w) in light() {
            let (dx, dy) = ((x - center_x) * pixel_shape, y - center_y);
            xx += w * dx * dx;
            yy += w * dy * dy;
            xy += w * dx * dy;
            distance += w * dx.hypot(dy);
        }
        // The spreads along the light's own axes: the square roots of the
        // eigenvalues of its covariance.
        let (xx, yy, xy) = (xx / weight, yy / weight, xy / weight);
        let middle = f64::midpoint(xx, yy);
        let reach = ((xx - yy) / 2.0).hypot(xy);
        measures.long_axis = (middle + reach).sqrt();
        measures.short_axis = (middle - reach).max(0.0).sqrt();
        if measures.long_axis > 0.0 {
            measures.eccentricity = 1.0 - measures.short_axis / measures.long_axis;
        }
        measures.radial_moment = distance / weight;
        measures.center_x = center_x;
        measures.center_y = center_y;
        measures
    }

    /// How far two channels rise and fall together over the region's
    /// pixels: Pearson's correlation, from -1 to 1. NaN when either is flat
    /// or the region has fewer than three pixels.
    pub fn correlation(&self, a: &Pixels, b: &Pixels) -> f64 {
        if !self.fits(a) || !self.fits(b) {
            return f64::NAN;
        }
        let pairs: Vec<(f64, f64)> = self
            .inside
            .iter()
            .zip(a.data.iter().zip(&b.data))
            .filter(|(inside, (a, b))| **inside && a.is_finite() && b.is_finite())
            .map(|(_, (a, b))| (f64::from(*a), f64::from(*b)))
            .collect();
        pearson(&pairs)
    }
}

/// Pearson's correlation of pairs of values, NaN when there are fewer than
/// three or either side is flat.
pub fn pearson(pairs: &[(f64, f64)]) -> f64 {
    if pairs.len() < 3 {
        return f64::NAN;
    }
    let n = pairs.len() as f64;
    let mean_a = pairs.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_b = pairs.iter().map(|p| p.1).sum::<f64>() / n;
    let (mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0);
    for (a, b) in pairs {
        let (da, db) = (a - mean_a, b - mean_b);
        aa += da * da;
        bb += db * db;
        ab += da * db;
    }
    if aa > 0.0 && bb > 0.0 {
        (ab / (aa.sqrt() * bb.sqrt())).clamp(-1.0, 1.0)
    } else {
        f64::NAN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: u32 = 60;
    const HEIGHT: u32 = 50;

    /// An image with a background of `base` with a little texture, plus
    /// what `light` gives at each column and row.
    fn image(base: f64, light: impl Fn(f64, f64) -> f64) -> Pixels {
        let mut data = Vec::new();
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let texture = f64::from((x * 7 + y * 13) % 11) / 11.0 - 0.45;
                data.push((base + 0.001 * texture + light(f64::from(x), f64::from(y))) as f32);
            }
        }
        Pixels {
            width: WIDTH,
            height: HEIGHT,
            data,
        }
    }

    /// 1 inside an ellipse, 0 outside.
    fn ellipse(cx: f64, cy: f64, rx: f64, ry: f64) -> impl Fn(f64, f64) -> f64 {
        move |x, y| f64::from(u8::from(((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0))
    }

    fn near(value: f64, expected: f64, within: f64) {
        assert!((value - expected).abs() <= within, "{value} is not {expected}");
    }

    fn threshold(pixels: &Pixels) -> f64 {
        automatic_threshold(&[background(pixels).unwrap()]).unwrap()
    }

    #[test]
    fn a_disc_measures_as_a_disc() {
        let cell = image(0.2, ellipse(30.0, 25.0, 12.0, 12.0));
        // Halfway up the edge, so that smoothing does not widen the disc.
        let region = Region::find(&cell, 0.5);
        near(region.size() as f64, std::f64::consts::PI * 144.0, 20.0);
        let m = region.measure(&cell, 1.0);
        near(m.center_x, 30.0, 0.05);
        near(m.center_y, 25.0, 0.05);
        near(m.max, 1.0, 0.01);
        near(m.total, std::f64::consts::PI * 144.0, 20.0);
        near(m.diffusivity, m.total / m.max, 1e-9);
        near(m.eccentricity, 0.0, 0.02);
        // A flat disc: r/2 along any axis and 2r/3 on average.
        near(m.long_axis, 6.0, 0.15);
        near(m.short_axis, 6.0, 0.15);
        near(m.radial_moment, 8.0, 0.15);
    }

    #[test]
    fn an_ellipse_has_the_ratio_of_its_axes() {
        let cell = image(0.0, ellipse(30.0, 25.0, 20.0, 10.0));
        let m = Region::find(&cell, 0.5).measure(&cell, 1.0);
        near(m.eccentricity, 0.5, 0.02);
        // The same picture with pixels half as wide as tall is a circle.
        let round = Region::find(&cell, 0.5).measure(&cell, 0.5);
        near(round.eccentricity, 0.0, 0.03);
    }

    #[test]
    fn the_axes_do_not_depend_on_the_direction() {
        let slanted = image(0.0, |x, y| {
            let (u, v) = (
                (x - 30.0 + y - 25.0) / 2f64.sqrt(),
                (x - 30.0 - y + 25.0) / 2f64.sqrt(),
            );
            ellipse(0.0, 0.0, 18.0, 9.0)(u, v)
        });
        let m = Region::find(&slanted, 0.5).measure(&slanted, 1.0);
        near(m.eccentricity, 0.5, 0.02);
        near(m.long_axis, 9.0, 0.2);
    }

    #[test]
    fn the_automatic_threshold_takes_the_cell_and_not_the_background() {
        let cell = image(0.2, |x, y| 0.1 * ellipse(30.0, 25.0, 12.0, 12.0)(x, y));
        let size = Region::find(&cell, threshold(&cell)).size() as f64;
        // Smoothing lets the outline reach one pixel out at most.
        assert!((450.0..=560.0).contains(&size), "{size}");
        let nothing = image(0.2, |_, _| 0.0);
        let empty = Region::find(&nothing, threshold(&nothing));
        assert_eq!(empty.size(), 0);
        assert!(empty.measure(&nothing, 1.0).total.is_nan());
    }

    #[test]
    fn specks_go_and_holes_are_filled_and_a_second_cell_stays() {
        let ring = image(0.0, |x, y| {
            ellipse(18.0, 25.0, 10.0, 10.0)(x, y) - ellipse(18.0, 25.0, 4.0, 4.0)(x, y)
                + ellipse(44.0, 25.0, 6.0, 6.0)(x, y)
                + ellipse(55.0, 8.0, 1.0, 1.0)(x, y)
        });
        let region = Region::find(&ring, 0.5);
        let at = |x: usize, y: usize| region.inside()[y * WIDTH as usize + x];
        assert!(at(18, 25), "the hole is filled");
        assert!(at(44, 25), "the second cell is kept");
        assert!(!at(55, 8), "the speck is dropped");
    }

    #[test]
    fn channels_are_compared_inside_the_outline() {
        let left = image(0.0, |x, y| {
            ellipse(30.0, 25.0, 12.0, 12.0)(x, y) * (40.0 - x) / 20.0
        });
        let right = image(0.0, |x, y| {
            ellipse(30.0, 25.0, 12.0, 12.0)(x, y) * (x - 20.0) / 20.0
        });
        let region = Region::find(&image(0.0, ellipse(30.0, 25.0, 9.0, 9.0)), 0.5);
        near(region.correlation(&left, &left), 1.0, 1e-9);
        near(region.correlation(&left, &right), -1.0, 0.001);
        let (a, b) = (region.measure(&left, 1.0), region.measure(&right, 1.0));
        near(a.center_distance(&b, 1.0), b.center_x - a.center_x, 0.01);
        assert!(a.center_distance(&b, 1.2) > a.center_distance(&b, 1.0));
        let flat = Pixels {
            data: vec![1.0; (WIDTH * HEIGHT) as usize],
            ..left.clone()
        };
        assert!(region.correlation(&left, &flat).is_nan());
    }

    #[test]
    fn broken_images_give_no_numbers_and_no_panic() {
        let bad = [
            Pixels {
                width: 0,
                height: 0,
                data: vec![],
            },
            Pixels {
                width: 3,
                height: 3,
                data: vec![1.0],
            },
            Pixels {
                width: 2,
                height: 2,
                data: vec![f32::NAN; 4],
            },
        ];
        for pixels in bad {
            assert_eq!(background(&pixels), None);
            let region = Region::find(&pixels, 0.1);
            assert_eq!(region.size(), 0);
            assert!(region.measure(&pixels, 1.0).total.is_nan());
            assert!(region.correlation(&pixels, &pixels).is_nan());
        }
        assert_eq!(automatic_threshold(&[]), None);
    }
}
