//! The gates drawn on a plot of a page or a picture, with their shares.
//!
//! The gates on a plot are the populations gated out of the one it shows,
//! when their gate is on the plot's parameters. The shares are those of
//! `gates.tree`, written as the gating tree writes them.

use std::collections::BTreeMap;

use flowgo_gate::Scale;
use flowgo_layout::model::parse_color;
use flowgo_layout::{OutlineScene, PlotItem, ShareScene};

use crate::gating::{GateSpec, PopulationRow, Span};
use crate::page_data::PageData;
use crate::session::Session;

/// The corners an ellipse is drawn with.
const ELLIPSE_CORNERS: usize = 48;
/// The side of the grid an ellipse is stored on.
const ELLIPSE_GRID: f64 = 256.0;

/// The colour of a gate's line and words.
const INK: [u8; 3] = [0, 0, 0];

/// `value` with `decimals` decimals, a tie rounded up as JavaScript's
/// `toFixed` does and Rust does not.
pub(crate) fn fixed(value: f64, decimals: usize) -> String {
    // A double has an end: 1,100 decimals hold any of them exactly.
    let exact = format!("{value:.1100}");
    let tie = exact.split_once('.').is_some_and(|(_, part)| {
        let rest = &part[decimals..];
        rest.starts_with('5') && rest[1..].bytes().all(|digit| digit == b'0')
    });
    // The next double up is past the tie. Shares are never negative.
    let value = if tie {
        f64::from_bits(value.to_bits() + 1)
    } else {
        value
    };
    format!("{value:.decimals$}")
}

/// A share in percent as the gating tree writes it (`formatPercent` in
/// `app/src/ui/gateTree.ts`): three significant digits and at most two
/// decimals, and a share too small for them is not written as zero.
pub(crate) fn percent_text(percent: f64) -> String {
    if percent == 0.0 {
        "0%".to_owned()
    } else if percent < 0.005 {
        "<0.01%".to_owned()
    } else if percent >= 99.95 {
        fixed(percent, 0) + "%"
    } else if percent >= 9.995 {
        fixed(percent, 1) + "%"
    } else {
        fixed(percent, 2) + "%"
    }
}

/// A gate with its name and share, in black.
pub(crate) fn mark_of(row: &PopulationRow, points: Vec<[f64; 2]>, closed: bool) -> OutlineScene {
    OutlineScene {
        label: row.name.clone(),
        points,
        closed,
        color: INK,
        dashed: row.inverted,
        shares: row
            .of_parent
            .map(|percent| ShareScene {
                percent,
                text: percent_text(percent),
                color: INK,
            })
            .into_iter()
            .collect(),
    }
}

/// Whether two outlines are the same line on the plot.
fn same_line(a: &OutlineScene, b: &OutlineScene) -> bool {
    a.closed == b.closed
        && a.dashed == b.dashed
        && a.points.len() == b.points.len()
        && a.points
            .iter()
            .flatten()
            .zip(b.points.iter().flatten())
            .all(|(a, b)| a == b || (a - b).abs() < 1e-6)
}

/// A layer's colour and one of its gates.
type Colored = ([u8; 3], OutlineScene);

