//! Why an automatic gate is where it is: the rule and the settings that made
//! it, kept in the workspace with the gate.
//!
//! One object of kind [`AUTO_GATE_KIND`] goes with each gate that
//! `gates.auto.plate`, `gates.auto.beads` or `gates.auto.positive` places or
//! the Auto gate tool draws, under the key of its population and in the same step of undo. It is never changed
//! afterwards. It holds the corners the gate was given, so whether the gate
//! was moved since is seen by comparing, and no edit of gates has to know of
//! it. A removed gate leaves its record behind: an undo brings the gate back
//! under the same key, and a key is never given out twice. A copy of the
//! gate points back at the record (see `gate_copies`).
//!
//! `math.gate` puts the record into words, as the [`Math`] every derived
//! number has.

use std::borrow::Cow;
use std::collections::BTreeSet;

use flowgo_analysis::{AddChain, StoredPopulation, population_key};
use flowgo_gate::{
    AutoFit, AutoMethod, BeadPeak, Gate, LiveLine, OWN_FIT_EVENTS, Placement, PopulationId, Pulse, Rule,
    Shape,
};
use flowgo_journal::{Command, CommandError, Edit, WorkspaceFile};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::analysis::Sampled;
use crate::auto::AutoTightness;
use crate::doubtful::GateEffect;
use crate::error::AppError;
use crate::gate_copies::{CopyRecord, stored_copy};
use crate::live_elsewhere::Elsewhere;
use crate::live_lines::{FewOf, LineOf, Said};
use crate::math::{Math, MathInput, Open, input, num, place};
use crate::off_scale::OffScaleCells;
use crate::session::Session;

/// How the input that is a positive gate's lower end is named.
const BEGINS: &str = "where the gate begins";

/// The kind of the record kept with an automatic gate.
pub const AUTO_GATE_KIND: &str = "auto.gate";

/// The rule that placed a gate, with its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AutoRule {
    /// The outline of the cells, without debris.
    Cells {
        tightness: AutoTightness,
        /// The density on the outline, as a share of that at the peak.
        level: f64,
    },
    /// The outline of the main band, without doublets.
    SingleCells {
        tightness: AutoTightness,
        level: f64,
        /// What was taken for a doublet, when the y axis is a width or a height.
        #[serde(default)]
        doublets: Option<Doublets>,
        /// The cell line whose samples lent the sample their gate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cells: Option<LineOf>,
    },
    /// The line between live and dead cells.
    Live {
        /// The most dye per unit of scatter.
        ratio: f64,
        /// The gap of the samples gated together, when they show one.
        usual: Option<f64>,
        /// False when the y axis is no scatter.
        per_scatter: bool,
        /// The cells too bright for the instrument, when x is a dye corrected
        /// for them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        off_scale: Option<OffScaleCells>,
        /// The cell line, when the plate map names it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cells: Option<LineOf>,
        /// The samples outside those gated together whose gap `usual` is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elsewhere: Option<Elsewhere>,
        /// The few of the samples gated together whose gap `usual` is, when
        /// there was no gap of them all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        few: Option<FewOf>,
    },
    /// The outline through a point, drawn with the Auto gate tool.
    Contour { point: [f64; 2] },
    /// The outline of calibration beads, without debris.
    Beads {
        /// The density on the outline, as a share of that at the peak.
        level: f64,
    },
    /// One of the peaks calibration beads make on one parameter.
    Peak {
        /// Which one, from 1 for the dimmest.
        number: usize,
        /// How many were looked for.
        of: usize,
        /// Where it is highest.
        at: f64,
    },
    /// Everything brighter than nearly all cells of a control.
    Positive {
        /// The stain, by its label.
        stain: String,
        /// The population the gate and the control's cells are in.
        inside: String,
        /// What the control's wells hold.
        control: String,
        /// The percentile of the control's cells where the gate begins.
        percentile: f64,
        /// The median of the control's cells on scale.
        median: f64,
        /// How many cells it has.
        events: u64,
        /// Those that did not decide where the gate begins.
        #[serde(default)]
        left_out: LeftOut,
        wells: Vec<ControlWell>,
        /// Why the control is worth a look, in words, when it is. Only the
        /// gates of its own wells are marked with it.
        #[serde(default)]
        caution: Option<String>,
    },
}

/// The cells of a control that did not decide where its gate begins. They
/// lie above it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct LeftOut {
    /// Off the instrument's scale.
    pub(crate) off_scale: u64,
    /// In a tail far above the control's main group.
    pub(crate) tail: u64,
}

impl LeftOut {
    fn any(self) -> bool {
        self.off_scale + self.tail > 0
    }

    /// Which cells of the control the percentile is one of.
    fn rest(self) -> &'static str {
        match (self.off_scale > 0, self.tail > 0) {
            (false, false) => "cells",
            (true, false) => "cells on scale",
            (false, true) => "cells in its main group",
            (true, true) => "cells on scale in its main group",
        }
    }
}

/// A sample whose cells were part of a control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ControlWell {
    pub(crate) sample: u64,
    pub(crate) name: String,
    /// The population its cells were taken from; none for all events.
    pub(crate) population: Option<u64>,
}

/// From where on an event was taken for a doublet.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Doublets {
    area: f64,
    /// A width, or an area per height.
    length: f64,
    height: bool,
}

