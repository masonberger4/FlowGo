//! Automatic compensation: from control samples to a matrix, with no gates
//! drawn.
//!
//! Give [`analyze`] the single-stain controls of an experiment, with cells
//! or beads, and if there is one the unstained control. It works out
//!
//! 1. which events to trust: the main population on the two scatter
//!    parameters, without the events the caller left out (saturated ones,
//!    when the control was opened with [`Control::open`]);
//! 2. which control is the unstained one: the one that says so
//!    ([`Role::Unstained`]), else one whose name says so ("Unstained",
//!    "Cells only", "Blank"), else the one that is dimmest in every detector;
//! 3. for every other control, the detector its stain is brightest in;
//! 4. its stained events: those brighter in that detector than nearly all
//!    unstained events, and of those the brighter half;
//! 5. the unstained events to compare them with: events of the unstained
//!    control that have the same scatter as the stained ones. Without an
//!    unstained control they are the control's own dim events, and the
//!    control must then show two clearly separate groups.
//!
//! The medians of the two groups in every detector are what
//! [`controls::build_compensation`] and [`controls::build_spectral`] need,
//! so [`Analysis::compensation`] gives the spillover matrix of a
//! conventional instrument and [`Analysis::spectral`] the signatures of a
//! spectral one. Nothing here is hidden: every control comes back as a
//! [`ControlReport`] with its events, its numbers and what is doubtful about
//! it, so that a person can check the choice and overrule it by setting
//! [`Control::role`], [`Control::primary`] or [`Control::events`].
//!
//! ```no_run
//! use flowgo_cache::{CacheConfig, EventCache, MemoryBudget, SourceId};
//! use flowgo_comp::auto::{self, AutoOptions, Channels, Control};
//! use flowgo_comp::controls::BuildOptions;
//! use flowgo_fcs::FcsFile;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let budget = MemoryBudget::default();
//! let cache = EventCache::open("D:/flowgo-cache", CacheConfig::default(), &budget)?;
//! let mut controls = Vec::new();
//! let mut detectors = Vec::new();
//! for path in ["unstained.fcs", "pe.fcs", "aqua.fcs"] {
//!     let file = FcsFile::open(path)?;
//!     let source = SourceId::of(&file)?;
//!     detectors = Channels::of(&file).detectors_of(&file);
//!     controls.push(Control::open(&cache, &file, source, path)?);
//! }
//! let found = auto::analyze(&detectors, &controls, &AutoOptions::default())?;
//! for control in &found.controls {
//!     println!("{}: {}", control.name, control.outcome);
//! }
//! let matrix = found.spectral("From controls", &[], BuildOptions::default())?;
//! # Ok(())
//! # }
//! ```
//!
//! # What it cannot do
//!
//! A control whose stain is hardly brighter than the cells' own glow gives a
//! signature that carries some of that glow, here as in a wizard worked by
//! hand. Such a control is marked [`Notice::Dim`]. The method is the common
//! one, medians of stained and unstained events, and is not promised to
//! equal FlowJo's wizard digit for digit: FlowJo does not publish its own.
//!
//! One detector's values of one control are in memory at a time, as 64-bit
//! floats, beside the two scatter parameters.

use std::fmt;

use flowgo_cache::{Column, EventCache, SourceId};
use flowgo_fcs::{FcsFile, ReadAt};

use crate::autofluor::UnstainedEvents;
use crate::controls::{self, Autofluorescence, BuildOptions, StainControl};
use crate::error::CompError;
use crate::mask::EventMask;
use crate::matrix::SpilloverMatrix;

/// The percentile that stands for the bright end of a control.
const TAIL: f64 = 0.99;
/// The percentile controls are compared at to find the unstained one. Lower
/// than [`TAIL`], because a handful of odd events must not decide it.
const BULK: f64 = 0.95;
/// Unstained events count as matching when their scatter lies between these
/// two quantiles of the stained events' scatter.
const MATCH_BAND: (f64, f64) = (0.1, 0.9);
/// How often the peak detector is looked for again before giving up.
const ROUNDS: usize = 4;
const GATE_ROUNDS: usize = 20;
const GATE_FEWEST: u64 = 10;
/// Fewer stained events than this are reported.
const FEW_STAINED: u64 = 50;
/// A stain closer to the unstained events than this is reported as dim.
const DIM: f64 = 10.0;

/// A detector a matrix can be built over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detector {
    /// The parameter's name, `$PnN`, such as "B5 (575)-A".
    pub name: String,
    /// The stain the instrument says this detector is for, from `$PnS`,
    /// such as "PE". `None` when the file only repeats the detector's name.
    pub fluorochrome: Option<String>,
    /// The light it collects, when the file says so.
    pub light: Option<Light>,
}

/// The light a detector collects, in nanometres.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Light {
    /// The laser's wavelength, from `$PnL`, when that is one.
    pub laser: Option<u16>,
    /// The middle of the detector's band, from `$PnF` such as
    /// "BP/574/16" or else from a name such as "B5 (575)-A".
    pub emission: u16,
}

impl Light {
    /// What `$PnL`, `$PnF` and the parameter's name say. Some instruments
    /// write other things there, such as a power or the place of a filter:
    /// only numbers that can be wavelengths are taken.
    fn of(laser: Option<&str>, filter: Option<&str>, name: &str) -> Option<Light> {
        let numbers = |text: &str| -> Vec<u16> {
            text.split(|c: char| !c.is_ascii_digit())
                .filter_map(|digits| digits.parse().ok())
                .collect()
        };
        let visible = |value: &u16| (350..=900).contains(value);
        let laser = laser.and_then(|text| numbers(text).into_iter().find(|v| (320..=850).contains(v)));
        let banded = filter.and_then(|text| {
            let text = text.trim().to_ascii_uppercase();
            let band = text.starts_with("BP") || text.starts_with(|c: char| c.is_ascii_digit());
            band.then(|| numbers(&text).first().copied().filter(visible))
                .flatten()
        });
        let named = || {
            let (_, rest) = name.split_once('(')?;
            let (inside, _) = rest.split_once(')')?;
            inside.trim().parse().ok().filter(visible)
        };
        Some(Light {
            laser,
            emission: banded.or_else(named)?,
        })
    }
}

impl Detector {
    /// A detector without a stain name.
    pub fn new(name: impl Into<String>) -> Detector {
        Detector {
            name: name.into(),
            fluorochrome: None,
            light: None,
        }
    }
}

/// Which parameters of an FCS file automatic compensation works on, as
/// positions in [`FcsFile::parameters`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Channels {
    /// The fluorescence detectors: every parameter that is not scatter,
    /// time, an imaging or bookkeeping parameter. When the file has area
    /// parameters ("-A"), only those.
    pub detectors: Vec<usize>,
    /// Forward and side scatter, areas when there are areas.
    pub scatter: Option<[usize; 2]>,
    /// The parameter named "Saturated" that the BD FACSDiscover A8 writes:
    /// not zero for an event that went off scale in any channel.
    pub saturated: Option<usize>,
}

const NOT_DETECTORS: [&str; 10] = [
    "time",
    "width",
    "saturated",
    "sorted",
    "row",
    "column",
    "phase",
    "trigger",
    "info",
    "event",
];

fn is_area(name: &str) -> bool {
    name.trim().to_ascii_lowercase().ends_with("-a")
}

fn is_scatter(text: &str) -> bool {
    let low = text.trim().to_ascii_lowercase();
    let numbered = |prefix: &str| {
        low.strip_prefix(prefix)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| c.is_ascii_digit())
    };
    low.starts_with("fsc")
        || low.starts_with("ssc")
        || numbered("fs")
        || numbered("ss")
        || low.contains("scatter")
        || low.contains("lightloss")
}

impl Channels {
    /// The channels of `file`, told from the names and labels of its
    /// parameters.
    pub fn of<S: ReadAt>(file: &FcsFile<S>) -> Channels {
        Channels::from_names(
            file.parameters()
                .iter()
                .map(|p| (p.name.as_str(), p.label.as_deref())),
        )
    }