/// The gates of a plot's layers as one set, from each layer's colour and own
/// gates.
///
/// A gate that every layer has at the same place is drawn once, in black. One
/// that sits elsewhere in some layer is drawn for each layer in the layer's
/// colour, so that no share stands beside a line it was not counted with.
/// With several layers each share has its layer's colour.
fn merged(layers: Vec<([u8; 3], Vec<OutlineScene>)>) -> Vec<OutlineScene> {
    let several = layers.len() > 1;
    // The gates of one name, by the order they were first met in. A name
    // that a layer has twice is two gates.
    let mut gates: Vec<((String, usize), Vec<Colored>)> = Vec::new();
    for (color, marks) in layers {
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for mark in marks {
            let turn = seen.entry(mark.label.clone()).or_default();
            let key = (mark.label.clone(), *turn);
            *turn += 1;
            match gates.iter_mut().find(|(other, _)| *other == key) {
                Some((_, held)) => held.push((color, mark)),
                None => gates.push((key, vec![(color, mark)])),
            }
        }
    }
    let mut out = Vec::new();
    for (_, mut held) in gates {
        if several {
            for (color, mark) in &mut held {
                for share in &mut mark.shares {
                    share.color = *color;
                }
            }
        }
        let shares = held.iter().flat_map(|(_, mark)| mark.shares.clone()).collect();
        let together = held.windows(2).all(|pair| same_line(&pair[0].1, &pair[1].1));
        if !together {
            // The lines without words first; the first one carries them all.
            for (color, mark) in held.iter().skip(1) {
                out.push(OutlineScene {
                    label: String::new(),
                    shares: Vec::new(),
                    color: *color,
                    ..mark.clone()
                });
            }
        }
        let (color, mark) = held.swap_remove(0);
        out.push(OutlineScene {
            shares,
            color: if together { INK } else { color },
            ..mark
        });
    }
    out
}

/// Where a value of a gate's side sits on the axis; a side without a limit
/// sits at that end of the axis.
fn side(scale: &Scale, value: Option<f64>, open_end: f64) -> f64 {
    value.map_or(open_end, |value| scale.position(value))
}

fn span(scale: &Scale, span: &Span) -> (f64, f64) {
    (side(scale, span.min, 0.0), side(scale, span.max, 1.0))
}

/// The corners of a gate on a plot of the parameters at `x` and `y`, as
/// fractions of the plot's box, and whether they close. `None` when the
/// gate is on other parameters than the plot.
pub(crate) fn outline(
    gate: &GateSpec,
    x: usize,
    y: Option<usize>,
    x_scale: &Scale,
    y_scale: Option<&Scale>,
) -> Option<(Vec<[f64; 2]>, bool)> {
    // A gate drawn with its axes the other way round is turned over.
    let turned = |gate_x: usize, gate_y: usize| -> Option<bool> {
        match y {
            Some(y) if (gate_x, gate_y) == (x, y) => Some(false),
            Some(y) if (gate_x, gate_y) == (y, x) && x != y => Some(true),
            _ => None,
        }
    };
    let place = |points: Vec<[f64; 2]>, turned: bool| -> Vec<[f64; 2]> {
        points
            .into_iter()
            .map(|[a, b]| if turned { [b, a] } else { [a, b] })
            .collect()
    };
    match gate {
        GateSpec::Polygon {
            x: gate_x,
            y: gate_y,
            vertices,
        } => {
            let turned = turned(*gate_x, *gate_y)?;
            let (across, up) = if turned {
                (y_scale?, x_scale)
            } else {
                (x_scale, y_scale?)
            };
            let points = vertices
                .iter()
                .map(|[a, b]| [across.position(*a), up.position(*b)])
                .collect();
            Some((place(points, turned), true))
        }
        GateSpec::Rectangle {
            x: gate_x,
            y: gate_y,
            x_range,
            y_range,
        } => {
            let turned = turned(*gate_x, *gate_y)?;
            let (across, up) = if turned {
                (y_scale?, x_scale)
            } else {
                (x_scale, y_scale?)
            };
            let (left, right) = span(across, x_range);
            let (low, high) = span(up, y_range);
            let points = vec![[left, low], [right, low], [right, high], [left, high]];
            Some((place(points, turned), true))
        }
        GateSpec::Ellipse {
            x: gate_x,
            y: gate_y,
            foci,
            distance,
        } => {
            let turned = turned(*gate_x, *gate_y)?;
            let [[x1, y1], [x2, y2]] = *foci;
            let (cx, cy) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);
            let major = distance / 2.0;
            let focal = ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt() / 2.0;
            let minor = (major * major - focal * focal).max(0.0).sqrt();
            let (sin, cos) = (y2 - y1).atan2(x2 - x1).sin_cos();
            let points = (0..ELLIPSE_CORNERS)
                .map(|step| {
                    let angle = step as f64 / ELLIPSE_CORNERS as f64 * std::f64::consts::TAU;
                    let (a, b) = (major * angle.cos(), minor * angle.sin());
                    [
                        (cx + a * cos - b * sin) / ELLIPSE_GRID,
                        (cy + a * sin + b * cos) / ELLIPSE_GRID,
                    ]
                })
                .collect();
            Some((place(points, turned), true))
        }
        GateSpec::Range { x: gate_x, range } => match y {
            // On a histogram: a bar across the top with a leg at each end.
            None if *gate_x == x => {
                let (left, right) = span(x_scale, range);
                Some((
                    vec![[left, 0.0], [left, 0.92], [right, 0.92], [right, 0.0]],
                    false,
                ))
            }
            // On a plot of two parameters: a band across the other one.
            Some(_) if *gate_x == x => {
                let (left, right) = span(x_scale, range);
                Some((vec![[left, 0.0], [right, 0.0], [right, 1.0], [left, 1.0]], true))
            }
            Some(y) if *gate_x == y => {
                let (low, high) = span(y_scale?, range);
                Some((vec![[0.0, low], [1.0, low], [1.0, high], [0.0, high]], true))
            }
            _ => None,
        },
        GateSpec::Quadrant { .. } | GateSpec::Bisector { .. } => None,
    }
}