/// How a gate of a plate came to sit where it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Placed {
    /// The outline of a cluster.
    Outline,
    /// In the gap between two clusters.
    Valley,
    /// Beside the only cluster.
    Spread,
    /// By the gap of the other samples.
    Shared,
}

/// What a gate of a plate was fitted to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Fit {
    /// The samples gated together.
    samples: usize,
    /// Events of the parent population, and those in the gate.
    parent_events: u64,
    inside_events: u64,
    /// Whether the sample has the gate of all the samples together.
    pooled: bool,
    /// Whether single cells were outlined around the sample's own main
    /// cluster, away from those of the other samples.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    apart: bool,
    clusters: usize,
    placed: Placed,
    /// Why the gate is worth a look, in words, when it is.
    #[serde(default)]
    review: Option<String>,
    /// What holds for its whole cell line, in words, for a live gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line_note: Option<String>,
}

/// The record of one automatic gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AutoRecord {
    #[serde(flatten)]
    pub(crate) rule: AutoRule,
    /// The names of the gate's parameters. A range has no `y`.
    pub(crate) x: String,
    pub(crate) y: String,
    /// The corners the gate was given, in data units; of a range, its two
    /// ends as one pair.
    pub(crate) corners: Vec<[f64; 2]>,
    /// Nothing for a gate drawn with the Auto gate tool.
    #[serde(default)]
    pub(crate) fit: Option<Fit>,
    /// The version of FlowGo whose rule it was.
    pub(crate) version: String,
}

/// The corners of a gate that is a polygon, or the ends of one that is a
/// range, and keeps what is inside. A range without an upper end has its
/// lower one twice.
fn corners(gate: &Gate) -> Option<Cow<'_, [[f64; 2]]>> {
    match &gate.shape {
        Shape::Polygon { vertices, .. } if !gate.inverted => Some(Cow::Borrowed(vertices)),
        Shape::Range { range, .. } if !gate.inverted => {
            let from = range.min?;
            Some(Cow::Owned(vec![[from, range.max.unwrap_or(from)]]))
        }
        _ => None,
    }
}

impl AutoRecord {
    /// The record of a gate `gates.auto.plate` placed.
    pub(crate) fn placed(
        (method, tightness): (&AutoMethod, AutoTightness),
        (x, y): (&str, &str),
        gate: &Gate,
        fit: &AutoFit,
        samples: usize,
        review: Option<String>,
    ) -> Option<AutoRecord> {
        let rule = match (method, fit.line) {
            (AutoMethod::Cells { level }, _) => AutoRule::Cells {
                tightness,
                level: *level,
            },
            (AutoMethod::SingleCells { level, .. }, _) => AutoRule::SingleCells {
                tightness,
                level: *level,
                doublets: fit.doublets.map(|limit| Doublets {
                    area: limit.area,
                    length: limit.length,
                    height: limit.pulse == Pulse::Height,
                }),
                cells: None,
            },
            (
                AutoMethod::Live,
                Some(LiveLine {
                    ratio,
                    usual,
                    per_scatter,
                    ..
                }),
            ) => AutoRule::Live {
                ratio,
                usual,
                per_scatter,
                off_scale: None,
                cells: None,
                elsewhere: None,
                few: None,
            },
            _ => return None,
        };
        let placed = match fit.placement {
            Placement::Valley => Placed::Valley,
            Placement::Spread => Placed::Spread,
            Placement::Shared => Placed::Shared,
            _ => Placed::Outline,
        };
        Some(AutoRecord {
            rule,
            x: x.to_owned(),
            y: y.to_owned(),
            corners: corners(gate)?.into_owned(),
            fit: Some(Fit {
                samples,
                parent_events: fit.parent_events,
                inside_events: fit.inside_events,
                pooled: fit.pooled,
                apart: fit.apart,
                clusters: fit.clusters,
                placed,
                review,
                line_note: None,
            }),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        })
    }

    /// The record of a gate drawn with the Auto gate tool, through a point.
    pub(crate) fn drawn(point: [f64; 2], (x, y): (&str, &str), gate: &Gate) -> Option<AutoRecord> {
        let finite = point.iter().all(|v| v.is_finite());
        Some(AutoRecord {
            rule: AutoRule::Contour { point },
            x: x.to_owned(),
            y: y.to_owned(),
            corners: corners(gate).filter(|_| finite)?.into_owned(),
            fit: None,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        })
    }

    /// The record of the gate around calibration beads on scatter.
    pub(crate) fn beads(
        level: f64,
        (x, y): (&str, &str),
        gate: &Gate,
        fit: &AutoFit,
        review: Option<String>,
    ) -> Option<AutoRecord> {
        Some(AutoRecord {
            rule: AutoRule::Beads { level },
            x: x.to_owned(),
            y: y.to_owned(),
            corners: corners(gate)?.into_owned(),
            fit: Some(Fit {
                samples: 1,
                parent_events: fit.parent_events,
                inside_events: fit.inside_events,
                pooled: false,
                apart: false,
                clusters: fit.clusters,
                placed: Placed::Outline,
                review,
                line_note: None,
            }),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        })
    }

