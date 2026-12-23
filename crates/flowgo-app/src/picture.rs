//! A picture of one plot with its gates.
//!
//! The gating screen draws its plots in the interface, from the counts of
//! `plot.frame`. An assistant cannot see that screen, so `plot.picture`
//! draws the same plot here: the same events on the same axis scales, with
//! the outlines of the gates drawn on it, as a PNG. The drawing is the
//! layout engine's ([`flowgo_layout`]), so a plot looks as it does on a
//! layout page.

use std::collections::BTreeMap;

use flowgo_gate::Scale;
use flowgo_layout::{Layer, Options, OutlineScene, PlotItem, Scene, SceneItem, TextScene, YMode, render_png};
use serde::Deserialize;
use serde_json::json;

use crate::error::AppError;
use crate::gating::{GateSpec, Span};
use crate::layout::{BAND_BYTES, render_error};
use crate::plot::Frame;
use crate::session::Session;

/// The side of the plot's box, in points.
const BOX: f64 = 300.0;
/// The room left of the box, for the y axis.
const LEFT: f64 = 72.0;
/// The room above the box, for the two lines of the title.
const TOP: f64 = 38.0;
/// The room right of the box.
const RIGHT: f64 = 18.0;
/// The room below the box, for the x axis.
const BELOW: f64 = 44.0;
/// The pixels per point of the picture, unless asked otherwise.
const SCALE: f64 = 1.5;
/// The corners an ellipse is drawn with.
const ELLIPSE_CORNERS: usize = 48;
/// The side of the grid an ellipse is stored on.
const ELLIPSE_GRID: f64 = 256.0;

/// The letters of a title line that fit on the picture.
const TITLE_LETTERS: usize = 72;

/// The arguments of `plot.picture`.
#[derive(Debug, Clone, Deserialize)]
pub struct PictureArgs {
    /// The sample.
    pub sample: u64,
    /// The position of the parameter on the x axis.
    pub x: usize,
    /// The position of the parameter on the y axis. Without one the plot is
    /// a histogram.
    #[serde(default)]
    pub y: Option<usize>,
    /// The population whose events are shown. Without one, all events.
    #[serde(default)]
    pub population: Option<u64>,
    /// The pixels per point, 0.5 to 4. 1.5 when left out.
    #[serde(default)]
    pub scale: Option<f64>,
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
fn outline(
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
    /// A plot of one population of a sample with the gates drawn on it, as
    /// a frame whose data is a PNG.
    ///
    /// The events, the axis scales and the counts are those of `plot.frame`
    /// and `gates.tree`. The gates drawn are the populations gated from the
    /// one shown, when their gate is on the plot's parameters; the header
    /// lists each with its count and says whether it was drawn.
    pub fn plot_picture(&self, arguments: &PictureArgs) -> Result<Frame, AppError> {
        let scale = arguments.scale.unwrap_or(SCALE);
        if !(scale.is_finite() && (0.5..=4.0).contains(&scale)) {
            return Err(AppError::invalid(
                "A plot's picture is drawn at 0.5 to 4 pixels per point.",
            ));
        }
        let sample = self.sampled(arguments.sample)?;
        sample.check(arguments.x)?;
        if let Some(y) = arguments.y {
            sample.check(y)?;
        }
        let tree = self.gate_tree(arguments.sample)?;
        let shown = match arguments.population {
            Some(id) => Some(tree.populations.iter().find(|row| row.id == id).ok_or_else(|| {
                AppError::not_found(format!("{} has no population {id}.", sample.record.name))
            })?),
            None => None,
        };

        let plot = PlotItem {
            x: LEFT,
            y: TOP,
            width: BOX,
            height: BOX,
            x_param: sample.names[arguments.x].clone(),
            y_param: arguments.y.map(|y| sample.names[y].clone()),
            y_mode: YMode::default(),
            legend: false,
            layers: vec![Layer {
                sample: arguments.sample,
                population: arguments.population,
                color: "#3b6fb6".to_owned(),
                label: None,
                control: false,
            }],
        };
        let mut warnings = Vec::new();
        let mut scene = self.plot_scene(&plot, &mut BTreeMap::new(), &mut warnings);

        let x_scale = self.scale_at(&sample, arguments.x)?.0;
        let y_scale = arguments
            .y
            .map(|y| self.scale_at(&sample, y).map(|found| found.0))
            .transpose()?;
        let mut gates = Vec::new();
        for row in tree
            .populations
            .iter()
            .filter(|row| row.parent == arguments.population)
        {
            let drawn = row
                .gate
                .as_ref()
                .and_then(|gate| outline(gate, arguments.x, arguments.y, &x_scale, y_scale.as_ref()));
            gates.push(json!({
                "id": row.id,
                "name": row.name,
                "count": row.count,
                "of_parent": row.of_parent,
                "inverted": row.inverted,
                "drawn": drawn.is_some(),
            }));
            if let Some((points, closed)) = drawn {
                let label = match row.of_parent {
                    Some(percent) => format!("{} {percent:.1}%", row.name),
                    None => row.name.clone(),
                };
                scene.outlines.push(OutlineScene {
                    label,
                    points,
                    closed,
                });
            }
        }

        let events = match shown {
            Some(row) => row.count,
            None => Some(sample.record.events),
        };
        let population = shown.map_or("All events", |row| row.name.as_str());
        let shorter = |line: String| {
            if line.chars().count() <= TITLE_LETTERS {
                line
            } else {
                line.chars().take(TITLE_LETTERS - 1).chain(['…']).collect()
            }
        };
        let line = |y: f64, text: String| {
            SceneItem::Text(TextScene {
                x: 6.0,
                y,
                text: shorter(text),
                size: 9.0,
                width: None,
                height: None,
                color: [0, 0, 0],
                border: None,
            })
        };
        let of_what = match events {
            Some(events) => format!("{population}, {events} events"),
            None => population.to_owned(),
        };
        let page = Scene {
            width: LEFT + BOX + RIGHT,
            height: TOP + BOX + BELOW,
            items: vec![
                line(3.0, sample.record.place()),
                line(16.0, of_what),
                SceneItem::Plot(scene),
            ],
        };
        let mut data = Vec::new();
        let done = render_png(
            &page,
            Options {
                dpi: 72.0 * scale,
                band_bytes: BAND_BYTES,
            },
            &mut data,
        )
        .map_err(render_error)?;
        Ok(Frame {
            header: json!({
                "kind": "png",
                "width": done.width,
                "height": done.height,
                "sample": arguments.sample,
                "name": sample.record.name,
                "well": sample.record.well(),
                "x": sample.names[arguments.x],
                "y": arguments.y.map(|y| sample.names[y].clone()),
                "population": shown.map(|row| row.name.clone()),
                "events": events,
                "gates": gates,
                "warnings": warnings,
            }),
            data,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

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
