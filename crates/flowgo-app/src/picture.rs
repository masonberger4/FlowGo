//! A picture of one plot with its gates.
//!
//! The gating screen draws its plots in the interface, from the counts of
//! `plot.frame`. An assistant cannot see that screen, so `plot.picture`
//! draws the same plot here: the same events on the same axis scales, with
//! the outlines of the gates drawn on it, as a PNG. The drawing is the
//! layout engine's ([`flowgo_layout`]), so a plot looks as it does on a
//! layout page.

use std::collections::BTreeMap;

use flowgo_layout::{Layer, Options, PlotItem, Scene, SceneItem, TextScene, YMode, render_png};
use serde::Deserialize;
use serde_json::json;

use crate::error::AppError;
use crate::gate_marks::{mark_of, outline};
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
            // The gates are added below, with the header's list of them.
            gates: false,
            layers: vec![Layer {
                sample: arguments.sample,
                population: arguments.population,
                color: "#3b6fb6".to_owned(),
                label: None,
                control: false,
            }],
        };
        let mut warnings = Vec::new();
        let mut scene = self.plot_scene(&plot, &mut BTreeMap::new(), &mut BTreeMap::new(), &mut warnings);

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
                scene.outlines.push(mark_of(row, points, closed));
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