    /// The record of the gate on one of `of` bead peaks, the `number`th from
    /// the dimmest, placed in `events` events.
    pub(crate) fn peak(
        (number, of): (usize, usize),
        x: &str,
        peak: &BeadPeak,
        events: u64,
        review: Option<String>,
    ) -> Option<AutoRecord> {
        Some(AutoRecord {
            rule: AutoRule::Peak {
                number,
                of,
                at: peak.at,
            },
            x: x.to_owned(),
            y: String::new(),
            corners: corners(&peak.gate)?.into_owned(),
            fit: Some(Fit {
                samples: 1,
                parent_events: events,
                inside_events: peak.events,
                pooled: false,
                apart: false,
                clusters: of,
                placed: Placed::Valley,
                review,
                line_note: None,
            }),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        })
    }

    /// The record of a gate on the cells brighter than a control, which
    /// begins at `cut`. `marked` when the sample is part of the control.
    pub(crate) fn positive(
        rule: AutoRule,
        x: &str,
        cut: f64,
        (parent_events, inside_events): (u64, u64),
        marked: bool,
    ) -> AutoRecord {
        let (samples, caution) = match &rule {
            AutoRule::Positive { wells, caution, .. } => (wells.len(), caution.clone()),
            _ => (1, None),
        };
        AutoRecord {
            rule,
            x: x.to_owned(),
            y: String::new(),
            corners: vec![[cut, cut]],
            fit: Some(Fit {
                samples,
                parent_events,
                inside_events,
                pooled: false,
                apart: false,
                clusters: 1,
                placed: Placed::Outline,
                review: caution.filter(|_| marked),
                line_note: None,
            }),
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    /// The record of a live gate on a dye corrected for cells off scale.
    pub(crate) fn with_off_scale(mut self, cells: Option<&OffScaleCells>) -> AutoRecord {
        if let AutoRule::Live { off_scale, .. } = &mut self.rule {
            *off_scale = cells.cloned();
        }
        self
    }

    /// The record of a live or single cells gate of a sample whose cell line
    /// is known.
    pub(crate) fn with_cell_line(mut self, line: Option<LineOf>) -> AutoRecord {
        if let AutoRule::Live { cells, .. } | AutoRule::SingleCells { cells, .. } = &mut self.rule {
            *cells = line;
        }
        self
    }

    /// The record of a live gate with what is said of its cell line and the
    /// samples elsewhere that placed the line.
    pub(crate) fn with_said(mut self, said: Option<&Said>, from: Option<Elsewhere>) -> AutoRecord {
        if let Some(fit) = &mut self.fit {
            fit.line_note = said.and_then(|said| said.note.clone());
        }
        if let AutoRule::Live { elsewhere, .. } = &mut self.rule {
            *elsewhere = from;
        }
        self
    }

    /// The record of a live gate with the few samples whose gap placed it.
    pub(crate) fn with_few(mut self, from: Option<FewOf>) -> AutoRecord {
        if let AutoRule::Live { few, .. } = &mut self.rule {
            *few = from;
        }
        self
    }

    /// The samples outside those gated together that placed a live line.
    fn elsewhere(&self) -> Option<Elsewhere> {
        match &self.rule {
            AutoRule::Live { elsewhere, .. } => *elsewhere,
            _ => None,
        }
    }

    /// The cell line whose own samples placed the gate, or lent it.
    fn own_line(&self) -> Option<&str> {
        match &self.rule {
            AutoRule::Live {
                cells: Some(line), ..
            }
            | AutoRule::SingleCells {
                cells: Some(line), ..
            } if line.own => Some(&line.value),
            _ => None,
        }
    }

    /// What the live gate does with cells off scale, in words.
    fn off_scale_note(&self) -> Option<String> {
        let AutoRule::Live {
            off_scale: Some(off), ..
        } = &self.rule
        else {
            return None;
        };
        let why = format!(
            "Cells off the instrument's scale in {} are too bright to unmix, and their {} comes out wrong, mostly far below zero.",
            off.detectors.join(", "),
            off.dye
        );
        Some(if off.read_on.is_empty() {
            format!("{why} No detector shows the dye alone in them, so the gate leaves them out.")
        } else {
            format!(
                "{why} For them {} is the dye as read on {}, which that light hardly reaches. For all other cells it is the unmixed dye.",
                self.x,
                off.read_on.join(", ")
            )
        })
    }

    /// Whether the gate is one on the cells brighter than a control.
    pub(crate) fn is_positive(&self) -> bool {
        matches!(self.rule, AutoRule::Positive { .. })
    }

    /// Whether the stored gate is still the one that was placed. A number
    /// read back from JSON can differ in its last digit.
    pub(crate) fn still(&self, stored: &StoredPopulation) -> bool {
        let same = |a: f64, b: f64| (a - b).abs() <= 1e-12 * a.abs().max(b.abs());
        let Rule::Gate(gate) = stored.rule.rule() else {
            return false;
        };
        let names = [&self.x, &self.y].into_iter().filter(|name| !name.is_empty());
        stored.rule.parameters().iter().eq(names)
            && corners(gate).is_some_and(|now| {
                now.len() == self.corners.len()
                    && now
                        .iter()
                        .zip(&self.corners)
                        .all(|(a, b)| same(a[0], b[0]) && same(a[1], b[1]))
            })
    }

    /// What tells a doublet by the length of its pulse.
    fn length(&self, limit: &Doublets) -> String {
        if limit.height {
            format!("{} ÷ {}", self.x, self.y)
        } else {
            self.y.clone()
        }
    }

    /// The rule in one sentence.
    fn formula(&self) -> String {
        let (x, y) = (&self.x, &self.y);
        match &self.rule {
            AutoRule::Cells { level, .. } => format!(
                "Cells are told from debris on logarithmic axes of {x} and {y}. The gate is the outline around the cells where the density of events is {}% of the density at their peak",
                percent(*level)
            ),
            AutoRule::SingleCells { level, doublets, .. } => {
                let outline = format!(
                    "The gate is the outline around the largest cluster on {x} and {y}, where the density of events is {}% of the density at its peak",
                    percent(*level)
                );
                match doublets {
                    Some(limit) => format!(
                        "{outline}. It is not stretched to take in doublets: events with {x} > {} and {} > {}",
                        brief(limit.area),
                        self.length(limit),
                        brief(limit.length)
                    ),
                    None => outline,
                }
            }
            AutoRule::Live {
                ratio,
                per_scatter: true,
                ..
            } => format!("An event is kept when {x} ≤ {} × {y}", brief(*ratio)),
            AutoRule::Live { ratio, .. } => format!("An event is kept when {x} ≤ {}", brief(*ratio)),
            AutoRule::Contour { .. } => format!(
                "The gate is the outline of equal density around the cluster on {x} and {y}, through the point that was clicked"
            ),
            AutoRule::Beads { level } => format!(
                "Beads are told from debris on logarithmic axes of {x} and {y}. The gate is the outline around the beads where the density of events is {}% of the density at their peak",
                percent(*level)
            ),
            AutoRule::Peak { number, of, .. } => format!(
                "The gate is on peak {number} of the {of} the beads make on {x}, counted from the dimmest. It ends where the density of events is lowest between this peak and the next"
            ),
            AutoRule::Positive {
                stain,
                inside,
                control,
                percentile,
                left_out,
                ..
            } => format!(
                "A cell is positive when its {stain} is above the {} percentile of the control ({control}) in {inside}, so {}% of the control's own {} are",
                nth(*percentile),
                num(((100.0 - percentile) * 1e6).round() / 1e6),
                left_out.rest()
            ),
        }
    }

    fn inputs(&self) -> Vec<MathInput> {
        let mut inputs = Vec::new();
        match &self.rule {
            AutoRule::Cells { tightness, level } | AutoRule::SingleCells { tightness, level, .. } => {
                let name = match tightness {
                    AutoTightness::Loose => "Loose",
                    AutoTightness::Usual => "Usual",
                    AutoTightness::Tight => "Tight",
                };
                inputs.push(input("Outlines", name.to_owned()));
                inputs.push(input(
                    "Density on the outline, of the peak's",
                    format!("{}%", percent(*level)),
                ));
                if let AutoRule::SingleCells {
                    doublets: Some(limit),
                    ..
                } = &self.rule
                {
                    let name = format!("Doublets: {} above", self.x);
                    inputs.push(input(name, num(limit.area)));
                    let name = format!("Doublets: and {} above", self.length(limit));
                    inputs.push(input(name, num(limit.length)));
                }
            }
            AutoRule::Live {
                ratio,
                usual,
                per_scatter,
                off_scale,
                cells,
                elsewhere: _,
                few,
            } => {
                let what = if *per_scatter {
                    format!("{} per unit of {}", self.x, self.y)
                } else {
                    self.x.clone()
                };
                inputs.push(input(format!("The line: {what}"), num(*ratio)));
                inputs.push(MathInput {
                    name: match (self.own_line(), self.elsewhere()) {
                        _ if few.is_some() => format!(
                            "The usual gap of {}",
                            few.as_ref().map(FewOf::who).unwrap_or_default()
                        ),
                        (_, Some(from)) if from.unstained => {
                            format!("Where dyed cells begin, from {}", from.who())
                        }
                        (_, Some(from)) => format!("The usual gap of {}", from.who()),
                        (Some(line), _) => format!("The usual gap of the samples of {line}"),
                        _ => "The usual gap of the samples gated together".into(),
                    },
                    value: Some(usual.map_or_else(|| "none found".to_owned(), num)),
                    open: None,
                });
                if let Some(line) = cells {
                    inputs.push(input(line.column.clone(), line.value.clone()));
                }
                if let Some(off) = off_scale {
                    inputs.push(input("Cells off scale", off.cells.to_string()));
                    inputs.push(input("Of these, kept as live", off.kept.to_string()));
                    inputs.push(input("They are off scale in", off.detectors.join(", ")));
                    if !off.read_on.is_empty() {
                        inputs.push(input("Their dye was read on", off.read_on.join(", ")));
                    }
                }
            }
            AutoRule::Contour { point } => {
                inputs.push(input(format!("{} of the point", self.x), num(point[0])));
                inputs.push(input(format!("{} of the point", self.y), num(point[1])));
            }
            AutoRule::Beads { level } => inputs.push(input(
                "Density on the outline, of the peak's",
                format!("{}%", percent(*level)),
            )),
            AutoRule::Peak { at, .. } => {
                inputs.push(input(format!("The peak: {}", self.x), num(*at)));
                if let [[from, to]] = self.corners[..] {
                    inputs.push(input("The gate from", num(from)));
                    inputs.push(input("The gate to", num(to)));
                }
            }
            AutoRule::Positive {
                stain,
                control,
                percentile,
                median,
                events,
                left_out,
                wells,
                ..
            } => {
                inputs.push(input("Control", control.clone()));
                inputs.push(input("Its samples", {
                    let names: Vec<&str> = wells.iter().map(|well| well.name.as_str()).collect();
                    names.join(", ")
                }));
                inputs.push(input("Its cells", events.to_string()));
                for (cells, why) in [
                    (left_out.off_scale, "off the instrument's scale"),
                    (left_out.tail, "far brighter than its main group"),
                ] {
                    if cells > 0 {
                        inputs.push(input(format!("Left out, {why}"), cells.to_string()));
                    }
                }
                let of = if left_out.off_scale > 0 { " on scale" } else { "" };
                inputs.push(input(format!("Its median of {stain}{of}"), num(*median)));
                if let [[from, _]] = self.corners[..] {
                    let name = format!("Its {} percentile, {BEGINS}", nth(*percentile));
                    inputs.push(input(name, num(from)));
                }
            }
        }
        if let Some(fit) = &self.fit {
            if !self.is_positive() {
                inputs.push(input("Samples gated together", fit.samples.to_string()));
            }
            if !matches!(self.rule, AutoRule::Peak { .. } | AutoRule::Positive { .. }) {
                inputs.push(input("Clusters found", fit.clusters.to_string()));
            }
            inputs.push(input("Events it was placed in", fit.parent_events.to_string()));
            inputs.push(input(
                "Events it kept when it was placed",
                fit.inside_events.to_string(),
            ));
        }
        inputs
    }

    /// How the gate came to sit there, in a sentence. `sample` is what to
    /// call the sample the rule placed it on.
    fn how(&self, sample: &str) -> Option<String> {
        let fit = self.fit.as_ref()?;
        if let AutoRule::Peak { number, of, .. } = self.rule {
            return (number == 1 || number == of).then(|| {
                "There is no bead peak on its outer side, so there it reaches as far from the peak as it does on the inner side, counted on the plot's axis, or to a smaller peak that is nearer.".to_owned()
            });
        }
        if let AutoRule::Positive {
            wells,
            caution,
            left_out,
            ..
        } = &self.rule
        {
            // Where the gate is marked with it, it is told already.
            let caution = caution.iter().filter(|_| fit.review.is_none()).cloned();
            let pooled = (wells.len() > 1).then(|| {
                "The cells of the control's samples were put together as if they were one.".to_owned()
            });
            let off = (left_out.off_scale > 0).then(|| {
                "Cells off the instrument's scale are brighter than they read, so they do not decide where the gate begins and count as positive.".to_owned()
            });
            let said: Vec<String> = caution.chain(pooled).chain(off).collect();
            return (!said.is_empty()).then(|| said.join(" "));
        }
        let live = matches!(self.rule, AutoRule::Live { .. });
        if fit.pooled {
            let few = if fit.parent_events < OWN_FIT_EVENTS {
                format!("fewer than {OWN_FIT_EVENTS} events")
            } else {
                "no cluster of its own where the others have theirs".to_owned()
            };
            if let Some(line) = self.own_line() {
                return Some(format!(
                    "With {few}, {sample} was given the gate fitted to all the samples of {line} together."
                ));
            }
            return Some(format!(
                "With {few}, {sample} was given the gate fitted to all {} samples together.",
                fit.samples
            ));
        }
        let how = match fit.placed {
            Placed::Outline if fit.apart => format!(
                "The outline was fitted to the events of {sample} itself, around the cluster that holds most of them. That lies away from the single cells of the {} samples gated together, as it does where the cells are of another size.",
                fit.samples
            ),
            Placed::Outline if fit.samples > 1 => format!(
                "The outline was fitted to the events of {sample} itself. The {} samples gated together settled which cluster to outline.",
                fit.samples
            ),
            Placed::Outline => format!("The outline was fitted to the events of {sample} itself."),
            Placed::Valley if live => {
                format!("The line lies in the gap between live and dead cells of {sample} itself.")
            }
            Placed::Valley => "The line lies in the gap between two clusters.".to_owned(),
            Placed::Shared if self.own_line().is_some() => format!(
                "The cells of {sample} form one group with no gap of their own, so the gap of the other samples of {} and the width of the group placed the line.",
                self.own_line().unwrap_or_default()
            ),
            Placed::Shared => format!("The cells of {sample} form one group with no gap of their own, so the gap of the other samples and the width of the group placed the line."),
            Placed::Spread => "No gap between live and dead cells was found, so the line lies 3 standard deviations beside the live cells.".to_owned(),
        };
        if let Some(from) = self.elsewhere() {
            return Some(from.sentence());
        }
        Some(match &self.rule {
            AutoRule::Live { few: Some(few), .. } if self.own_line().is_none() => format!(
                "{how} The samples gated together show no usual gap between live and dead cells, so it is that of {}.",
                few.who()
            ),
            AutoRule::Live {
                cells: Some(line), ..
            } if !line.own => format!(
                "{how} {} shows no clear gap of its own between live and dead cells, so the usual gap is that of all the samples gated together.",
                line.value
            ),
            _ => how,
        })
    }
}

/// A limit in a sentence, to four digits. The inputs give it in full.
pub(crate) fn brief(value: f64) -> String {
    let digits = value.abs().log10().floor();
    if value == 0.0 || !digits.is_finite() {
        return num(value);
    }
    let decimals = (3.0 - digits).max(0.0) as usize;
    num(format!("{value:.decimals$}").parse().unwrap_or(value))
}

/// A percentile in a sentence: 99th, 95th, 99.5th.
fn nth(percentile: f64) -> String {
    let ending = match percentile {
        _ if percentile.fract() != 0.0 => "th",
        51.0 | 61.0 | 71.0 | 81.0 | 91.0 => "st",
        52.0 | 62.0 | 72.0 | 82.0 | 92.0 => "nd",
        53.0 | 63.0 | 73.0 | 83.0 | 93.0 => "rd",
        _ => "th",
    };
    format!("{}{ending}", num(percentile))
}

/// A share as a percentage, without the digits a product adds.
fn percent(share: f64) -> String {
    num((share * 1e4).round() / 100.0)
}

/// Adds a series of automatic gates, each with its record.
#[derive(Debug, Clone)]
pub(crate) struct AddAuto {
    pub(crate) chain: AddChain,
    /// One per population of the chain.
    pub(crate) records: Vec<Option<AutoRecord>>,
}

impl AddAuto {
    /// Adds the gates and their records, and gives the new ids.
    pub(crate) fn add(&self, edit: &mut Edit<'_>) -> Result<Vec<PopulationId>, CommandError> {
        let ids = self.chain.add(edit)?;
        for (id, record) in ids.iter().zip(&self.records) {
            if let Some(record) = record {
                let bytes = serde_json::to_vec(record)?;
                edit.put(AUTO_GATE_KIND, &population_key(&self.chain.tree, *id), &bytes)?;
            }
        }
        Ok(ids)
    }

    /// The same gates inside a population.
    pub(crate) fn inside(&self, parent: PopulationId) -> AddAuto {
        let mut inside = self.clone();
        inside.chain.parent = Some(parent);
        inside
    }
}

impl Command for AddAuto {
    fn kind(&self) -> &str {
        "gates.auto"
    }

    fn label(&self) -> String {
        self.chain.label()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        self.add(edit).map(|_| ())
    }
}

/// Whether a population was made by an automatic gate.
pub(crate) fn is_auto(file: &WorkspaceFile, tree: &str, id: PopulationId) -> Result<bool, AppError> {
    Ok(file.contains(AUTO_GATE_KIND, &population_key(tree, id))?)
}

/// Whether a population is a gate on the cells brighter than a control, or
/// a copy of one. Results are read above such a gate, not in it.
fn is_positive(file: &WorkspaceFile, tree: &str, id: PopulationId) -> Result<bool, AppError> {
    let key = population_key(tree, id);
    let key = match stored_copy(file, &key)? {
        Some(copy) => copy.origin.auto,
        None => Some(key),
    };
    let Some(key) = key else { return Ok(false) };
    let bytes = file.get(AUTO_GATE_KIND, &key)?;
    Ok(bytes
        .and_then(|bytes| serde_json::from_slice::<AutoRecord>(&bytes).ok())
        .is_some_and(|record| record.is_positive()))
}

/// The arguments of `math.gate`.
#[derive(Debug, Deserialize)]
pub struct GateMathArgs {
    /// The sample.
    pub sample: u64,
    /// The population of an automatic gate.
    pub population: u64,
}

/// An automatic gate that was marked as worth a look when it was placed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AutoMark {
    /// The population.
    pub population: u64,
    /// Its name.
    pub gate: String,
    /// Why it was marked, in words.
    pub reason: String,
    /// Whether the gate was moved or reshaped since.
    pub changed: bool,
}

/// The arguments of `gates.live.notes`.
#[derive(Debug, Default, Deserialize)]
pub struct LiveNotesArgs {
    /// The samples, or nothing for all of them.
    #[serde(default)]
    pub samples: Option<Vec<u64>>,
}

/// What holds for the live gates of a whole cell line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LiveNote {
    /// The note, in words.
    pub note: String,
    /// The samples of the line.
    pub samples: Vec<u64>,
}