    /// The channels among parameters given as `$PnN` and `$PnS`, in file
    /// order.
    pub fn from_names<'a>(parameters: impl IntoIterator<Item = (&'a str, Option<&'a str>)>) -> Channels {
        let parameters: Vec<(&str, &str)> = parameters
            .into_iter()
            .map(|(name, label)| (name, label.unwrap_or("")))
            .collect();
        let any_area = parameters.iter().any(|(name, _)| is_area(name));
        let mut channels = Channels::default();
        let (mut forward, mut side) = (None, None);
        for (at, (name, label)) in parameters.iter().enumerate() {
            let low = name.trim().to_ascii_lowercase();
            if low == "saturated" {
                channels.saturated = Some(at);
                continue;
            }
            if is_scatter(name) || is_scatter(label) {
                if any_area && !is_area(name) {
                    continue;
                }
                let both = format!("{name} {label}").to_ascii_lowercase();
                let first = both.trim_start();
                if first.starts_with("fs") || both.contains("forward") {
                    forward = forward.or(Some(at));
                } else if (first.starts_with("ss") || both.contains("side")) && !both.contains("imaging") {
                    side = side.or(Some(at));
                }
                continue;
            }
            let timer = low
                .strip_prefix('t')
                .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()));
            if timer || low.starts_with("img") || NOT_DETECTORS.iter().any(|skip| low.starts_with(skip)) {
                continue;
            }
            if any_area && !is_area(name) {
                continue;
            }
            channels.detectors.push(at);
        }
        channels.scatter = forward.zip(side).map(|(forward, side)| [forward, side]);
        channels
    }

    /// The detectors of `file` that [`Channels::detectors`] points at, with
    /// the stain names the file gives them.
    pub fn detectors_of<S: ReadAt>(&self, file: &FcsFile<S>) -> Vec<Detector> {
        let without_suffix = |text: &str| {
            let text = text.trim();
            let cut = text.len().saturating_sub(2);
            match text.get(cut..) {
                Some(end) if ["-a", "-h", "-w"].contains(&end.to_ascii_lowercase().as_str()) => {
                    text[..cut].to_string()
                }
                _ => text.to_string(),
            }
        };
        self.detectors
            .iter()
            .filter_map(|at| Some((*at, file.parameters().get(*at)?)))
            .map(|(at, parameter)| {
                let fluorochrome = parameter.label.as_deref().map(without_suffix).filter(|stain| {
                    !stain.is_empty() && !stain.eq_ignore_ascii_case(&without_suffix(&parameter.name))
                });
                let said = |suffix| file.parameter_keyword(at, suffix).ok().flatten();
                Detector {
                    name: parameter.name.clone(),
                    fluorochrome,
                    light: Light::of(said("L").as_deref(), said("F").as_deref(), &parameter.name),
                }
            })
            .collect()
    }
}

/// What the caller knows about a control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// Nothing: its name and its events decide.
    #[default]
    Auto,
    /// It is an unstained control.
    Unstained,
    /// It carries a stain, whatever its name says.
    Stain,
}

/// One control sample.
#[derive(Clone, Debug)]
pub struct Control {
    /// The sample's name. It is looked at for words such as "Unstained",
    /// and names the stain when nothing better does.
    pub name: String,
    /// What the caller knows about it.
    pub role: Role,
    /// The name of its stain, such as "PE". `None` takes the stain name of
    /// the detector it peaks in, or else the control's name.
    pub label: Option<String>,
    /// The detector that measures its stain, as a position among the
    /// detectors. `None` finds it.
    pub primary: Option<usize>,
    /// One column per detector, in the order of the detectors given to
    /// [`analyze`].
    pub detectors: Vec<Column>,
    /// Forward and side scatter, when the file has them.
    pub scatter: Option<[Column; 2]>,
    /// The events to use. `None` uses all. This is where saturated events
    /// are left out, and where a gate drawn by hand comes in.
    pub events: Option<EventMask>,
}

impl Control {
    /// A control with the given detector columns and nothing else known.
    pub fn new(name: impl Into<String>, detectors: Vec<Column>) -> Control {
        Control {
            name: name.into(),
            role: Role::Auto,
            label: None,
            primary: None,
            detectors,
            scatter: None,
            events: None,
        }
    }

    /// Opens a control from its FCS file: the detectors and scatter
    /// parameters [`Channels::of`] finds, without the events that are off
    /// scale. An event is off scale when a detector reads its largest
    /// possible value (`$PnR` less one, or more) or when the file's
    /// "Saturated" parameter is not zero.
    pub fn open<S: ReadAt>(
        cache: &EventCache,
        file: &FcsFile<S>,
        source: SourceId,
        name: impl Into<String>,
    ) -> Result<Control, CompError> {
        let channels = Channels::of(file);
        if channels.detectors.is_empty() {
            return Err(CompError::Mismatch(
                "the file has no fluorescence detectors".into(),
            ));
        }
        let mut wanted = channels.detectors.clone();
        wanted.extend(channels.scatter.iter().flatten());
        wanted.extend(channels.saturated);
        let mut columns = cache.columns(file, source, &wanted)?;
        let flag = channels.saturated.and_then(|_| columns.pop());
        let scatter = channels.scatter.and_then(|_| {
            let side = columns.pop();
            let forward = columns.pop();
            forward.zip(side).map(|(forward, side)| [forward, side])
        });
        let mut usable = EventMask::all(file.event_count());
        for (column, at) in columns.iter().zip(&channels.detectors) {
            let range = file.parameters().get(*at).map_or(0.0, |p| p.range);
            if range > 1.0 {
                unselect(&mut usable, column, |value| value >= range - 1.0)?;
            }
        }
        if let Some(flag) = &flag {
            unselect(&mut usable, flag, |value| value != 0.0)?;
        }
        Ok(Control {
            scatter,
            events: Some(usable),
            ..Control::new(name, columns)
        })
    }
}

/// Takes the events of `column` for which `drop` holds out of `mask`.
fn unselect(mask: &mut EventMask, column: &Column, drop: impl Fn(f64) -> bool) -> Result<(), CompError> {
    for window in column.windows() {
        let window = window?;
        let first = window.first_event();
        for (at, value) in window.values().iter().enumerate() {
            if drop(value) {
                mask.set(first + at as u64, false);
            }
        }
    }
    Ok(())
}

/// Where the unstained events of a stained control come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Negative {
    /// From the unstained control when there is one, else from the control
    /// itself.
    #[default]
    Auto,
    /// Always from the control itself: its own dim events.
    Internal,
}

/// Choices in automatic compensation. The defaults are meant to be right
/// for cells and for beads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoOptions {
    /// Keep only the main population on forward and side scatter, which
    /// leaves out debris and clumps. Default true. Has no effect on a
    /// control without scatter parameters.
    pub scatter_gate: bool,
    /// The share of a bell-shaped main population the scatter gate keeps.
    /// Default 0.99.
    pub scatter_coverage: f64,
    /// Compare the stained events with unstained events of the same
    /// scatter, so that large stained cells are not compared with small
    /// unstained ones. Default true.
    pub match_scatter: bool,
    /// Where unstained events come from.
    pub negative: Negative,
    /// An event counts as stained when it is brighter, in the stain's
    /// detector, than this share of the unstained control. Default 0.995.
    pub unstained_quantile: f64,
    /// The share of the stained events that is used, counted from the
    /// brightest. Default 0.5; 1 uses all.
    pub brightest: f64,
    /// The fewest events a control, its stained events and its unstained
    /// events may have. Default 20.
    pub min_events: u64,
    /// The share of a control's events that must be brighter than the
    /// unstained control before it counts as stained. Default 0.02, four
    /// times what chance gives at the default `unstained_quantile`.
    pub min_positive_fraction: f64,
    /// Without an unstained control: how far apart the dim and the bright
    /// events of a control must be, in units of their own spread, to count
    /// as two groups. Default 2.
    pub min_separation: f64,
    /// Look for the unstained control among the events when no role and no
    /// name points at one. Default true.
    pub find_unstained: bool,
    /// How much brighter than the dimmest control, as a fraction, a control
    /// may be in any detector and still be taken for the unstained one.
    /// Default 1.
    pub unstained_tolerance: f64,
}

impl Default for AutoOptions {
    fn default() -> Self {
        AutoOptions {
            scatter_gate: true,
            scatter_coverage: 0.99,
            match_scatter: true,
            negative: Negative::Auto,
            unstained_quantile: 0.995,
            brightest: 0.5,
            min_events: 20,
            min_positive_fraction: 0.02,
            min_separation: 2.0,
            find_unstained: true,
            unstained_tolerance: 1.0,
        }
    }
}

impl AutoOptions {
    fn check(&self) -> Result<(), CompError> {
        let inside = |value: f64| value > 0.0 && value < 1.0;
        let sound = inside(self.scatter_coverage)
            && inside(self.unstained_quantile)
            && self.brightest > 0.0
            && self.brightest <= 1.0
            && (0.0..=1.0).contains(&self.min_positive_fraction)
            && self.min_events >= 1
            && !self.min_separation.is_nan()
            && !self.unstained_tolerance.is_nan();
        if sound {
            Ok(())
        } else {
            Err(CompError::Invalid(
                "an option of automatic compensation is out of range".into(),
            ))
        }
    }
}