impl Session {
    /// The gates of the first `shown` layers of a plot. A layer that cannot be
    /// drawn has none: the plot already says why.
    pub(crate) fn plot_gates(&self, plot: &PlotItem, shown: usize, data: &mut PageData) -> Vec<OutlineScene> {
        let mut layers = Vec::new();
        for layer in &plot.layers[..shown] {
            let Some(sample) = data.sample(self, layer.sample) else {
                continue;
            };
            let Some(x) = sample.position(&plot.x_param) else {
                continue;
            };
            let y = match &plot.y_param {
                Some(name) => match sample.position(name) {
                    Some(y) => Some(y),
                    None => continue,
                },
                None => None,
            };
            let Some(tree) = data.tree(self, layer.sample) else {
                continue;
            };
            let mut gated = tree
                .populations
                .iter()
                .filter(|row| row.parent == layer.population)
                .peekable();
            if gated.peek().is_none() {
                layers.push((parse_color(&layer.color).unwrap_or(INK), Vec::new()));
                continue;
            }
            let (Ok((x_scale, _)), Ok(y_scale)) = (
                self.scale_at(&sample, x),
                y.map(|y| self.scale_at(&sample, y).map(|found| found.0))
                    .transpose(),
            ) else {
                continue;
            };
            let marks = gated
                .filter_map(|row| {
                    let (points, closed) = outline(row.gate.as_ref()?, x, y, &x_scale, y_scale.as_ref())?;
                    Some(mark_of(row, points, closed))
                })
                .collect();
            layers.push((parse_color(&layer.color).unwrap_or(INK), marks));
        }
        merged(layers)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn shares_are_written_as_the_gating_tree_writes_them() {
        for (percent, text) in [
            (0.0, "0%"),
            (0.004, "<0.01%"),
            (0.005, "0.01%"),
            // Ties go up, as in the interface: 12.25 and 0.125 are exact.
            (0.125, "0.13%"),
            (12.25, "12.3%"),
            // 1.005 is a little less than it looks.
            (1.005, "1.00%"),
            (9.99, "9.99%"),
            (9.995, "10.0%"),
            (9.996, "10.0%"),
            (99.94, "99.9%"),
            (99.95, "100%"),
            (100.0, "100%"),
        ] {
            assert_eq!(percent_text(percent), text, "{percent}");
        }
    }

    fn mark(name: &str, edge: f64, share: &str) -> OutlineScene {
        OutlineScene {
            label: name.to_owned(),
            points: vec![[edge, 0.0], [1.0, 0.0]],
            closed: false,
            color: INK,
            dashed: false,
            shares: vec![ShareScene {
                percent: share.trim_end_matches('%').parse().unwrap(),
                text: share.to_owned(),
                color: INK,
            }],
        }
    }

    #[test]
    fn a_gate_at_one_place_is_drawn_once_and_one_that_moves_for_each_layer() {
        const RED: [u8; 3] = [255, 0, 0];
        const BLUE: [u8; 3] = [0, 0, 255];
        // One layer: black throughout.
        assert_eq!(
            merged(vec![(RED, vec![mark("Pos", 0.5, "1%")])]),
            [mark("Pos", 0.5, "1%")]
        );
        let found = merged(vec![
            (RED, vec![mark("Pos", 0.5, "1%"), mark("Neg", 0.2, "3%")]),
            (BLUE, vec![mark("Neg", 0.3, "4%"), mark("Pos", 0.5, "2%")]),
        ]);
        let share = |text: &str, color| ShareScene {
            percent: text.trim_end_matches('%').parse().unwrap(),
            text: text.to_owned(),
            color,
        };
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].label.as_str(), found[0].color), ("Pos", INK));
        assert_eq!(found[0].shares, [share("1%", RED), share("2%", BLUE)]);
        assert_eq!((found[1].label.as_str(), found[1].color), ("", BLUE));
        assert!(found[1].shares.is_empty());
        assert_eq!((found[2].label.as_str(), found[2].color), ("Neg", RED));
        assert_eq!(found[2].shares, [share("3%", RED), share("4%", BLUE)]);
    }

    fn near(found: [f64; 2], expected: [f64; 2]) {
        assert!(
            (found[0] - expected[0]).abs() < 1e-9 && (found[1] - expected[1]).abs() < 1e-9,
            "{found:?} is not {expected:?}"
        );
    }

    fn span(min: Option<f64>, max: Option<f64>) -> Span {
        Span {
            min,
            max,
            max_inclusive: true,
        }
    }

    #[test]
    fn outlines_sit_where_the_gate_is_on_either_way_round() {
        let (wide, tall) = (
            Scale::linear(0.0, 100.0).unwrap(),
            Scale::linear(0.0, 10.0).unwrap(),
        );
        let gate = GateSpec::Rectangle {
            x: 3,
            y: 5,
            x_range: span(Some(20.0), Some(60.0)),
            y_range: span(Some(1.0), None),
        };
        let (points, closed) = outline(&gate, 3, Some(5), &wide, Some(&tall)).unwrap();
        assert!(closed);
        near(points[0], [0.2, 0.1]);
        // A side without a limit runs to the end of the axis.
        near(points[2], [0.6, 1.0]);
        // The same gate on a plot with its axes the other way round.
        let (points, _) = outline(&gate, 5, Some(3), &tall, Some(&wide)).unwrap();
        near(points[0], [0.1, 0.2]);
        near(points[2], [1.0, 0.6]);
        // Not on a plot of other parameters, nor on a histogram.
        assert!(outline(&gate, 3, Some(4), &wide, Some(&tall)).is_none());
        assert!(outline(&gate, 3, None, &wide, None).is_none());
    }

    #[test]
    fn ellipses_and_ranges_are_drawn() {
        let scale = Scale::linear(0.0, 100.0).unwrap();
        // Half-axes 50 along x and 30 along y, in grid units.
        let gate = GateSpec::Ellipse {
            x: 0,
            y: 1,
            foci: [[88.0, 128.0], [168.0, 128.0]],
            distance: 100.0,
        };
        let (points, _) = outline(&gate, 0, Some(1), &scale, Some(&scale)).unwrap();
        near(points[0], [178.0 / 256.0, 0.5]);
        near(points[ELLIPSE_CORNERS / 4], [0.5, 158.0 / 256.0]);

        let gate = GateSpec::Range {
            x: 1,
            range: span(Some(25.0), Some(75.0)),
        };
        let (points, closed) = outline(&gate, 1, None, &scale, None).unwrap();
        assert!(!closed);
        near(points[0], [0.25, 0.0]);
        near(points[3], [0.75, 0.0]);
        // On a plot of two parameters it is a band across the other one.
        let (points, closed) = outline(&gate, 0, Some(1), &scale, Some(&scale)).unwrap();
        assert!(closed);
        near(points[0], [0.0, 0.25]);
        near(points[2], [1.0, 0.75]);
    }
}