/// The records of a sample's automatic gates with their populations. The
/// stored tree is enough, so a whole workspace is looked through without
/// setting up a sample.
fn auto_records(
    open: &crate::session::Open,
    sample: u64,
) -> Result<Vec<(PopulationId, &StoredPopulation, AutoRecord)>, AppError> {
    if !open.samples.contains_key(&sample) {
        return Err(AppError::not_found(format!(
            "The workspace has no sample {sample}."
        )));
    }
    let key = sample.to_string();
    let mut records = Vec::new();
    for (id, stored) in open
        .model
        .tree(&key)
        .into_iter()
        .flat_map(|def| def.populations())
    {
        let Some(bytes) = open.file.get(AUTO_GATE_KIND, &population_key(&key, id))? else {
            continue;
        };
        // A record this FlowGo cannot read says nothing here; math.gate says
        // that it is damaged.
        if let Ok(record) = serde_json::from_slice::<AutoRecord>(&bytes) {
            records.push((id, stored, record));
        }
    }
    Ok(records)
}

impl Session {
    /// The automatic gates of a sample that were marked as worth a look.
    pub fn auto_marks(&self, sample: u64) -> Result<Vec<AutoMark>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let mut marks = Vec::new();
        for (id, stored, record) in auto_records(open, sample)? {
            if let Some(reason) = record.fit.as_ref().and_then(|fit| fit.review.clone()) {
                marks.push(AutoMark {
                    population: id.0,
                    gate: stored.name.clone(),
                    reason,
                    changed: !record.still(stored),
                });
            }
        }
        Ok(marks)
    }

    /// What was said of whole cell lines when their live gates were placed,
    /// for the samples whose gate is as it was placed.
    pub fn live_notes(&self, arguments: &LiveNotesArgs) -> Result<Vec<LiveNote>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let samples: Vec<u64> = match &arguments.samples {
            Some(samples) => samples.clone(),
            None => open.samples.keys().copied().collect(),
        };
        let mut notes: Vec<LiveNote> = Vec::new();
        for sample in samples {
            for (_, stored, record) in auto_records(open, sample)? {
                let Some(note) = record.fit.as_ref().and_then(|fit| fit.line_note.as_ref()) else {
                    continue;
                };
                if !record.still(stored) {
                    continue;
                }
                match notes.iter_mut().find(|held| held.note == *note) {
                    Some(held) => held.samples.push(sample),
                    None => notes.push(LiveNote {
                        note: note.clone(),
                        samples: vec![sample],
                    }),
                }
            }
        }
        Ok(notes)
    }

    /// The populations of a sample that hold the cells brighter than a
    /// control.
    pub(crate) fn positive_gates(&self, sample: &Sampled) -> Result<BTreeSet<u64>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let mut found = BTreeSet::new();
        for (id, _) in sample.def.iter().flat_map(|def| def.populations()) {
            if is_positive(&open.file, &sample.key, id)? {
                found.insert(id.0);
            }
        }
        Ok(found)
    }

    /// The populations of a sample that automatic gates made, but for those
    /// that only ask how many cells are positive.
    pub(crate) fn automatic(&self, sample: &Sampled) -> Result<BTreeSet<PopulationId>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let mut found = BTreeSet::new();
        for (id, _) in sample.def.iter().flat_map(|def| def.populations()) {
            if is_auto(&open.file, &sample.key, id)? && !is_positive(&open.file, &sample.key, id)? {
                found.insert(id);
            }
        }
        Ok(found)
    }

    /// The math of the percentile a gate on positive cells begins at. Of
    /// pooled samples there is none, nor when cells were left out: no
    /// statistic of FlowGo's is of several samples or of such a part.
    fn percentile_of_control(&self, record: &AutoRecord) -> Option<Open> {
        let AutoRule::Positive {
            wells,
            percentile,
            left_out,
            ..
        } = &record.rule
        else {
            return None;
        };
        if left_out.any() {
            return None;
        }
        let [well] = &wells[..] else { return None };
        // The sample may be gone, or have another matrix now.
        let position = self.sampled(well.sample).ok()?.position(&record.x)?;
        Some(Open {
            command: "math.stat",
            args: json!({
                "sample": well.sample, "population": well.population, "stat": "percentile",
                "parameter": position, "percentile": percentile,
            }),
        })
    }

    /// Why a gate is where it is, when an automatic rule placed it or it is
    /// a copy: the rule, the settings, what it was fitted to, where the copy
    /// came from and what it keeps now.
    pub fn gate_math(&self, arguments: &GateMathArgs) -> Result<Math, AppError> {
        let id = PopulationId(arguments.population);
        let (sample, copy, bytes) = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            let sample = Sampled::of(open, arguments.sample)?;
            let key = population_key(&sample.key, id);
            let copy = stored_copy(&open.file, &key)?;
            let rule = match &copy {
                Some(copy) => copy.origin.auto.clone(),
                None => Some(key),
            };
            let bytes = match rule {
                Some(key) => open.file.get(AUTO_GATE_KIND, &key)?,
                None => None,
            };
            (sample, copy, bytes)
        };
        let stored = sample
            .def
            .as_ref()
            .and_then(|def| def.population(id))
            .ok_or_else(|| {
                AppError::not_found(format!("{} has no population {}.", sample.record.name, id.0))
            })?;
        let name = &stored.name;
        if copy.is_none() && bytes.is_none() {
            return Err(AppError::not_found(format!(
                "FlowGo has no record of how {name} was made: it was drawn by hand, came from a FlowJo file, or was made or copied by a version that kept none."
            )));
        }
        let record = bytes
            .map(|bytes| serde_json::from_slice::<AutoRecord>(&bytes))
            .transpose()
            .map_err(|_| {
                AppError::new(
                    "damaged",
                    format!("The record of how {name} was made cannot be read by this FlowGo."),
                )
            })?;

        let mut math = Math {
            title: format!("Why {name} is where it is"),
            place: place(&sample, Some(id)),
            formula: record.as_ref().map_or_else(
                || "The gate is a copy. No rule placed it on this sample".to_owned(),
                AutoRecord::formula,
            ),
            ..Math::default()
        };
        // Whether the gate is still as it was placed, or as it was given.
        let still = match (&copy, &record) {
            (Some(copy), _) => copy.still(stored),
            (None, Some(record)) => record.still(stored),
            (None, None) => true,
        };
        if let Some(copy) = &copy {
            math.copied(copy, still, record.is_some());
        } else if !still {
            math.notes.push(
                "The gate was changed after it was placed. The rule and the values here are those it was placed with.".into(),
            );
        }
        if let Some(record) = &record {
            math.inputs.extend(record.inputs());
            if let Some(open) = self.percentile_of_control(record)
                && let Some(cut) = math.inputs.iter_mut().find(|input| input.name.ends_with(BEGINS))
            {
                cut.open = Some(open);
            }
            if let Some(why) = record.fit.as_ref().and_then(|fit| fit.review.as_ref()) {
                math.notes.push(if copy.is_some() {
                    format!("Marked as worth a look on the sample it was placed on: {why}")
                } else {
                    format!("Marked as worth a look: {why}")
                });
            }
            let on = match &copy {
                Some(copy) => copy
                    .origin
                    .placed_on
                    .as_deref()
                    .unwrap_or("the sample it was placed on"),
                None => "this sample",
            };
            math.notes
                .extend(record.fit.as_ref().and_then(|fit| fit.line_note.clone()));
            math.notes.extend(record.how(on));
            math.notes.extend(record.off_scale_note());
        }

        // What it keeps now, as the count's own math has it.
        match self.evaluate(&sample, &[]) {
            Ok((held, _)) => {
                let before = stored
                    .parent
                    .map_or(Some(sample.record.events), |parent| held.count(parent));
                if let (Some(now), Some(before)) = (held.count(id), before) {
                    math.result = Some(now.to_string());
                    math.inputs.push(MathInput {
                        name: if copy.is_some() {
                            "Events it keeps in this sample now"
                        } else {
                            "Events it keeps now"
                        }
                        .into(),
                        value: Some(now.to_string()),
                        open: Some(Open {
                            command: "math.stat",
                            args: json!({ "sample": sample.id, "population": id.0, "stat": "count" }),
                        }),
                    });
                    // The counts of a copy's rule are those of another sample.
                    let moved = copy.is_none()
                        && record
                            .as_ref()
                            .and_then(|record| record.fit.as_ref())
                            .is_some_and(|fit| (fit.parent_events, fit.inside_events) != (before, now));
                    if still && moved {
                        math.notes.push(
                            "The gate itself has not moved, but it keeps other events than when it was placed: a gate above it, the matrix or an axis was changed since.".into(),
                        );
                    }
                }
            }
            Err(error) => math
                .notes
                .push(format!("What it keeps now cannot be counted. {}", error.message)),
        }
        let marked = copy.is_none()
            && still
            && record
                .as_ref()
                .and_then(|record| record.fit.as_ref())
                .is_some_and(|fit| fit.review.is_some());
        if marked && let Some(effect) = self.gate_effects(sample.id, &[id])?.into_iter().flatten().next() {
            math.changes(sample.id, &effect);
        }
        if let Some(record) = &record {
            math.notes.extend(record.about());
        }
        Ok(math)
    }
}