/// Why a control could not be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Problem {
    /// It has fewer usable events than [`AutoOptions::min_events`].
    TooFewEvents,
    /// One of its detectors holds no numbers.
    NoValues,
    /// Too few of its events are brighter than the unstained control.
    NotBrighter,
    /// Its events form one group, and there is no unstained control to
    /// compare them with.
    OneGroup,
    /// Its stained events are no brighter than its unstained ones.
    NoSignal,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Problem::TooFewEvents => "too few events",
            Problem::NoValues => "a detector holds no values",
            Problem::NotBrighter => "not brighter than the unstained control",
            Problem::OneGroup => "one group of events only, and no unstained control to compare it with",
            Problem::NoSignal => "the stained events are no brighter than the unstained ones",
        })
    }
}

/// Something about a usable control that a person should know.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Notice {
    /// It was taken for the unstained control because of its events, not
    /// because of its name or role.
    UnstainedByEvents,
    /// Its signature rests on this few stained events.
    FewStained(u64),
    /// The stain is dim: its separation from the unstained events is this
    /// low, and its signature may carry some of the cells' own glow.
    Dim(f64),
    /// Too few unstained events had the scatter of the stained ones, so all
    /// unstained events were used.
    NotMatched,
    /// The detector the stain is brightest in kept changing.
    PeakUnsettled,
}

impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Notice::UnstainedByEvents => f.write_str("taken for the unstained control from its events"),
            Notice::FewStained(count) => write!(f, "only {count} stained events"),
            Notice::Dim(separation) => write!(f, "dim stain (separation {separation:.1})"),
            Notice::NotMatched => f.write_str("unstained events were not matched on scatter"),
            Notice::PeakUnsettled => f.write_str("the peak detector did not settle"),
        }
    }
}

/// What was found for a stained control.
#[derive(Clone, Debug, PartialEq)]
pub struct Stain {
    /// The detector the stain is brightest in.
    pub primary: usize,
    /// Events above this value in that detector count as stained.
    pub threshold: f64,
    /// The stained events that were used: the brighter part of those above
    /// the threshold.
    pub positive: EventMask,
    /// The unstained events they were compared with. They are events of the
    /// control `negative_from`.
    pub negative: EventMask,
    /// The control the unstained events come from, as a position in
    /// [`Analysis::controls`]: the unstained control or this control itself.
    pub negative_from: usize,
    /// Whether the unstained events were chosen for having the scatter of
    /// the stained ones.
    pub matched: bool,
    /// The median of the stained events in every detector.
    pub positive_medians: Vec<f64>,
    /// The median of the unstained events in every detector.
    pub negative_medians: Vec<f64>,
    /// The stain index: how much brighter the stained events are in the
    /// stain's detector, over twice the spread of the unstained ones.
    pub separation: f64,
}

/// What a control turned out to be.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// An unstained control.
    Unstained {
        /// The median of its gated events in every detector: what the
        /// cells or beads look like on their own.
        medians: Vec<f64>,
    },
    /// A single-stain control.
    Stain(Stain),
    /// A control that could not be used.
    Failed(Problem),
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Outcome::Unstained { .. } => f.write_str("unstained"),
            Outcome::Stain(stain) => write!(
                f,
                "stain, {} stained and {} unstained events, separation {:.1}",
                stain.positive.count(),
                stain.negative.count(),
                stain.separation
            ),
            Outcome::Failed(problem) => write!(f, "not usable: {problem}"),
        }
    }
}

/// One control as automatic compensation saw it.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlReport {
    /// The control's name.
    pub name: String,
    /// The name of its stain; for an unstained or unusable control, its own
    /// name.
    pub label: String,
    /// The events that were looked at: those the caller allowed, inside the
    /// scatter gate. For an unstained control this is the clean selection
    /// to learn autofluorescence from.
    pub gated: EventMask,
    /// What the control turned out to be.
    pub outcome: Outcome,
    /// What a person should know about it.
    pub notices: Vec<Notice>,
}

/// The result of [`analyze`].
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    /// The detectors, as given.
    pub detectors: Vec<Detector>,
    /// One report per control, in the order given.
    pub controls: Vec<ControlReport>,
    /// The unstained control the others were compared with, as a position
    /// in `controls`.
    pub unstained: Option<usize>,
}

impl Analysis {
    /// The report of the unstained control the others were compared with.
    pub fn unstained_control(&self) -> Option<&ControlReport> {
        self.unstained.and_then(|at| self.controls.get(at))
    }

    /// The usable stained controls, with their reports.
    pub fn stained(&self) -> impl Iterator<Item = (&ControlReport, &Stain)> {
        self.controls.iter().filter_map(|control| match &control.outcome {
            Outcome::Stain(stain) => Some((control, stain)),
            _ => None,
        })
    }

    /// The usable stained controls in the form the matrix builders take.
    /// When two controls peak in one detector, the first keeps it and the
    /// second is left to take the next brightest.
    pub fn stains(&self) -> Vec<StainControl> {
        let mut taken = vec![false; self.detectors.len()];
        self.stained()
            .map(|(control, stain)| {
                let free = !std::mem::replace(&mut taken[stain.primary], true);
                StainControl {
                    label: control.label.clone(),
                    primary: free.then_some(stain.primary),
                    positive: stain.positive_medians.clone(),
                    negative: stain.negative_medians.clone(),
                }
            })
            .collect()
    }

    fn detector_names(&self) -> Vec<String> {
        self.detectors.iter().map(|d| d.name.clone()).collect()
    }

    /// The spillover matrix of a conventional instrument: one detector per
    /// stained control, see [`controls::build_compensation`]. Refused when
    /// two controls peak in the same detector, because one detector cannot
    /// measure two stains.
    pub fn compensation(&self, name: &str, options: BuildOptions) -> Result<SpilloverMatrix, CompError> {
        let mut owner: Vec<Option<&str>> = vec![None; self.detectors.len()];
        for (control, stain) in self.stained() {
            if let Some(first) = owner[stain.primary].replace(&control.name) {
                return Err(CompError::Invalid(format!(
                    "controls {first:?} and {:?} are both brightest in {}",
                    control.name, self.detectors[stain.primary].name
                )));
            }
        }
        controls::build_compensation(name, &self.detector_names(), &self.stains(), options)
    }

    /// The signatures for spectral unmixing over all detectors, with one
    /// more row per entry of `autofluorescence`, see
    /// [`controls::build_spectral`].
    pub fn spectral(
        &self,
        name: &str,
        autofluorescence: &[Autofluorescence],
        options: BuildOptions,
    ) -> Result<SpilloverMatrix, CompError> {
        controls::build_spectral(
            name,
            &self.detector_names(),
            &self.stains(),
            autofluorescence,
            options,
        )
    }
}

/// Finds the unstained control, each stain's detector and the stained and
/// unstained events of every control. See the [module](self) for the
/// method.
///
/// Every control must hold one column per entry of `detectors`, in that
/// order. A control that cannot be used does not stop the others: it comes
/// back as [`Outcome::Failed`].
pub fn analyze(
    detectors: &[Detector],
    controls: &[Control],
    options: &AutoOptions,
) -> Result<Analysis, CompError> {
    let inputs: Vec<Input<'_>> = controls
        .iter()
        .map(|control| Input {
            name: &control.name,
            role: control.role,
            label: control.label.as_deref(),
            primary: control.primary,
            events: control.events.as_ref(),
            data: control,
        })
        .collect();
    run(detectors, &inputs, options)
}

/// Where the events of a control are read from.
trait Events {
    fn len(&self) -> u64;
    fn detector_count(&self) -> usize;
    /// The values of every event in one detector.
    fn detector(&self, at: usize) -> Result<Vec<f64>, CompError>;
    /// Forward and side scatter of every event.
    fn scatter(&self) -> Result<Option<[Vec<f64>; 2]>, CompError>;
}

pub(crate) fn whole(column: &Column) -> Result<Vec<f64>, CompError> {
    let mut values = Vec::with_capacity(column.len() as usize);
    column.read_into(0..column.len(), &mut values)?;
    Ok(values)
}

impl Events for Control {
    fn len(&self) -> u64 {
        self.detectors.first().map_or(0, Column::len)
    }

    fn detector_count(&self) -> usize {
        self.detectors.len()
    }