impl Math {
    /// Says of a marked gate what it changes: see `doubtful`.
    fn changes(&mut self, sample: u64, effect: &GateEffect) {
        let median = format!("Median of {} in {}", effect.stain, effect.inside);
        self.inputs.push(MathInput {
            name: format!("{median} with this gate"),
            value: Some(num(effect.with)),
            open: Some(Open {
                command: "math.stat",
                args: json!({
                    "sample": sample, "population": effect.population, "stat": "median",
                    "parameter": effect.parameter,
                }),
            }),
        });
        self.inputs
            .push(input(format!("{median} without this gate"), num(effect.without)));
        self.notes.push(format!(
            "Leaving the gate out and keeping the others moves the median of {} by {}% of the length of its axis, more than that of any other stain. The marked gates are listed in this order.",
            effect.stain,
            num((effect.moves * 10.0).round() / 10.0)
        ));
    }

    /// Says of a copied gate where it came from, and what that means for the
    /// rule behind it, when there is one.
    fn copied(&mut self, copy: &CopyRecord, still: bool, ruled: bool) {
        let origin = &copy.origin;
        if let Some(from) = &origin.sample {
            self.inputs.push(input("Copied from", from.clone()));
        }
        if let Some(on) = origin.placed_on.as_ref().filter(|_| ruled) {
            self.inputs.push(input("Placed by the rule on", on.clone()));
        }
        self.notes.push(copy.how());
        self.notes.push(
            if !ruled {
                "FlowGo has no record of a rule behind it: it was drawn by hand, came from a FlowJo file, or was made by a version that kept none."
            } else if origin.changed {
                "It was changed after the rule placed it and before it was copied. The rule and the values here are those it was placed with, on the sample it was placed on."
            } else {
                "The rule was fitted to the sample it was placed on, not to this one. Its values here are from there."
            }
            .into(),
        );
        if !still {
            self.notes
                .push("The gate was changed on this sample after it was copied.".into());
        }
    }
}