    fn detector(&self, at: usize) -> Result<Vec<f64>, CompError> {
        let column = &self.detectors[at];
        if column.len() != self.len() {
            return Err(CompError::Invalid(format!(
                "the columns of control {:?} differ in length",
                self.name
            )));
        }
        whole(column)
    }

    fn scatter(&self) -> Result<Option<[Vec<f64>; 2]>, CompError> {
        match &self.scatter {
            Some([forward, side]) if forward.len() == self.len() && side.len() == self.len() => {
                Ok(Some([whole(forward)?, whole(side)?]))
            }
            Some(_) => Err(CompError::Invalid(format!(
                "the scatter columns of control {:?} differ in length from its detectors",
                self.name
            ))),
            None => Ok(None),
        }
    }
}

struct Input<'a> {
    name: &'a str,
    role: Role,
    label: Option<&'a str>,
    primary: Option<usize>,
    events: Option<&'a EventMask>,
    data: &'a dyn Events,
}

/// The first look at a control: its gate and how bright it is.
struct Stage {
    gated: EventMask,
    /// Per detector, over the gated events. `None` when the control cannot
    /// be used.
    stats: Option<Stats>,
    problem: Option<Problem>,
}

struct Stats {
    tail: Vec<f64>,
    bulk: Vec<f64>,
    mid: Vec<f64>,
}

/// Calls `each` with every selected event, in order.
pub(crate) fn selected(mask: &EventMask, mut each: impl FnMut(usize)) {
    for (at, word) in mask.words().iter().enumerate() {
        let mut bits = *word;
        while bits != 0 {
            each(at * 64 + bits.trailing_zeros() as usize);
            bits &= bits - 1;
        }
    }
}

/// The values of the selected events, in ascending order, without those
/// that are not numbers.
fn sorted_pick(values: &[f64], mask: &EventMask) -> Vec<f64> {
    let mut picked = Vec::with_capacity(mask.count() as usize);
    selected(mask, |event| {
        if !values[event].is_nan() {
            picked.push(values[event]);
        }
    });
    picked.sort_unstable_by(f64::total_cmp);
    picked
}

/// The quantile `p` of values in ascending order, between the two nearest
/// ranks. Not a number when there are no values.
pub(crate) fn quantile(sorted: &[f64], p: f64) -> f64 {
    let Some(last) = sorted.len().checked_sub(1) else {
        return f64::NAN;
    };
    let at = last as f64 * p;
    let low = (at.floor() as usize).min(last);
    let part = at - low as f64;
    let (a, b) = (sorted[low], sorted[(low + 1).min(last)]);
    if part >= 0.5 {
        b - (b - a) * (1.0 - part)
    } else {
        a + (b - a) * part
    }
}

/// The median of values in ascending order.
fn middle(sorted: &[f64]) -> f64 {
    match sorted.len() {
        0 => f64::NAN,
        count if count % 2 == 1 => sorted[count / 2],
        count => (sorted[count / 2 - 1] + sorted[count / 2]) / 2.0,
    }
}

/// The robust standard deviation of values in ascending order: 1.4826 times
/// the median distance from the median.
fn spread(sorted: &[f64]) -> f64 {
    let mid = middle(sorted);
    let mut distances: Vec<f64> = sorted.iter().map(|value| (value - mid).abs()).collect();
    distances.sort_unstable_by(f64::total_cmp);
    1.4826 * middle(&distances)
}

/// The position of the largest value; the first when several are largest.
fn argmax(values: impl Iterator<Item = f64>) -> usize {
    let mut best = (0, f64::NEG_INFINITY);
    for (at, value) in values.enumerate() {
        if value > best.1 {
            best = (at, value);
        }
    }
    best.0
}

/// The main population on two scatter parameters.
///
/// Both are put on a scale that is linear near zero and logarithmic above
/// (the inverse hyperbolic sine, with a tenth of the median as its unit).
/// An ellipse is started at the medians and fitted again and again to the
/// events inside it, until it stops moving. It is drawn where a bell-shaped
/// population would have `coverage` of its events, so debris and clumps
/// fall outside while the population keeps its tails.
fn scatter_gate(x: &[f64], y: &[f64], usable: &EventMask, coverage: f64) -> EventMask {
    let keep = EventMask::from_fn(usable.len(), |event| {
        usable.contains(event) && x[event as usize].is_finite() && y[event as usize].is_finite()
    });
    if keep.count() < GATE_FEWEST {
        return keep;
    }
    let squash = |values: &[f64]| -> Option<Vec<f64>> {
        let inside = sorted_pick(values, &keep);
        let unit = middle(&inside).abs().max(spread(&inside)) / 10.0;
        (unit > 0.0 && unit.is_finite()).then(|| values.iter().map(|value| (value / unit).asinh()).collect())
    };
    let (Some(tx), Some(ty)) = (squash(x), squash(y)) else {
        return keep;
    };
    let cut = -2.0 * (1.0 - coverage).ln();
    // A bell cut off at the ellipse is narrower than the whole bell by this
    // factor, which the fit has to undo or the ellipse would keep shrinking.
    let factor = 1.0 - (cut / 2.0) * (1.0 - coverage) / coverage;
    let (sx, sy) = (sorted_pick(&tx, &keep), sorted_pick(&ty, &keep));
    let (mut cx, mut cy) = (middle(&sx), middle(&sy));
    let (wx, wy) = (spread(&sx), spread(&sy));
    if wx.is_nan() || wy.is_nan() || wx <= 0.0 || wy <= 0.0 {
        return keep;
    }
    let (mut a, mut b, mut c) = (wx * wx, 0.0, wy * wy);
    let mut inside: Option<EventMask> = None;
    for _ in 0..GATE_ROUNDS {
        let det = a * c - b * b;
        if det.is_nan() || det <= 0.0 {
            break;
        }
        let now = EventMask::from_fn(keep.len(), |event| {
            let (dx, dy) = (tx[event as usize] - cx, ty[event as usize] - cy);
            keep.contains(event) && (c * dx * dx - 2.0 * b * dx * dy + a * dy * dy) / det <= cut
        });
        let count = now.count();
        if count < GATE_FEWEST || inside.as_ref() == Some(&now) {
            break;
        }
        let (mut sum_x, mut sum_y) = (0.0, 0.0);
        selected(&now, |event| {
            sum_x += tx[event];
            sum_y += ty[event];
        });
        (cx, cy) = (sum_x / count as f64, sum_y / count as f64);
        let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
        selected(&now, |event| {
            let (dx, dy) = (tx[event] - cx, ty[event] - cy);
            xx += dx * dx;
            xy += dx * dy;
            yy += dy * dy;
        });
        (a, b, c) = (
            xx / count as f64 / factor,
            xy / count as f64 / factor,
            yy / count as f64 / factor,
        );
        inside = Some(now);
    }
    inside.unwrap_or(keep)
}

/// The most events of a sample that [`cells_of`] reads.
const LOOKED_AT: u64 = 20_000;
/// The pieces it reads them in, spread evenly over the file.
const PIECES: u64 = 20;
/// The most cells it keeps.
const CELLS: usize = 5_000;

/// Cells of a sample, for a look at its light: events from all over the
/// file, without those off scale and those outside the main population on
/// scatter, as [`analyze`] leaves them out of a control. Of a large file
/// only a part is read.
///
/// `detectors` names the detectors whose values are wanted.
pub fn cells_of<S: ReadAt>(file: &FcsFile<S>, detectors: &[String]) -> Result<UnstainedEvents, CompError> {
    let channels = Channels::of(file);
    let position = |name: &String| {
        file.parameters()
            .iter()
            .position(|p| p.name == *name)
            .ok_or_else(|| CompError::Mismatch(format!("the file has no detector {name:?}")))
    };
    let mut wanted: Vec<usize> = detectors.iter().map(position).collect::<Result<_, _>>()?;
    wanted.extend(channels.scatter.iter().flatten());
    wanted.extend(channels.saturated);

    let total = file.event_count();
    let pieces = if total <= LOOKED_AT { 1 } else { PIECES };
    let length = total.min(LOOKED_AT) / pieces;
    let mut columns: Vec<Vec<f64>> = vec![Vec::new(); wanted.len()];
    for piece in 0..pieces {
        let start = total / pieces * piece;
        let mut reader = file.events_in(start..start + length, length.max(1) as usize)?;
        while let Some(block) = reader.next_block()? {
            for (column, at) in columns.iter_mut().zip(&wanted) {
                block.column(*at, column)?;
            }
        }
    }

    let flag = channels.saturated.and_then(|_| columns.pop());
    let scatter = channels.scatter.and_then(|_| {
        let side = columns.pop();
        columns.pop().zip(side)
    });
    let ranges: Vec<f64> = wanted[..columns.len()]
        .iter()
        .map(|at| file.parameters().get(*at).map_or(0.0, |p| p.range))
        .collect();
    let read = columns.first().map_or(0, Vec::len);
    let usable = EventMask::from_fn(read as u64, |event| {
        let event = event as usize;
        flag.as_ref().is_none_or(|flag| flag[event] == 0.0)
            && columns
                .iter()
                .zip(&ranges)
                .all(|(column, range)| *range <= 1.0 || column[event] < range - 1.0)
    });
    let kept = match &scatter {
        Some((forward, side)) => {
            scatter_gate(forward, side, &usable, AutoOptions::default().scatter_coverage)
        }
        None => usable,
    };
    let cells: Vec<Vec<f64>> = columns
        .iter()
        .map(|column| {
            let mut cells = Vec::with_capacity(kept.count() as usize);
            selected(&kept, |event| cells.push(column[event]));
            cells
        })
        .collect();
    let mut events = UnstainedEvents::new(detectors)?.with_limit(CELLS);
    events.push(&cells.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())?;
    Ok(events)
}

/// Whether a control's name says that it is unstained.
pub fn named_unstained(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    let words: Vec<&str> = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let spaced = words.join(" ");
    words.iter().any(|word| {
        ["unstain", "nostain", "blank", "autofluor"]
            .iter()
            .any(|start| word.starts_with(start))
            || ["unst", "uns"].contains(word)
    }) || ["no stain", "cells only", "beads only", "negative control"]
        .iter()
        .any(|phrase| spaced.contains(phrase))
}

/// How far apart two groups of values in ascending order are, in units of
/// their own spread, on a scale that is linear near the low group and
/// logarithmic above. A single population cut in two comes out near 1.
fn group_separation(low: &[f64], high: &[f64]) -> f64 {
    let unit = middle(low).abs().max(spread(low)).max(1e-300);
    let squash = |values: &[f64]| -> Vec<f64> { values.iter().map(|value| (value / unit).asinh()).collect() };
    let (low, high) = (squash(low), squash(high));
    let width = spread(&low) + spread(&high);
    let gap = middle(&high) - middle(&low);
    if width > 0.0 { gap / width } else { f64::INFINITY }
}

/// The median of the selected events in every detector.
fn medians_of(data: &dyn Events, mask: &EventMask) -> Result<Vec<f64>, CompError> {
    (0..data.detector_count())
        .map(|at| Ok(middle(&sorted_pick(&data.detector(at)?, mask))))
        .collect()
}

fn first_look(input: &Input<'_>, options: &AutoOptions) -> Result<Stage, CompError> {
    let usable = match input.events {
        Some(events) => events.clone(),
        None => EventMask::all(input.data.len()),
    };
    let gated = match input.data.scatter()? {
        Some([forward, side]) if options.scatter_gate => {
            scatter_gate(&forward, &side, &usable, options.scatter_coverage)
        }
        _ => usable,
    };
    let failed = |gated, problem| Stage {
        gated,
        stats: None,
        problem: Some(problem),
    };
    if gated.count() < options.min_events {
        return Ok(failed(gated, Problem::TooFewEvents));
    }
    let detectors = input.data.detector_count();
    let mut stats = Stats {
        tail: Vec::with_capacity(detectors),
        bulk: Vec::with_capacity(detectors),
        mid: Vec::with_capacity(detectors),
    };
    for at in 0..detectors {
        let values = sorted_pick(&input.data.detector(at)?, &gated);
        if values.is_empty() {
            return Ok(failed(gated, Problem::NoValues));
        }
        stats.tail.push(quantile(&values, TAIL));
        stats.bulk.push(quantile(&values, BULK));
        stats.mid.push(middle(&values));
    }
    Ok(Stage {
        gated,
        stats: Some(stats),
        problem: None,
    })
}