impl AutoRecord {
    /// What else to know of the rule, whatever sample it is read on.
    fn about(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if let AutoRule::SingleCells {
            doublets: Some(_), ..
        } = self.rule
        {
            notes.push(
                "Two cells that pass the laser together have about twice the area of one and a longer pulse. An event is taken for a doublet when it has more than 1.5 times the usual area and its pulse is more than 1.3 times as long as the usual one and more than 2.5 standard deviations longer.".into(),
            );
        }
        notes.push(if self.is_positive() {
            "A gate counts by the 256 steps of the plot's axis, so the step it begins in is inside and the control itself can keep a little more than its share. The gate does not follow later changes of the control: place the gates again after one.".into()
        } else if matches!(self.rule, AutoRule::Peak { .. }) {
            "The ends lie on the plot's grid of 256 steps. Neighbouring peaks share no event.".into()
        } else if !matches!(self.rule, AutoRule::Live { .. }) {
            "The outline is drawn on the plot's grid of 256 steps and simplified to a few corners, so it follows the density closely, not exactly.".into()
        } else {
            "The gate follows the line on the plot's grid of 256 steps.".into()
        });
        notes.push(format!(
            "The rule is FlowGo's own (version {}) and is not taken from FlowJo.",
            self.version
        ));
        notes
    }
}