/// The control that is dimmest in every detector, when one clearly is.
fn unstained_by_events(inputs: &[Input<'_>], stages: &[Stage], options: &AutoOptions) -> Option<usize> {
    let live: Vec<(usize, &Stats)> = stages
        .iter()
        .enumerate()
        .filter_map(|(at, stage)| stage.stats.as_ref().map(|stats| (at, stats)))
        .collect();
    if live.len() < 2 {
        return None;
    }
    let detectors = live.first().map_or(0, |(_, stats)| stats.bulk.len());
    let lowest: Vec<f64> = (0..detectors)
        .map(|j| {
            live.iter()
                .map(|(_, stats)| stats.bulk[j])
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    let mut scores: Vec<(f64, usize)> = live
        .iter()
        .filter(|(at, _)| inputs[*at].role == Role::Auto)
        .map(|(at, stats)| {
            let score = (0..detectors)
                .map(|j| (stats.bulk[j] - lowest[j]) / lowest[j].abs().max(1e-300))
                .fold(f64::NEG_INFINITY, f64::max);
            (score, *at)
        })
        .collect();
    scores.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let (best, at) = *scores.first()?;
    let clear = scores
        .get(1)
        .is_none_or(|(second, _)| *second >= 2.0 * best.max(0.1));
    (best <= options.unstained_tolerance && clear).then_some(at)
}

/// Finds the stain of control `at`: its detector, its stained events and
/// the unstained events to compare them with.
fn find_stain(
    at: usize,
    inputs: &[Input<'_>],
    stages: &[Stage],
    universal: Option<usize>,
    reference_scatter: Option<&[Vec<f64>; 2]>,
    options: &AutoOptions,
    notices: &mut Vec<Notice>,
) -> Result<Result<Stain, Problem>, CompError> {
    let me = &inputs[at];
    let gated = &stages[at].gated;
    let Some(stats) = &stages[at].stats else {
        return Ok(Err(Problem::TooFewEvents));
    };
    let detectors = me.data.detector_count();
    let len = me.data.len();
    let source_at = universal.unwrap_or(at);
    let source = &inputs[source_at];
    let own_scatter = if options.match_scatter {
        me.data.scatter()?
    } else {
        None
    };
    let source_scatter = match universal {
        Some(_) => reference_scatter,
        None => own_scatter.as_ref(),
    };
    let mut primary = me.primary.unwrap_or_else(|| {
        let base = universal
            .and_then(|u| stages[u].stats.as_ref())
            .map_or(&stats.mid, |unstained| &unstained.tail);
        argmax((0..detectors).map(|j| stats.tail[j] - base[j]))
    });
    let mut last: Option<Stain> = None;
    let mut settled = false;
    for _ in 0..ROUNDS {
        let values = me.data.detector(primary)?;
        let (threshold, pool) = match universal {
            Some(u) => {
                let reference = sorted_pick(&source.data.detector(primary)?, &stages[u].gated);
                (
                    quantile(&reference, options.unstained_quantile),
                    stages[u].gated.clone(),
                )
            }
            None => {
                let Some(threshold) = controls::threshold_between_groups(&sorted_pick(&values, gated)) else {
                    return Ok(Err(Problem::OneGroup));
                };
                let dim = EventMask::from_fn(len, |event| {
                    gated.contains(event) && values[event as usize] <= threshold
                });
                (threshold, dim)
            }
        };
        let positives = EventMask::from_fn(len, |event| {
            gated.contains(event) && values[event as usize] > threshold
        });
        let found = positives.count();
        if universal.is_some() {
            let needed =
                (options.min_events as f64).max(options.min_positive_fraction * gated.count() as f64);
            if (found as f64) < needed {
                return Ok(Err(Problem::NotBrighter));
            }
        } else {
            if found < options.min_events || pool.count() < options.min_events {
                return Ok(Err(Problem::OneGroup));
            }
            let apart = group_separation(&sorted_pick(&values, &pool), &sorted_pick(&values, &positives));
            if apart < options.min_separation {
                return Ok(Err(Problem::OneGroup));
            }
        }
        let bright = if options.brightest < 1.0 && found >= 2 * options.min_events {
            let cut = quantile(&sorted_pick(&values, &positives), 1.0 - options.brightest);
            EventMask::from_fn(len, |event| {
                positives.contains(event) && values[event as usize] >= cut
            })
        } else {
            positives
        };
        let (negatives, matched) = match (&own_scatter, source_scatter) {
            (Some(mine), Some(theirs)) => {
                let band = |values: &[f64]| {
                    let stained = sorted_pick(values, &bright);
                    (quantile(&stained, MATCH_BAND.0), quantile(&stained, MATCH_BAND.1))
                };
                let (x, y) = (band(&mine[0]), band(&mine[1]));
                let near = EventMask::from_fn(pool.len(), |event| {
                    let (forward, side) = (theirs[0][event as usize], theirs[1][event as usize]);
                    pool.contains(event) && forward >= x.0 && forward <= x.1 && side >= y.0 && side <= y.1
                });
                if near.count() >= 2 * options.min_events {
                    (near, true)
                } else {
                    (pool, false)
                }
            }
            _ => (pool, false),
        };
        let positive = medians_of(me.data, &bright)?;
        let negative = medians_of(source.data, &negatives)?;
        if positive.iter().chain(&negative).any(|value| value.is_nan()) {
            return Ok(Err(Problem::NoValues));
        }
        let peak = argmax((0..detectors).map(|j| positive[j] - negative[j]));
        let done = me.primary.is_some() || peak == primary;
        last = Some(Stain {
            primary,
            threshold,
            positive: bright,
            negative: negatives,
            negative_from: source_at,
            matched,
            positive_medians: positive,
            negative_medians: negative,
            separation: 0.0,
        });
        if done {
            settled = true;
            break;
        }
        primary = peak;
    }
    let Some(mut stain) = last else {
        return Ok(Err(Problem::NoSignal));
    };
    let own = stain.positive_medians[stain.primary] - stain.negative_medians[stain.primary];
    if own <= 0.0 {
        return Ok(Err(Problem::NoSignal));
    }
    let width = spread(&sorted_pick(
        &source.data.detector(stain.primary)?,
        &stain.negative,
    ));
    stain.separation = if width > 0.0 {
        own / (2.0 * width)
    } else {
        f64::INFINITY
    };
    if !settled {
        notices.push(Notice::PeakUnsettled);
    }
    if stain.positive.count() < FEW_STAINED {
        notices.push(Notice::FewStained(stain.positive.count()));
    }
    if stain.separation < DIM {
        notices.push(Notice::Dim(stain.separation));
    }
    if own_scatter.is_some() && source_scatter.is_some() && !stain.matched {
        notices.push(Notice::NotMatched);
    }
    Ok(Ok(stain))
}

/// The name of a control without the ending of its file.
fn plain_name(name: &str) -> String {
    let name = name.trim();
    let cut = name.len().saturating_sub(4);
    match name.get(cut..) {
        Some(end) if end.eq_ignore_ascii_case(".fcs") => name[..cut].to_string(),
        _ => name.to_string(),
    }
}

fn run(detectors: &[Detector], inputs: &[Input<'_>], options: &AutoOptions) -> Result<Analysis, CompError> {
    options.check()?;
    if detectors.is_empty() || inputs.is_empty() {
        return Err(CompError::Invalid(
            "automatic compensation needs at least one detector and one control".into(),
        ));
    }
    for input in inputs {
        if input.data.detector_count() != detectors.len() {
            return Err(CompError::Mismatch(format!(
                "control {:?} has {} detector columns for {} detectors",
                input.name,
                input.data.detector_count(),
                detectors.len()
            )));
        }
        if input
            .events
            .is_some_and(|events| events.len() != input.data.len())
        {
            return Err(CompError::Invalid(format!(
                "the selection of control {:?} does not cover its events",
                input.name
            )));
        }
        if input.primary.is_some_and(|primary| primary >= detectors.len()) {
            return Err(CompError::Invalid(format!(
                "control {:?} names a detector that does not exist",
                input.name
            )));
        }
    }
    let stages = inputs
        .iter()
        .map(|input| first_look(input, options))
        .collect::<Result<Vec<Stage>, CompError>>()?;

    let live = |at: &usize| stages[*at].stats.is_some();
    let mut unstained: Vec<bool> = (0..inputs.len())
        .map(|at| {
            live(&at)
                && match inputs[at].role {
                    Role::Unstained => true,
                    Role::Auto => named_unstained(inputs[at].name),
                    Role::Stain => false,
                }
        })
        .collect();
    let mut reference = (0..inputs.len())
        .find(|at| live(at) && inputs[*at].role == Role::Unstained)
        .or_else(|| (0..inputs.len()).find(|at| unstained[*at]));
    let mut by_events = false;
    if reference.is_none() && options.find_unstained {
        reference = unstained_by_events(inputs, &stages, options);
        if let Some(found) = reference {
            unstained[found] = true;
            by_events = true;
        }
    }

    let universal = reference.filter(|_| options.negative != Negative::Internal);
    let reference_scatter = match universal {
        Some(u) if options.match_scatter => inputs[u].data.scatter()?,
        _ => None,
    };
    let mut outcomes = Vec::with_capacity(inputs.len());
    for (at, input) in inputs.iter().enumerate() {
        let mut notices = Vec::new();
        let outcome = if let Some(problem) = stages[at].problem {
            Outcome::Failed(problem)
        } else if unstained[at] {
            if by_events {
                notices.push(Notice::UnstainedByEvents);
            }
            Outcome::Unstained {
                medians: medians_of(input.data, &stages[at].gated)?,
            }
        } else {
            let found = find_stain(
                at,
                inputs,
                &stages,
                universal,
                reference_scatter.as_ref(),
                options,
                &mut notices,
            )?;
            match found {
                Ok(stain) => Outcome::Stain(stain),
                Err(problem) => Outcome::Failed(problem),
            }
        };
        outcomes.push((outcome, notices));
    }
    let controls = inputs
        .iter()
        .zip(stages)
        .zip(outcomes)
        .map(|((input, stage), (outcome, notices))| {
            let from_detector = match &outcome {
                Outcome::Stain(stain) => detectors[stain.primary].fluorochrome.clone(),
                _ => None,
            };
            ControlReport {
                name: input.name.to_string(),
                label: input
                    .label
                    .map(str::to_string)
                    .or(from_detector)
                    .unwrap_or_else(|| plain_name(input.name)),
                gated: stage.gated,
                outcome,
                notices,
            }
        })
        .collect();
    Ok(Analysis {
        detectors: detectors.to_vec(),
        controls,
        unstained: reference,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A control held in memory.
    struct Memory {
        detectors: Vec<Vec<f64>>,
        scatter: Option<[Vec<f64>; 2]>,
    }

    impl Events for Memory {
        fn len(&self) -> u64 {
            self.detectors[0].len() as u64
        }

        fn detector_count(&self) -> usize {
            self.detectors.len()
        }

        fn detector(&self, at: usize) -> Result<Vec<f64>, CompError> {
            Ok(self.detectors[at].clone())
        }

        fn scatter(&self) -> Result<Option<[Vec<f64>; 2]>, CompError> {
            Ok(self.scatter.clone())
        }
    }

    /// Repeatable random numbers.
    struct Rng(u64);

    impl Rng {
        fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            (((z ^ (z >> 31)) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }

        fn normal(&mut self) -> f64 {
            (-2.0 * self.unit().ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
        }
    }

    /// A made-up control: cells that glow with the spectrum `glow`, a share
    /// of them carrying a stain with the signature given, and a tenth of
    /// the events small dim debris.
    fn sample(seed: u64, events: usize, glow: &[f64], stain: Option<(&[f64], f64)>) -> Memory {
        let mut rng = Rng(seed);
        let mut detectors = vec![Vec::with_capacity(events); glow.len()];
        let (mut forward, mut side) = (Vec::new(), Vec::new());
        for _ in 0..events {
            let debris = rng.unit() < 0.1;
            let (size, grain, dim) = if debris {
                (
                    4_000.0 + 1_200.0 * rng.normal(),
                    2_500.0 + 800.0 * rng.normal(),
                    0.15,
                )
            } else {
                (
                    50_000.0 + 6_000.0 * rng.normal(),
                    30_000.0 + 4_500.0 * rng.normal(),
                    1.0,
                )
            };
            forward.push(size);
            side.push(grain);
            let own = dim * (300.0f64.ln() + 0.35 * rng.normal()).exp();
            let amount = match stain {
                Some((_, share)) if !debris && rng.unit() < share => 30_000.0 * (0.4 * rng.normal()).exp(),
                _ => 0.0,
            };
            for (j, column) in detectors.iter_mut().enumerate() {
                let clean = own * glow[j] + amount * stain.map_or(0.0, |(signature, _)| signature[j]);
                column.push(clean + (10.0 + 0.02 * clean) * rng.normal());
            }
        }
        Memory {
            detectors,
            scatter: Some([forward, side]),
        }
    }

    fn input<'a>(name: &'a str, data: &'a Memory) -> Input<'a> {
        Input {
            name,
            role: Role::Auto,
            label: None,
            primary: None,
            events: None,
            data,
        }
    }

    fn detectors(names: &[&str]) -> Vec<Detector> {
        names.iter().map(|name| Detector::new(*name)).collect()
    }

    #[test]
    fn the_light_of_a_detector_is_read_from_the_file() {
        let of = |laser, filter, name| Light::of(laser, filter, name).map(|l| (l.laser, l.emission));
        let a8 = of(Some("488"), Some("BP/574/16/BP/600/68"), "B5 (575)-A");
        assert_eq!(a8, Some((Some(488), 574)));
        assert_eq!(of(None, None, "B5 (575)-A"), Some((None, 575)));
        assert_eq!(of(Some("405"), Some("525/50"), "V2-A"), Some((Some(405), 525)));
        // Some instruments write a power and the place of a filter there.
        assert_eq!(of(Some("50"), Some("C07B"), "FL12-A"), None);
        assert_eq!(of(None, None, "PE (2)-A"), None);
    }

    fn stain_of(control: &ControlReport) -> &Stain {
        match &control.outcome {
            Outcome::Stain(stain) => stain,
            other => panic!("{} is {other}", control.name),
        }
    }

    fn assert_close(got: &[f64], want: &[f64], within: f64) {
        assert_eq!(got.len(), want.len());
        for (got, want) in got.iter().zip(want) {
            assert!((got - want).abs() <= within, "{got} against {want}");
        }
    }

    const GLOW: [f64; 6] = [1.0, 0.8, 0.5, 0.6, 0.3, 0.2];
    const DYE_A: [f64; 6] = [1.0, 0.45, 0.1, 0.02, 0.0, 0.0];
    const DYE_B: [f64; 6] = [0.0, 0.05, 0.3, 1.0, 0.5, 0.1];
    const SIX: [&str; 6] = ["V1-A", "V2-A", "B1-A", "B2-A", "B3-A", "R1-A"];
    const EVENTS: usize = 20_000;

    #[test]
    fn the_unstained_control_and_every_stain_are_found_from_the_events() {
        let first = sample(1, EVENTS, &GLOW, Some((&DYE_A, 0.4)));
        let second = sample(2, EVENTS, &GLOW, None);
        let third = sample(3, EVENTS, &GLOW, Some((&DYE_B, 0.4)));
        let inputs = [
            input("first", &first),
            input("second", &second),
            input("third", &third),
        ];
        let found = run(&detectors(&SIX), &inputs, &AutoOptions::default()).unwrap();

        assert_eq!(found.unstained, Some(1));
        assert!(matches!(found.controls[1].outcome, Outcome::Unstained { .. }));
        assert_eq!(found.controls[1].notices, [Notice::UnstainedByEvents]);
        let (a, b) = (stain_of(&found.controls[0]), stain_of(&found.controls[2]));
        assert_eq!((a.primary, b.primary), (0, 3));
        assert_eq!((a.negative_from, b.negative_from), (1, 1));
        assert!(a.matched && b.matched);
        assert!(a.separation > 50.0);
        assert!(found.controls[0].notices.is_empty());
        // Of the cells that took up the stain, the brighter half is used.
        let stained = 0.9 * 0.4 * EVENTS as f64;
        let used = a.positive.count() as f64;
        assert!(used > 0.4 * stained && used < 0.6 * stained, "{used}");

        // The scatter gate keeps the cells and drops the debris.
        let gated = &found.controls[1].gated;
        let kept = gated.count() as f64 / EVENTS as f64;
        assert!(kept > 0.85 && kept < 0.91, "{kept}");
        selected(gated, |event| {
            assert!(second.scatter.as_ref().unwrap()[0][event] > 20_000.0)
        });

        let matrix = found.spectral("made", &[], BuildOptions::default()).unwrap();
        assert!(matrix.spectral);
        assert_eq!(matrix.outputs()[0].detector, "V1-A");
        assert_eq!(matrix.outputs()[1].detector, "B2-A");
        assert_eq!(matrix.outputs()[0].label.as_deref(), Some("first"));
        assert_close(matrix.row(0).unwrap(), &DYE_A, 0.02);
        assert_close(matrix.row(1).unwrap(), &DYE_B, 0.02);
    }

    #[test]
    fn a_spillover_matrix_comes_out_of_named_controls() {
        let glow = [1.0, 0.7, 0.3];
        let truth = [[1.0, 0.2, 0.01], [0.05, 1.0, 0.1], [0.0, 0.02, 1.0]];
        let unstained = sample(10, EVENTS, &glow, None);
        let stained: Vec<Memory> = truth
            .iter()
            .enumerate()
            .map(|(at, dye)| sample(11 + at as u64, EVENTS, &glow, Some((dye, 0.3))))
            .collect();
        let inputs = [
            input("comp APC.fcs", &stained[2]),
            input("Unstained cells.fcs", &unstained),
            input("comp FITC.fcs", &stained[0]),
            input("comp PE.fcs", &stained[1]),
        ];
        let mut panel = detectors(&["FL1-A", "FL2-A", "FL4-A"]);
        panel[0].fluorochrome = Some("FITC".into());
        panel[1].fluorochrome = Some("PE".into());
        let found = run(&panel, &inputs, &AutoOptions::default()).unwrap();

        let unstained = found.unstained_control().unwrap();
        assert_eq!(unstained.name, "Unstained cells.fcs");
        assert!(unstained.notices.is_empty());
        let Outcome::Unstained { medians } = &unstained.outcome else {
            panic!("not unstained");
        };
        for (median, glow) in medians.iter().zip(glow) {
            assert!((median / (300.0 * glow) - 1.0).abs() < 0.1, "{median}");
        }
        // A stain is named after its detector's stain, or else its control.
        let labels: Vec<&str> = found.controls.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["comp APC", "Unstained cells", "FITC", "PE"]);

        let matrix = found.compensation("made", BuildOptions::default()).unwrap();
        assert!(!matrix.spectral);
        assert_eq!(matrix.detectors(), ["FL4-A", "FL1-A", "FL2-A"]);
        assert_close(matrix.row(0).unwrap(), &[1.0, 0.0, 0.02], 0.015);
        assert_close(matrix.row(1).unwrap(), &[0.01, 1.0, 0.2], 0.015);
        assert_close(matrix.row(2).unwrap(), &[0.1, 0.05, 1.0], 0.015);
    }

    #[test]
    fn without_an_unstained_control_a_control_uses_its_own_dim_events() {
        let glow = [1.0, 0.7];
        let (a, b) = ([1.0, 0.15], [0.08, 1.0]);
        let first = sample(20, EVENTS, &glow, Some((&a, 0.5)));
        let second = sample(21, EVENTS, &glow, Some((&b, 0.5)));
        let inputs = [input("one", &first), input("two", &second)];
        let found = run(&detectors(&["X-A", "Y-A"]), &inputs, &AutoOptions::default()).unwrap();
        assert_eq!(found.unstained, None);
        let (one, two) = (stain_of(&found.controls[0]), stain_of(&found.controls[1]));
        assert_eq!((one.primary, two.primary), (0, 1));
        assert_eq!((one.negative_from, two.negative_from), (0, 1));
        let matrix = found.compensation("made", BuildOptions::default()).unwrap();
        assert_close(matrix.values(), &[1.0, 0.15, 0.08, 1.0], 0.02);

        // The same holds when an unstained control is there but the caller
        // asks for each control's own dim events.
        let blank = sample(22, EVENTS, &glow, None);
        let inputs = [
            input("one", &first),
            input("two", &second),
            input("blank", &blank),
        ];
        let options = AutoOptions {
            negative: Negative::Internal,
            ..AutoOptions::default()
        };
        let found = run(&detectors(&["X-A", "Y-A"]), &inputs, &options).unwrap();
        assert_eq!(found.unstained, Some(2));
        assert_eq!(stain_of(&found.controls[0]).negative_from, 0);
    }

    #[test]
    fn a_control_with_one_group_of_events_is_refused_without_an_unstained_control() {
        let all_stained = sample(30, EVENTS, &GLOW, Some((&DYE_A, 1.0)));
        let none_stained = sample(31, EVENTS, &GLOW, None);
        for data in [&all_stained, &none_stained] {
            let found = run(&detectors(&SIX), &[input("alone", data)], &AutoOptions::default()).unwrap();
            assert_eq!(found.controls[0].outcome, Outcome::Failed(Problem::OneGroup));
            assert!(found.stains().is_empty());
            assert!(found.compensation("made", BuildOptions::default()).is_err());
        }
        // With an unstained control beside it, the fully stained one is fine.
        let inputs = [input("all", &all_stained), input("unstained", &none_stained)];
        let found = run(&detectors(&SIX), &inputs, &AutoOptions::default()).unwrap();
        let stain = stain_of(&found.controls[0]);
        assert_eq!(stain.primary, 0);
        let signal: Vec<f64> = (0..6)
            .map(|j| (stain.positive_medians[j] - stain.negative_medians[j]) / 30_000.0)
            .collect();
        assert!(signal[0] > 1.0);
        assert_close(
            &signal.iter().map(|s| s / signal[0]).collect::<Vec<_>>(),
            &DYE_A,
            0.02,
        );
    }

    #[test]
    fn a_control_no_brighter_than_the_unstained_one_is_refused() {
        let unstained = sample(40, EVENTS, &GLOW, None);
        let same = sample(41, EVENTS, &GLOW, None);
        let few = sample(42, 12, &GLOW, Some((&DYE_A, 0.5)));
        let inputs = [
            input("Unstained", &unstained),
            input("PE", &same),
            input("APC", &few),
        ];
        let found = run(&detectors(&SIX), &inputs, &AutoOptions::default()).unwrap();
        assert_eq!(found.controls[1].outcome, Outcome::Failed(Problem::NotBrighter));
        assert_eq!(found.controls[2].outcome, Outcome::Failed(Problem::TooFewEvents));
        assert_eq!(
            found.controls[1].outcome.to_string(),
            "not usable: not brighter than the unstained control"
        );
    }

    #[test]
    fn what_the_caller_says_about_a_control_is_kept() {
        let tube = sample(50, EVENTS, &GLOW, None);
        let stained = sample(51, EVENTS, &GLOW, Some((&DYE_A, 0.4)));
        let left_out = EventMask::from_fn(EVENTS as u64, |event| event >= 5_000);
        let inputs = [
            Input {
                role: Role::Stain,
                label: Some("PE"),
                primary: Some(1),
                events: Some(&left_out),
                ..input("Unstained 2", &stained)
            },
            Input {
                role: Role::Unstained,
                ..input("tube 7", &tube)
            },
        ];
        let found = run(&detectors(&SIX), &inputs, &AutoOptions::default()).unwrap();
        assert_eq!(found.unstained, Some(1));
        assert!(found.controls[1].notices.is_empty());
        let control = &found.controls[0];
        assert_eq!(control.label, "PE");
        let stain = stain_of(control);
        assert_eq!(stain.primary, 1);
        assert!(stain.positive.count() > 1_000);
        selected(&stain.positive, |event| assert!(event >= 5_000));
        selected(&control.gated, |event| assert!(event >= 5_000));
        // The signature still peaks where the stain really does.
        assert!(stain.positive_medians[0] > 2.0 * stain.positive_medians[1]);

        // What does not fit the data is refused outright.
        let short = EventMask::all(10);
        let wrong = [Input {
            events: Some(&short),
            ..input("a", &stained)
        }];
        assert!(run(&detectors(&SIX), &wrong, &AutoOptions::default()).is_err());
        assert!(
            run(
                &detectors(&SIX[..5]),
                &[input("a", &stained)],
                &AutoOptions::default()
            )
            .is_err()
        );
        let options = AutoOptions {
            brightest: 0.0,
            ..AutoOptions::default()
        };
        assert!(run(&detectors(&SIX), &[input("a", &stained)], &options).is_err());
    }

    #[test]
    fn two_controls_that_peak_in_one_detector() {
        let twin = [1.0, 0.1, 0.4, 0.3, 0.0, 0.0];
        let blank = sample(60, EVENTS, &GLOW, None);
        let first = sample(61, EVENTS, &GLOW, Some((&DYE_A, 0.4)));
        let second = sample(62, EVENTS, &GLOW, Some((&twin, 0.4)));
        let inputs = [
            input("blank", &blank),
            input("one", &first),
            input("two", &second),
        ];
        let found = run(&detectors(&SIX), &inputs, &AutoOptions::default()).unwrap();
        assert_eq!(stain_of(&found.controls[1]).primary, 0);
        assert_eq!(stain_of(&found.controls[2]).primary, 0);
        let refused = found.compensation("made", BuildOptions::default()).unwrap_err();
        assert!(refused.to_string().contains("\"one\" and \"two\""), "{refused}");
        // Unmixing tells them apart by their whole signatures.
        let matrix = found.spectral("made", &[], BuildOptions::default()).unwrap();
        assert_eq!(matrix.outputs()[0].detector, "V1-A");
        assert_eq!(matrix.outputs()[1].detector, "B1-A");
        assert_close(matrix.row(1).unwrap(), &twin, 0.02);
    }

    #[test]
    fn names_that_mean_unstained() {
        for name in [
            "Unstained",
            "A01 unstained cells.fcs",
            "UNST",
            "Compensation Controls_Unstained Control.fcs",
            "cells only",
            "No Stain",
            "blank beads",
            "Negative control",
            "autofluorescence",
        ] {
            assert!(named_unstained(name), "{name}");
        }
        for name in [
            "PE",
            "Sample_001",
            "Stained with PE",
            "CD8 BV421.fcs",
            "Instrument blanking",
        ] {
            assert_eq!(named_unstained(name), name == "Instrument blanking", "{name}");
        }
        assert_eq!(plain_name(" tube 1.FCS"), "tube 1");
        assert_eq!(plain_name("fcs"), "fcs");
    }

    #[test]
    fn channels_of_a_spectral_and_a_conventional_file() {
        let spectral = [
            "FSC-A",
            "FSC-H",
            "SSC (Violet)-A",
            "SSC (Imaging)-A",
            "LightLoss (Violet)-A",
            "Saturated",
            "Time",
            "ImgB1 (535)-A",
            "V1 (420)-A",
            "B5 (575)-A",
            "V1 (420)-H",
            "SaturatedChannels",
            "SpectralEventWidth",
        ];
        let channels = Channels::from_names(spectral.iter().map(|name| (*name, Some(*name))));
        assert_eq!(channels.detectors, [8, 9]);
        assert_eq!(channels.scatter, Some([0, 2]));
        assert_eq!(channels.saturated, Some(5));

        let conventional = [
            ("T0", "TLSW"),
            ("INFO", "Event Info"),
            ("FS00-H", "FSC 488/10-H"),
            ("FS00-A", "FSC 488/10-A"),
            ("SS01-A", "SSC 488/10-A"),
            ("FL12-H", "PE-H"),
            ("FL12-A", "PE-A"),
            ("FL21-A", "LIVE-DEAD Fixable Aqua-A"),
            ("TIME", "TIME"),
        ];
        let channels = Channels::from_names(conventional.iter().map(|(name, label)| (*name, Some(*label))));
        assert_eq!(channels.detectors, [6, 7]);
        assert_eq!(channels.scatter, Some([3, 4]));
        assert_eq!(channels.saturated, None);

        // Without area parameters, every fluorescence parameter counts.
        let heights =
            Channels::from_names([("FSC-H", None), ("SSC-H", None), ("FL1-H", None), ("FL2-H", None)]);
        assert_eq!(heights.detectors, [2, 3]);
        assert_eq!(heights.scatter, Some([0, 1]));
    }

    #[test]
    fn quantiles_follow_numpy() {
        let values = [1.0, 2.0, 3.0, 4.0, 10.0];
        assert!((quantile(&values, 0.99) - 9.76).abs() < 1e-12);
        assert!((quantile(&values, 0.1) - 1.4).abs() < 1e-12);
        assert_eq!(quantile(&values, 0.5), 3.0);
        assert_eq!(quantile(&values, 1.0), 10.0);
        assert!(quantile(&[], 0.5).is_nan());
        assert_eq!(middle(&[1.0, 2.0, 3.0, 4.0]), 2.5);
        assert!((spread(&values) - 1.4826).abs() < 1e-12);
        assert_eq!(argmax([1.0, 5.0, 5.0, 2.0].into_iter()), 1);
        // One population cut in two is far from two populations.
        let mut rng = Rng(7);
        let mut one: Vec<f64> = (0..5_000).map(|_| (6.0 + 0.5 * rng.normal()).exp()).collect();
        one.sort_unstable_by(f64::total_cmp);
        let apart = group_separation(&one[..2_500], &one[2_500..]);
        assert!(apart > 0.8 && apart < 1.5, "{apart}");
    }
}
