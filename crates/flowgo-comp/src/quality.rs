//! How far the controls of a matrix can be trusted, and one signature per
//! stain when several controls carry it.
//!
//! [`auto::analyze`] looks at every control on its own. A plate often has
//! many wells with the same stain, and some of them are dim, nearly empty
//! or glow in the wrong place. [`pool`] sorts that out:
//!
//! 1. every stained control gets a [`Grade`] from its stain index and the
//!    number of stained events its signature rests on;
//! 2. the controls of one stain (those with the same label) are compared by
//!    the shape of their signatures, and the largest set that agrees with
//!    one control is kept. Poor controls count here only while no two
//!    better ones agree;
//! 3. of that set the controls of the best grade are used, and their
//!    medians are averaged with the number of stained events as weight;
//! 4. the stain is graded by its best control, and says what is doubtful.
//!
//! A stain that is too dim to be told from the unstained control, such as a
//! viability dye, is left out by all this. [`pool_beyond_glow`] looks for it
//! again by its colour, see [`carried`], and compares the controls of every
//! stain without the cells' own glow and without that dye, so that wells
//! that carry the dye besides their stain still give the stain's signature.
//!
//! A stain named after a well-known dye must also have that dye's colour,
//! see [`Dye::misfit`]. Controls too dim to show their stain often agree on
//! something else, and the grade alone does not tell. When a row fails, the
//! controls that shine elsewhere are set aside and the rest are asked
//! again; a stain that still has the wrong colour gets no row and is listed
//! in [`Pooled::refused`].
//!
//! A stain with one control comes out as [`Analysis::stains`] gives it, so
//! nothing changes for a control set picked by hand, one control per stain.
//!
//! [`rows`] looks at a finished matrix: how alike each row is to its
//! nearest neighbour and how much the fit widens each result because of
//! the other rows. [`background`] unmixes the unstained controls and says
//! where they land in every result: at zero when the matrix takes
//! autofluorescence out, and how widely they scatter around it.
//!
//! The limits between good, weak and poor are FlowGo's own choices (see
//! [`PoolOptions`]); FlowJo publishes no such grading.

use std::fmt;

use crate::auto::{self, Analysis, AutoOptions, Control, Detector, Outcome, Role, Stain};
use crate::autofluor::{AfModel, UnstainedEvents};
use crate::carried::{self, Carried, CarriedOptions, Glow};
use crate::controls::{self, Autofluorescence, BuildOptions, StainControl};
use crate::dyes::Dye;
use crate::error::CompError;
use crate::linalg;
use crate::matrix::SpilloverMatrix;
use crate::unmix::Unmixer;

/// How far a control, or a stain's signature, can be trusted. The order is
/// from worst to best.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grade {
    /// Usable only for want of a better one: the signature is likely to
    /// carry something other than the stain.
    Poor,
    /// Usable, with a doubt that is named.
    Weak,
    /// Bright, with enough events.
    Good,
}

impl fmt::Display for Grade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Grade::Poor => "poor",
            Grade::Weak => "weak",
            Grade::Good => "good",
        })
    }
}

/// What is doubtful about a control or a stain.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Reason {
    /// The stain index is this low.
    Dim(f64),
    /// The signature rests on this few stained events.
    FewStained(u64),
    /// The signature has another shape than the controls of this stain that
    /// agree with each other; this is how alike it is to theirs (1 is the
    /// same shape).
    Differs(f64),
    /// No two controls of this stain agree, so the best one was used alone.
    NoAgreement,
    /// The stain is no brighter than unstained cells in any detector and was
    /// told from their glow by its colour, see [`carried`].
    Carried,
    /// Found by its colour in one control only, with no other to confirm it.
    Unconfirmed,
    /// The control shows the light of this other stain and none of its own,
    /// while other controls of its stain do show their own.
    ShowsOnly(String),
    /// The control is brightest in this detector, where the dye the stain is
    /// named after does not shine.
    WrongColour(String),
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::Dim(index) => write!(f, "low stain index ({index:.1})"),
            Reason::FewStained(count) => write!(f, "only {count} stained events"),
            Reason::Differs(alike) => write!(
                f,
                "its signature differs from the other controls of this stain (similarity {alike:.2})"
            ),
            Reason::NoAgreement => f.write_str("the controls of this stain do not agree with each other"),
            Reason::Carried => {
                f.write_str("too dim to stand out in any detector, so found by its color over all cells")
            }
            Reason::Unconfirmed => f.write_str("only one control shows it, with no other to confirm it"),
            Reason::ShowsOnly(other) => write!(f, "it shows the light of {other} and none of its own"),
            Reason::WrongColour(detector) => {
                write!(
                    f,
                    "it is brightest in {detector}, which is the wrong color for this stain"
                )
            }
        }
    }
}

/// Why a stain that [`pool`] could not use was not found by its colour
/// either.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotCarried {
    /// Its controls have no light beyond the cells' own glow, or each has
    /// another one.
    Nothing,
    /// What its controls carry has the colour of this other stain.
    LooksLike(String),
    /// The light is not in the detector that was named for the stain but in
    /// this one.
    Elsewhere(String),
}

impl fmt::Display for NotCarried {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotCarried::Nothing => f.write_str(
                "most of its controls show no light beyond the cells' own glow that repeats between them",
            ),
            NotCarried::LooksLike(other) => {
                write!(
                    f,
                    "what its controls carry has the color of {other}, so the two cannot be told apart"
                )
            }
            NotCarried::Elsewhere(detector) => {
                write!(
                    f,
                    "its controls are brightest in {detector}, not in the detector named for it"
                )
            }
        }
    }
}

/// The limits used by [`pool`]. They are FlowGo's choices, set where the
/// signatures of many wells of one stain stopped agreeing on a real plate
/// set: see the project note on automatic compensation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoolOptions {
    /// Two controls of one stain agree when the cosine between their
    /// signatures is at least this. Default 0.97.
    pub agree: f64,
    /// A good control has at least this stain index. Default 20.
    pub good_index: f64,
    /// A control under this stain index is poor. Default 10.
    pub poor_index: f64,
    /// A good control has at least this many stained events behind its
    /// signature. Default 100.
    pub good_events: u64,
    /// A control with fewer stained events than this is poor. Default 50.
    pub poor_events: u64,
}

impl Default for PoolOptions {
    fn default() -> Self {
        PoolOptions {
            agree: 0.97,
            good_index: 20.0,
            poor_index: 10.0,
            good_events: 100,
            poor_events: 50,
        }
    }
}

/// One stained control as [`pool`] judged it.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlQuality {
    /// The control, as a position in [`Analysis::controls`].
    pub control: usize,
    /// The stain it belongs to, as a position in [`Pooled::stains`].
    pub stain: usize,
    /// Its grade, judged on its own.
    pub grade: Grade,
    /// Its stain index.
    pub index: f64,
    /// The stained events its signature rests on.
    pub stained: u64,
    /// How alike its signature is to the stain's pooled one, as a cosine.
    pub agreement: f64,
    /// Whether it went into the stain's signature.
    pub used: bool,
    /// What is doubtful about it.
    pub reasons: Vec<Reason>,
}

/// One stain with the signature pooled from its controls.
#[derive(Clone, Debug, PartialEq)]
pub struct PooledStain {
    /// The stain's name.
    pub label: String,
    /// The detector that measures it.
    pub primary: usize,
    /// Every control that carries the stain, as positions in
    /// [`Analysis::controls`].
    pub controls: Vec<usize>,
    /// Those that went into the signature.
    pub used: Vec<usize>,
    /// The one among them with the highest stain index.
    pub best: usize,
    /// The grade of the signature.
    pub grade: Grade,
    /// The stain index of the best control.
    pub index: f64,
    /// The stained events behind the signature, over all controls used.
    pub stained: u64,
    /// The lowest agreement among the controls used; `None` when one
    /// control was used.
    pub agreement: Option<f64>,
    /// The pooled median of the stained events in every detector.
    pub positive: Vec<f64>,
    /// The pooled median of the unstained events in every detector.
    pub negative: Vec<f64>,
    /// What is doubtful about the signature.
    pub reasons: Vec<Reason>,
}

/// The result of [`pool`].
#[derive(Clone, Debug, PartialEq)]
pub struct Pooled {
    /// The detectors' names, as in the analysis.
    pub detectors: Vec<String>,
    /// One entry per stain, in the order their first controls were given.
    pub stains: Vec<PooledStain>,
    /// One entry per stained control of these stains, in the order given.
    pub controls: Vec<ControlQuality>,
    /// The stains that got no row because their controls have the wrong
    /// colour.
    pub refused: Vec<Refused>,
}

/// A stain whose controls do not have the colour of the dye it is named
/// after.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused {
    /// The stain's name.
    pub label: String,
    /// The dye that name speaks of.
    pub dye: &'static Dye,
    /// The detector its controls were brightest in.
    pub peak: usize,
    /// The detector that dye should be brightest in.
    pub home: Option<usize>,
    /// The controls that showed light of the wrong colour, as positions in
    /// [`Analysis::controls`].
    pub controls: Vec<usize>,
}

/// What the check of the stains' colours has found so far.
#[derive(Clone, Default)]
struct Colours {
    /// Controls set aside for a wrong colour, with the detector they are
    /// brightest in.
    aside: Vec<(usize, usize)>,
    /// Stains, in lower case, not to be looked for by their colour again:
    /// what was found that way was wrong.
    given_up: Vec<String>,
}

pub(crate) fn cosine(a: &[f64], b: &[f64]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(a, b)| a * b).sum();
    let norm = |v: &[f64]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let scale = norm(a) * norm(b);
    if scale > 0.0 { dot / scale } else { 0.0 }
}

fn signature(positive: &[f64], negative: &[f64]) -> Vec<f64> {
    positive.iter().zip(negative).map(|(p, n)| p - n).collect()
}

/// A control's grade on its own, with the reasons for anything less than
/// good.
fn grade_of(stain: &Stain, options: &PoolOptions) -> (Grade, Vec<Reason>) {
    let stained = stain.positive.count();
    let mut grade = Grade::Good;
    let mut reasons = Vec::new();
    if stain.separation < options.good_index {
        grade = if stain.separation < options.poor_index {
            Grade::Poor
        } else {
            Grade::Weak
        };
        reasons.push(Reason::Dim(stain.separation));
    }
    if stained < options.good_events {
        grade = grade.min(if stained < options.poor_events {
            Grade::Poor
        } else {
            Grade::Weak
        });
        reasons.push(Reason::FewStained(stained));
    }
    (grade, reasons)
}

/// What the controls of a stain are compared in, and which of them are not
/// asked.
#[derive(Clone, Copy, Default)]
struct Sight<'a> {
    /// The cells' own glow. `None` compares the signatures as they are.
    glow: Option<&'a Glow>,
    /// The dim stains that have a row of their own: the stain's name in
    /// lower case and its direction beyond the glow.
    carried: &'a [(String, Vec<f64>)],
    /// The controls that show another stain's light and none of their own,
    /// each with that stain's name.
    aside: &'a [(usize, String)],
    /// The controls set aside for a wrong colour, each with the detector it
    /// is brightest in.
    wrong: &'a [(usize, usize)],
}

impl Sight<'_> {
    /// What cannot tell two controls of the stain `key` apart: the glow and
    /// the dim stains other than `key`.
    fn of(&self, key: &str) -> Option<Glow> {
        let glow = self.glow?;
        Some(
            glow.with(
                self.carried
                    .iter()
                    .filter(|(other, _)| other != key)
                    .map(|(_, direction)| direction.as_slice()),
            ),
        )
    }
}

/// The stained controls of every stain, in the order their first controls
/// were given. A stain is its label without regard to case.
fn groups(analysis: &Analysis) -> Vec<(String, Vec<(usize, &Stain)>)> {
    let mut groups: Vec<(String, Vec<(usize, &Stain)>)> = Vec::new();
    for (at, control) in analysis.controls.iter().enumerate() {
        if let Outcome::Stain(stain) = &control.outcome {
            let key = control.label.trim().to_lowercase();
            match groups.iter_mut().find(|(known, _)| *known == key) {
                Some((_, members)) => members.push((at, stain)),
                None => groups.push((key, vec![(at, stain)])),
            }
        }
    }
    groups
}

/// Sorts the stained controls of `analysis` into stains, grades them and
/// pools the controls of each stain. See the [module](self).
pub fn pool(analysis: &Analysis, options: &PoolOptions) -> Pooled {
    let check = |colours: &Colours| {
        let sight = Sight {
            wrong: &colours.aside,
            ..Sight::default()
        };
        Ok((pool_in(analysis, options, sight), Vec::new()))
    };
    match of_right_colour(analysis, check) {
        Ok((pooled, _)) => pooled,
        // `check` does not fail.
        Err(_) => pool_in(analysis, options, Sight::default()),
    }
}

/// Runs `sort` until every stain named after a known dye has that dye's
/// colour or no row. A plate whose rows are right is sorted once, so the
/// check changes nothing there.
///
/// The signature is judged as it is, glow included. A row of glow with a
/// little of the stain in it does tell the stain from the others once the
/// glow is out, but its brightest detector is the glow's, and the stain's
/// values are counted in the light of that detector: they come out several
/// times too high.
fn of_right_colour(
    analysis: &Analysis,
    sort: impl Fn(&Colours) -> Result<Sorted, CompError>,
) -> Result<Sorted, CompError> {
    let misfit = |dye: &Dye, positive: &[f64], negative: &[f64]| {
        dye.misfit(&signature(positive, negative), &analysis.detectors)
    };
    let mut colours = Colours::default();
    let mut refused: Vec<Refused> = Vec::new();
    loop {
        let (mut pooled, mut missing) = sort(&colours)?;
        let wrong = pooled.stains.iter().find_map(|stain| {
            let dye = Dye::named(&stain.label)?;
            let peak = misfit(dye, &stain.positive, &stain.negative)?;
            Some((stain, dye, peak))
        });
        let Some((stain, dye, peak)) = wrong else {
            // A stain that found a right row in the end was not refused.
            refused.retain(|known| pooled.position(&key(&known.label)).is_none());
            missing.retain(|(label, _)| !refused.iter().any(|known| key(&known.label) == key(label)));
            pooled.refused = refused;
            return Ok((pooled, missing));
        };
        let known = |at: usize| colours.aside.iter().any(|(control, _)| *control == at);
        let more: Vec<(usize, usize)> = stain
            .controls
            .iter()
            .filter(|at| !known(**at))
            .filter_map(|at| match &analysis.controls[*at].outcome {
                Outcome::Stain(own) => {
                    Some((*at, misfit(dye, &own.positive_medians, &own.negative_medians)?))
                }
                _ => None,
            })
            .collect();
        let key = key(&stain.label);
        if !refused.iter().any(|known| self::key(&known.label) == key) {
            refused.push(Refused {
                label: stain.label.clone(),
                dye,
                peak,
                home: dye.home(&analysis.detectors),
                controls: Vec::new(),
            });
        }
        if more.is_empty() {
            // Every control alone has the right colour or was set aside
            // before, and still the row is wrong: the stain has none.
            let rest: Vec<(usize, usize)> = stain
                .controls
                .iter()
                .filter(|at| !known(**at))
                .map(|at| (*at, peak))
                .collect();
            colours.aside.extend(rest);
            colours.given_up.push(key.clone());
        } else {
            colours.aside.extend(more);
        }
        if let Some(entry) = refused.iter_mut().find(|known| self::key(&known.label) == key) {
            entry.controls = colours
                .aside
                .iter()
                .map(|(at, _)| *at)
                .filter(|at| stain.controls.contains(at))
                .collect();
        }
    }
}

/// The samples that would make a control for `dye`, the brightest first,
/// each with its position in `samples` and its stain index: those that show
/// enough of the dye's light against `unstained` to be weak or better, and
/// are brightest where it shines.
///
/// Whether a sample carries that stain only cannot be seen here. A person
/// has to know.
pub fn candidates(
    detectors: &[Detector],
    unstained: &Control,
    samples: &[Control],
    dye: &Dye,
    options: &PoolOptions,
) -> Result<Vec<(usize, f64)>, CompError> {
    let Some(home) = dye.home(detectors) else {
        return Ok(Vec::new());
    };
    let mut controls = vec![unstained.clone()];
    controls[0].role = Role::Unstained;
    controls.extend(samples.iter().cloned().map(|mut sample| {
        sample.role = Role::Stain;
        sample.primary = Some(home);
        sample
    }));
    let analysis = auto::analyze(detectors, &controls, &AutoOptions::default())?;
    let mut found: Vec<(usize, f64)> = analysis.controls[1..]
        .iter()
        .enumerate()
        .filter_map(|(at, report)| {
            let Outcome::Stain(stain) = &report.outcome else {
                return None;
            };
            let shape = signature(&stain.positive_medians, &stain.negative_medians);
            let fits = dye.misfit(&shape, detectors).is_none();
            (fits && grade_of(stain, options).0 > Grade::Poor).then_some((at, stain.separation))
        })
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(found)
}

/// The stains of a set of controls, and those that have no row with the
/// reason.
type Sorted = (Pooled, Vec<(String, NotCarried)>);

/// A stain's name without regard to case.
fn key(label: &str) -> String {
    label.trim().to_lowercase()
}

fn pool_in(analysis: &Analysis, options: &PoolOptions, sight: Sight<'_>) -> Pooled {
    let mut stains = Vec::new();
    let mut controls = Vec::new();
    for (key, group) in groups(analysis) {
        let space = sight.of(&key);
        let seen_of = |shape: &[f64]| {
            space
                .as_ref()
                .map_or_else(|| shape.to_vec(), |space| space.beyond(shape))
        };
        let other = |at: usize| {
            let shows = sight.aside.iter().find(|(control, _)| *control == at);
            let wrong = sight.wrong.iter().find(|(control, _)| *control == at);
            shows
                .map(|(_, stain)| Reason::ShowsOnly(stain.clone()))
                .or_else(|| {
                    wrong.map(|(_, peak)| Reason::WrongColour(analysis.detectors[*peak].name.clone()))
                })
        };
        let aside: Vec<(usize, &Stain)> = group
            .iter()
            .copied()
            .filter(|(at, _)| other(*at).is_some())
            .collect();
        let asked: Vec<(usize, &Stain)> = group
            .iter()
            .copied()
            .filter(|(at, _)| other(*at).is_none())
            .collect();
        if asked.is_empty() {
            continue;
        }
        let number = stains.len();
        let members: Vec<usize> = asked.iter().map(|(at, _)| *at).collect();
        let found: Vec<&Stain> = asked.iter().map(|(_, stain)| *stain).collect();
        let shapes: Vec<Vec<f64>> = found
            .iter()
            .map(|stain| seen_of(&signature(&stain.positive_medians, &stain.negative_medians)))
            .collect();
        let graded: Vec<(Grade, Vec<Reason>)> = found.iter().map(|stain| grade_of(stain, options)).collect();
        let rank = |i: usize| (graded[i].0, found[i].separation);
        let better = |a: usize, b: usize| rank(a).0.cmp(&rank(b).0).then(rank(a).1.total_cmp(&rank(b).1));
        let count = members.len();
        let agree = |i: usize, j: usize| i != j && cosine(&shapes[i], &shapes[j]) >= options.agree;
        let sound = |i: usize| graded[i].0 > Grade::Poor;
        // Poor controls have no say once two better ones agree: a crowd of
        // wells too dim to show the stain agrees on something else, such as
        // the light of a dye that all of them carry.
        let settled = (0..count).any(|i| sound(i) && (0..i).any(|j| sound(j) && agree(i, j)));
        let votes = |i: usize| !settled || sound(i);
        let partners = |i: usize| (0..count).filter(|j| votes(*j) && agree(i, *j)).count();
        // The control most others agree with; among equals the better one,
        // and among those the one given first.
        let anchor = (0..count)
            .filter(|i| votes(*i))
            .max_by(|a, b| {
                partners(*a)
                    .cmp(&partners(*b))
                    .then(better(*a, *b))
                    .then(b.cmp(a))
            })
            .unwrap_or(0);
        let alone = count > 1 && partners(anchor) == 0;
        let agreeing: Vec<usize> = if alone {
            let best = (0..count)
                .max_by(|a, b| better(*a, *b).then(b.cmp(a)))
                .unwrap_or(0);
            vec![best]
        } else {
            (0..count)
                .filter(|i| *i == anchor || cosine(&shapes[*i], &shapes[anchor]) >= options.agree)
                .collect()
        };
        let top = agreeing.iter().map(|i| graded[*i].0).max().unwrap_or(Grade::Poor);
        let mut used: Vec<usize> = agreeing.iter().copied().filter(|i| graded[*i].0 == top).collect();
        if top == Grade::Poor {
            // Poor controls are not averaged: one that carries something
            // else would spoil the rest.
            let best = used.iter().copied().max_by(|a, b| better(*a, *b).then(b.cmp(a)));
            used = best.into_iter().collect();
        }
        let best = used
            .iter()
            .copied()
            .max_by(|a, b| {
                found[*a]
                    .separation
                    .total_cmp(&found[*b].separation)
                    .then(b.cmp(a))
            })
            .unwrap_or(anchor);

        let detectors = analysis.detectors.len();
        let weight = |i: usize| found[i].positive.count().max(1) as f64;
        let total: f64 = used.iter().map(|i| weight(*i)).sum();
        let mean = |pick: &dyn Fn(&Stain) -> &Vec<f64>| -> Vec<f64> {
            if let [only] = used.as_slice() {
                // One control: its own medians, to the last digit.
                return pick(found[*only]).clone();
            }
            (0..detectors)
                .map(|j| used.iter().map(|i| weight(*i) * pick(found[*i])[j]).sum::<f64>() / total)
                .collect()
        };
        let positive = mean(&|stain| &stain.positive_medians);
        let negative = mean(&|stain| &stain.negative_medians);
        let pooled = signature(&positive, &negative);
        let same_peak = used.iter().all(|i| found[*i].primary == found[best].primary);
        let primary = if same_peak {
            found[best].primary
        } else {
            (0..detectors)
                .max_by(|a, b| pooled[*a].total_cmp(&pooled[*b]).then(b.cmp(a)))
                .unwrap_or(found[best].primary)
        };
        let pooled = seen_of(&pooled);
        let agreement = (used.len() > 1).then(|| {
            used.iter()
                .map(|i| cosine(&shapes[*i], &pooled))
                .fold(f64::INFINITY, f64::min)
        });
        let mut reasons = if top == Grade::Good {
            Vec::new()
        } else {
            graded[best].1.clone()
        };
        let mut grade = top;
        if alone {
            grade = grade.min(Grade::Weak);
            reasons.push(Reason::NoAgreement);
        }
        for (i, at) in members.iter().enumerate() {
            let alike = cosine(&shapes[i], &pooled);
            let mut reasons = graded[i].1.clone();
            if !agreeing.contains(&i) {
                reasons.push(Reason::Differs(alike));
            }
            controls.push(ControlQuality {
                control: *at,
                stain: number,
                grade: graded[i].0,
                index: found[i].separation,
                stained: found[i].positive.count(),
                agreement: alike,
                used: used.contains(&i),
                reasons,
            });
        }
        for (at, stain) in &aside {
            let (grade, mut reasons) = grade_of(stain, options);
            reasons.extend(other(*at));
            let shape = seen_of(&signature(&stain.positive_medians, &stain.negative_medians));
            controls.push(ControlQuality {
                control: *at,
                stain: number,
                grade,
                index: stain.separation,
                stained: stain.positive.count(),
                agreement: cosine(&shape, &pooled),
                used: false,
                reasons,
            });
        }
        stains.push(PooledStain {
            // The spelling of the control given first.
            label: analysis.controls[group[0].0].label.clone(),
            primary,
            used: used.iter().map(|i| members[*i]).collect(),
            best: members[best],
            grade,
            index: found[best].separation,
            stained: used.iter().map(|i| found[*i].positive.count()).sum(),
            agreement,
            positive,
            negative,
            reasons,
            controls: group.iter().map(|(at, _)| *at).collect(),
        });
    }
    controls.sort_by_key(|quality| quality.control);
    Pooled {
        detectors: analysis.detectors.iter().map(|d| d.name.clone()).collect(),
        stains,
        controls,
        refused: Vec::new(),
    }
}

/// [`pool`] for a matrix that takes the cells' own glow out, which is what
/// spectral unmixing with autofluorescence rows does.
///
/// Such a matrix gives a stain the same result whatever its signature holds
/// of the glow or of a dim stain every cell carries (see [`carried`]). So
/// here the controls of a stain are compared without those parts: wells
/// with other cells, or with more or less of a viability dye, then agree
/// when their stain is the same. `unstained` and `model` are the unstained
/// events and the autofluorescence found in them; the matrix must get the
/// rows of that model.
///
/// Three more things are sorted out, in this order.
///
/// 1. Two stains whose rows have one colour. When the controls of one show
///    a second colour too and those of the other do not, the first is a
///    stain whose wells carry the other as well: its controls that show
///    only the shared colour are set aside ([`Reason::ShowsOnly`]) and its
///    row is made from the rest.
/// 2. Stains too dim to stand out in any detector are looked for by their
///    colour, as [`carried::find`] does. Only stains the caller named are
///    looked for, in controls whose role is [`Role::Stain`]. One that is
///    found is weak at best, and poor when a single control shows it. A
///    stain with a poor row keeps it unless several controls agree on a
///    better one.
/// 3. The controls of other stains that show only such a dim stain's light
///    are set aside in the same way.
///
/// All of it is done again without the controls of the wrong colour when a
/// stain's row does not have the colour of the dye it is named after.
///
/// Returns the stains that have no row after all that, with the reason.
/// Those refused for their colour are in [`Pooled::refused`] instead.
/// Two stains of one colour of which neither has a second are left as they
/// are when both have rows, and are left out both when both are dim,
/// because nothing says whose colour it is.
pub fn pool_beyond_glow(
    analysis: &Analysis,
    controls: &[Control],
    unstained: &UnstainedEvents,
    model: &AfModel,
    options: &PoolOptions,
    by_colour: &CarriedOptions,
) -> Result<(Pooled, Vec<(String, NotCarried)>), CompError> {
    of_right_colour(analysis, |colours| {
        sort_beyond_glow(analysis, controls, unstained, model, options, by_colour, colours)
    })
}

/// The three steps of [`pool_beyond_glow`], with what is known of the
/// stains' colours so far.
fn sort_beyond_glow(
    analysis: &Analysis,
    controls: &[Control],
    unstained: &UnstainedEvents,
    model: &AfModel,
    options: &PoolOptions,
    by_colour: &CarriedOptions,
    colours: &Colours,
) -> Result<Sorted, CompError> {
    let glow = Glow::of(model);
    let by_stain = groups(analysis);
    let colour = |stain: &Stain| glow.beyond(&signature(&stain.positive_medians, &stain.negative_medians));
    let row_colour = |row: &PooledStain| glow.beyond(&signature(&row.positive, &row.negative));
    let key_of = |row: &PooledStain| row.label.trim().to_lowercase();
    let repool = |carried: &[(String, Vec<f64>)], aside: &[(usize, String)]| {
        pool_in(
            analysis,
            options,
            Sight {
                glow: Some(&glow),
                carried,
                aside,
                wrong: &colours.aside,
            },
        )
    };
    // The controls of a stain that are still asked and show this colour.
    let showing = |key: &str, of: &[f64], agree: f64, aside: &[(usize, String)]| -> Vec<usize> {
        by_stain
            .iter()
            .filter(|(known, _)| known == key)
            .flat_map(|(_, members)| members)
            .filter(|(at, stain)| {
                !aside.iter().any(|(control, _)| control == at) && cosine(&colour(stain), of) >= agree
            })
            .map(|(at, _)| *at)
            .collect()
    };
    let stained = |key: &str| {
        by_stain
            .iter()
            .find(|(known, _)| known == key)
            .map_or(0, |(_, members)| members.len())
    };
    // Whether a stain has light of its own once `those` controls are set
    // aside: a row that is weak or better.
    let second = |key: &str, those: &[usize], carried: &[(String, Vec<f64>)], aside: &[(usize, String)]| {
        if those.is_empty() {
            return false;
        }
        let mut without = aside.to_vec();
        without.extend(those.iter().map(|at| (*at, String::new())));
        let pooled = repool(carried, &without);
        pooled
            .position(key)
            .is_some_and(|row| pooled.stains[row].grade >= Grade::Weak)
    };

    // 1. Two rows of one colour: the stain that has a second colour gives
    //    the shared one up.
    let mut aside: Vec<(usize, String)> = Vec::new();
    let mut pooled = repool(&[], &aside);
    for _ in 0..by_stain.len() {
        let mut more: Vec<(usize, String)> = Vec::new();
        'pairs: for (g, a) in pooled.stains.iter().enumerate() {
            for b in &pooled.stains[g + 1..] {
                let (of_a, of_b) = (row_colour(a), row_colour(b));
                if cosine(&of_a, &of_b) < options.agree {
                    continue;
                }
                let (key_a, key_b) = (key_of(a), key_of(b));
                let those_a = showing(&key_a, &of_b, options.agree, &aside);
                let those_b = showing(&key_b, &of_a, options.agree, &aside);
                let share_a = those_a.len() as f64 / stained(&key_a).max(1) as f64;
                let share_b = those_b.len() as f64 / stained(&key_b).max(1) as f64;
                let a_gives = match (
                    second(&key_a, &those_a, &[], &aside),
                    second(&key_b, &those_b, &[], &aside),
                ) {
                    (true, false) => true,
                    (false, true) => false,
                    // Both have more: the colour is taken for the stain
                    // that shows it in the larger share of its controls.
                    (true, true) if share_a < share_b => true,
                    (true, true) if share_b < share_a => false,
                    _ => continue,
                };
                more = if a_gives {
                    those_a.into_iter().map(|at| (at, b.label.clone())).collect()
                } else {
                    those_b.into_iter().map(|at| (at, a.label.clone())).collect()
                };
                break 'pairs;
            }
        }
        if more.is_empty() {
            break;
        }
        aside.extend(more);
        pooled = repool(&[], &aside);
    }

    // 2. The stains that are too dim, by their colour.
    let mut missing = Vec::new();
    let mut found: Vec<(Group, Carried, usize)> = Vec::new();
    for group in pooled.dim_groups(analysis, controls) {
        if colours.given_up.contains(&group.key) {
            continue;
        }
        let Some(stain) = carried::find(analysis, controls, &group.members, unstained, model, by_colour)?
        else {
            missing.push((group.label, NotCarried::Nothing));
            continue;
        };
        let peak = (0..pooled.detectors.len())
            .max_by(|a, b| stain.signal[*a].total_cmp(&stain.signal[*b]).then(b.cmp(a)))
            .unwrap_or(0);
        let named = group.members.iter().find_map(|at| controls[*at].primary);
        if named.is_some_and(|at| stain.signal[at] < 0.5 * stain.signal[peak]) {
            missing.push((group.label, NotCarried::Elsewhere(pooled.detectors[peak].clone())));
            continue;
        }
        found.push((group, stain, named.unwrap_or(peak)));
    }
    // A poor row is better than a lone control that nothing confirms.
    found.retain(|(group, stain, _)| {
        pooled.position(&group.key).is_none() || stain.controls.iter().filter(|c| c.used).count() > 1
    });

    // A stain whose controls show a dim stain's light, and others light of
    // their own, carries the dim stain besides its own.
    let mut gave: Vec<(usize, usize)> = Vec::new();
    for (number, (group, stain, _)) in found.iter().enumerate() {
        let carried = [(group.key.clone(), stain.direction.clone())];
        for (key, _) in &by_stain {
            if *key == group.key {
                continue;
            }
            let those = showing(key, &stain.direction, by_colour.agree, &aside);
            if second(key, &those, &carried, &aside) {
                gave.extend(those.into_iter().map(|at| (number, at)));
            }
        }
    }
    let with = |keep: &dyn Fn(usize) -> bool| {
        let mut all = aside.clone();
        for (number, at) in &gave {
            if keep(*number) && !all.iter().any(|(control, _)| control == at) {
                all.push((*at, found[*number].0.label.clone()));
            }
        }
        all
    };
    let sorted = repool(&[], &with(&|_| true));
    // A stain that has light of its own after that is not a dim one.
    let dim: Vec<bool> = found
        .iter()
        .map(|(group, ..)| {
            sorted
                .position(&group.key)
                .is_none_or(|row| sorted.stains[row].grade == Grade::Poor)
        })
        .collect();
    let twin = |at: usize| -> Option<String> {
        let (group, stain, _) = &found[at];
        let bright = sorted.stains.iter().find(|other| {
            key_of(other) != group.key && cosine(&row_colour(other), &stain.direction) >= by_colour.agree
        });
        let other = found.iter().enumerate().find(|(other, (_, theirs, _))| {
            *other != at && dim[*other] && cosine(&theirs.direction, &stain.direction) >= by_colour.agree
        });
        bright
            .map(|other| other.label.clone())
            .or_else(|| other.map(|(_, (group, ..))| group.label.clone()))
    };
    let twins: Vec<Option<String>> = (0..found.len())
        .map(|at| if dim[at] { twin(at) } else { None })
        .collect();
    let kept: Vec<bool> = (0..found.len())
        .map(|at| dim[at] && twins[at].is_none())
        .collect();

    // 3. The rows, with the dim stains known.
    let carried: Vec<(String, Vec<f64>)> = found
        .iter()
        .zip(&kept)
        .filter(|(_, kept)| **kept)
        .map(|((group, stain, _), _)| (group.key.clone(), stain.direction.clone()))
        .collect();
    let mut all = with(&|number| kept[number]);
    for ((group, stain, _), _) in found.iter().zip(&kept).filter(|(_, kept)| **kept) {
        for (key, _) in &by_stain {
            if *key != group.key {
                let those = showing(key, &stain.direction, by_colour.agree, &all);
                all.extend(those.into_iter().map(|at| (at, group.label.clone())));
            }
        }
    }
    let mut pooled = repool(&carried, &all);
    for (key, members) in &by_stain {
        // Every control of the stain shows a dim stain's light and no more.
        if pooled.position(key).is_none()
            && let Some(other) = members
                .iter()
                .find_map(|(at, _)| all.iter().find(|(control, _)| control == at))
                .map(|(_, other)| other.clone())
        {
            let label = analysis.controls[members[0].0].label.clone();
            missing.push((label, NotCarried::LooksLike(other)));
        }
    }
    for (((group, stain, primary), kept), twin) in found.into_iter().zip(kept).zip(twins) {
        match twin {
            Some(other) => missing.push((group.label, NotCarried::LooksLike(other))),
            None if kept => pooled.add_row(analysis, group, &stain, primary),
            None => {}
        }
    }
    missing.retain(|(label, _)| pooled.position(&label.trim().to_lowercase()).is_none());
    Ok((pooled, missing))
}

/// The controls the caller says carry this stain, by stain.
struct Group {
    key: String,
    label: String,
    members: Vec<usize>,
}

impl Pooled {
    /// The stains that need another look: those the caller named, with
    /// controls said to carry them, that have no row or a poor one.
    fn dim_groups(&self, analysis: &Analysis, controls: &[Control]) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for (at, (control, report)) in controls.iter().zip(&analysis.controls).enumerate() {
            let Some(label) = control.label.as_deref().map(str::trim) else {
                continue;
            };
            if control.role != Role::Stain || label.is_empty() || report.gated.count() == 0 {
                continue;
            }
            let key = label.to_lowercase();
            match groups.iter_mut().find(|group| group.key == key) {
                Some(group) => group.members.push(at),
                None => groups.push(Group {
                    key,
                    label: label.to_owned(),
                    members: vec![at],
                }),
            }
        }
        groups.retain(|group| match self.position(&group.key) {
            None => true,
            Some(row) => self.stains[row].grade == Grade::Poor,
        });
        groups
    }

    fn position(&self, key: &str) -> Option<usize> {
        self.stains
            .iter()
            .position(|stain| stain.label.trim().to_lowercase() == key)
    }

    /// The names of the stains [`pool_beyond_glow`] would look for: those
    /// the caller named whose controls are no or hardly brighter than the
    /// unstained one.
    pub fn too_dim(&self, analysis: &Analysis, controls: &[Control]) -> Vec<String> {
        self.dim_groups(analysis, controls)
            .into_iter()
            .map(|group| group.label)
            .collect()
    }

    fn add_row(&mut self, analysis: &Analysis, group: Group, found: &Carried, primary: usize) {
        let used: Vec<&carried::CarriedControl> = found.controls.iter().filter(|c| c.used).collect();
        let Some(best) = used.iter().max_by(|a, b| a.index.total_cmp(&b.index)) else {
            return;
        };
        let (grade, reasons) = if used.len() > 1 {
            (Grade::Weak, vec![Reason::Carried])
        } else {
            (Grade::Poor, vec![Reason::Carried, Reason::Unconfirmed])
        };
        let negative = match analysis.unstained_control().map(|control| &control.outcome) {
            Some(Outcome::Unstained { medians }) => medians.clone(),
            _ => vec![0.0; self.detectors.len()],
        };
        let row = PooledStain {
            label: group.label,
            primary,
            used: used.iter().map(|c| c.control).collect(),
            best: best.control,
            grade,
            index: best.index,
            stained: used.iter().map(|c| c.stained).sum(),
            agreement: (used.len() > 1)
                .then(|| used.iter().map(|c| c.agreement).fold(f64::INFINITY, f64::min)),
            positive: negative.iter().zip(&found.signal).map(|(n, s)| n + s).collect(),
            negative,
            reasons,
            controls: group.members,
        };
        let number = match self.position(&group.key) {
            Some(number) => {
                self.stains[number] = row;
                number
            }
            None => {
                self.stains.push(row);
                self.stains.len() - 1
            }
        };
        self.controls.retain(|quality| quality.stain != number);
        self.controls
            .extend(found.controls.iter().map(|control| ControlQuality {
                control: control.control,
                stain: number,
                grade,
                index: control.index,
                stained: control.stained,
                agreement: control.agreement,
                used: control.used,
                reasons: if control.used {
                    vec![Reason::Carried]
                } else {
                    vec![Reason::Carried, Reason::Differs(control.agreement)]
                },
            }));
        self.controls.sort_by_key(|quality| quality.control);
    }

    /// What [`pool`] said about the control at this position in
    /// [`Analysis::controls`]; `None` for a control without a stain.
    pub fn control(&self, at: usize) -> Option<&ControlQuality> {
        self.controls.iter().find(|quality| quality.control == at)
    }

    /// The stains in the form the matrix builders take. When two stains
    /// peak in one detector, the first keeps it and the second is left to
    /// take the next brightest.
    pub fn stain_controls(&self) -> Vec<StainControl> {
        let mut taken = vec![false; self.detectors.len()];
        self.stains
            .iter()
            .map(|stain| {
                let free = !std::mem::replace(&mut taken[stain.primary], true);
                StainControl {
                    label: stain.label.clone(),
                    primary: free.then_some(stain.primary),
                    positive: stain.positive.clone(),
                    negative: stain.negative.clone(),
                }
            })
            .collect()
    }

    /// The spillover matrix of a conventional instrument, one detector per
    /// stain. Refused when two stains peak in the same detector, because
    /// one detector cannot measure two stains.
    pub fn compensation(&self, name: &str, options: BuildOptions) -> Result<SpilloverMatrix, CompError> {
        let mut owner: Vec<Option<&str>> = vec![None; self.detectors.len()];
        for stain in &self.stains {
            if let Some(first) = owner[stain.primary].replace(&stain.label) {
                return Err(CompError::Invalid(format!(
                    "the stains {first:?} and {:?} are both brightest in {}",
                    stain.label, self.detectors[stain.primary]
                )));
            }
        }
        controls::build_compensation(name, &self.detectors, &self.stain_controls(), options)
    }

    /// The signatures for spectral unmixing over all detectors, with one
    /// more row per entry of `autofluorescence`.
    pub fn spectral(
        &self,
        name: &str,
        autofluorescence: &[Autofluorescence],
        options: BuildOptions,
    ) -> Result<SpilloverMatrix, CompError> {
        controls::build_spectral(
            name,
            &self.detectors,
            &self.stain_controls(),
            autofluorescence,
            options,
        )
    }
}

/// What the other rows of a matrix do to one of its results.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowQuality {
    /// The row most like this one, and the cosine between the two. `None`
    /// for a matrix of one row.
    pub nearest: Option<(usize, f64)>,
    /// How much wider the least-squares fit makes this result than it would
    /// be if the row stood alone: 1 when no other row overlaps it. `None`
    /// when the rows cannot be told apart.
    pub spread: Option<f64>,
}

/// Looks at every row of `matrix` against the others. The spread factor is
/// the square root of the row's variance inflation, the usual measure of
/// what overlapping signatures cost: with rows `M`, it is the square root
/// of `inverse(M Mᵀ)[k][k] * (M Mᵀ)[k][k]`.
pub fn rows(matrix: &SpilloverMatrix) -> Vec<RowQuality> {
    let n = matrix.outputs().len();
    let row = |k: usize| matrix.row(k).unwrap_or(&[]);
    let mut gram = vec![0.0; n * n];
    for a in 0..n {
        for b in 0..n {
            gram[a * n + b] = row(a).iter().zip(row(b)).map(|(x, y)| x * y).sum();
        }
    }
    let inverse = linalg::invert(n, &gram);
    (0..n)
        .map(|k| {
            let nearest = (0..n)
                .filter(|other| *other != k)
                .map(|other| (other, cosine(row(k), row(other))))
                .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)));
            let spread = inverse
                .as_ref()
                .map(|inverse| (inverse[k * n + k] * gram[k * n + k]).sqrt())
                .filter(|value| value.is_finite());
            RowQuality { nearest, spread }
        })
        .collect()
}

/// Where unstained events land in one result of a matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Background {
    /// Their median. With autofluorescence rows in the matrix it should be
    /// near zero; without them it is the cells' own glow in this result.
    pub median: f64,
    /// Their robust standard deviation: the noise floor of this result.
    pub spread: f64,
}

fn middle(sorted: &[f64]) -> f64 {
    match sorted.len() {
        0 => f64::NAN,
        count if count % 2 == 1 => sorted[count / 2],
        count => (sorted[count / 2 - 1] + sorted[count / 2]) / 2.0,
    }
}

fn background_of(mut values: Vec<f64>) -> Background {
    values.retain(|value| !value.is_nan());
    values.sort_unstable_by(f64::total_cmp);
    let median = middle(&values);
    let mut distances: Vec<f64> = values.iter().map(|value| (value - median).abs()).collect();
    distances.sort_unstable_by(f64::total_cmp);
    Background {
        median,
        spread: 1.4826 * middle(&distances),
    }
}

/// Unmixes the unstained controls of `analysis` with `matrix` and says
/// where their gated events land in every result: one entry per output of
/// the matrix, and the number of events looked at. `None` when no control
/// is unstained.
///
/// `controls` are the controls given to [`auto::analyze`], in that order.
/// When the matrix has autofluorescence rows made from these same
/// controls, the figures say how well those rows fit the events they were
/// made from, not events they have never seen.
pub fn background(
    matrix: &SpilloverMatrix,
    analysis: &Analysis,
    controls: &[Control],
) -> Result<Option<(Vec<Background>, u64)>, CompError> {
    let names: Vec<&str> = analysis.detectors.iter().map(|d| d.name.as_str()).collect();
    let unmixer = Unmixer::new(matrix, &names)?;
    let mut results: Vec<Vec<f64>> = vec![Vec::new(); unmixer.output_names().len()];
    let mut events = 0;
    for (control, report) in controls.iter().zip(&analysis.controls) {
        if !matches!(report.outcome, Outcome::Unstained { .. }) {
            continue;
        }
        let mut raw: Vec<Vec<f64>> = Vec::with_capacity(unmixer.inputs().len());
        for at in unmixer.inputs() {
            let column = control
                .detectors
                .get(*at)
                .ok_or_else(|| CompError::Mismatch(format!("control {:?} lacks a detector", control.name)))?;
            let all = auto::whole(column)?;
            let mut kept = Vec::with_capacity(report.gated.count() as usize);
            auto::selected(&report.gated, |event| {
                if let Some(value) = all.get(event) {
                    kept.push(*value);
                }
            });
            raw.push(kept);
        }
        let slices: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        events += slices.first().map_or(0, |first| first.len() as u64);
        for (all, new) in results.iter_mut().zip(unmixer.apply(&slices)?) {
            all.extend(new);
        }
    }
    if events == 0 {
        return Ok(None);
    }
    Ok(Some((results.into_iter().map(background_of).collect(), events)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto::{ControlReport, Detector};
    use crate::mask::EventMask;

    const DETECTORS: usize = 4;

    /// A stained control with `events` stained events, the stain index
    /// `index` and the signature `shape` at `bright` units.
    fn report(
        name: &str,
        label: &str,
        shape: [f64; DETECTORS],
        bright: f64,
        index: f64,
        events: u64,
    ) -> ControlReport {
        let negative = vec![100.0; DETECTORS];
        let positive: Vec<f64> = shape.iter().map(|part| 100.0 + bright * part).collect();
        let primary = (0..DETECTORS)
            .max_by(|a, b| shape[*a].total_cmp(&shape[*b]))
            .unwrap();
        ControlReport {
            name: name.into(),
            label: label.into(),
            gated: EventMask::all(1_000),
            outcome: Outcome::Stain(Stain {
                primary,
                threshold: 0.0,
                positive: EventMask::from_fn(1_000, |event| event < events),
                negative: EventMask::all(1_000),
                negative_from: 0,
                matched: false,
                positive_medians: positive,
                negative_medians: negative,
                separation: index,
            }),
            notices: Vec::new(),
        }
    }

    fn analysis(controls: Vec<ControlReport>) -> Analysis {
        Analysis {
            detectors: ["A", "B", "C", "D"]
                .iter()
                .map(|name| Detector::new(*name))
                .collect(),
            controls,
            unstained: None,
        }
    }

    const PE: [f64; DETECTORS] = [0.1, 1.0, 0.4, 0.05];
    const GLOW: [f64; DETECTORS] = [1.0, 0.2, 0.1, 0.6];

    #[test]
    fn one_control_per_stain_passes_through() {
        let found = analysis(vec![
            report("a", "PE", PE, 5_000.0, 40.0, 400),
            report("b", "APC", GLOW, 5_000.0, 15.0, 400),
        ]);
        let pooled = pool(&found, &PoolOptions::default());
        assert_eq!(pooled.stains.len(), 2);
        assert_eq!(pooled.stain_controls(), found.stains());
        assert_eq!(pooled.stains[0].grade, Grade::Good);
        assert_eq!(pooled.stains[0].agreement, None);
        assert!(pooled.stains[0].reasons.is_empty());
        assert_eq!(pooled.stains[1].grade, Grade::Weak);
        assert_eq!(pooled.stains[1].reasons, vec![Reason::Dim(15.0)]);
    }

    #[test]
    fn controls_of_one_stain_are_pooled_and_the_odd_one_is_left_out() {
        let found = analysis(vec![
            report("a", "PE", PE, 4_000.0, 30.0, 300),
            report("glow", "pe", GLOW, 900.0, 25.0, 200),
            report("b", "PE ", PE, 8_000.0, 60.0, 100),
            report("dim", "PE", PE, 300.0, 12.0, 300),
        ]);
        let pooled = pool(&found, &PoolOptions::default());
        assert_eq!(pooled.stains.len(), 1);
        let stain = &pooled.stains[0];
        assert_eq!(stain.controls, vec![0, 1, 2, 3]);
        // The good controls that agree, and not the weak one beside them.
        assert_eq!(stain.used, vec![0, 2]);
        assert_eq!(stain.best, 2);
        assert_eq!(stain.grade, Grade::Good);
        assert_eq!(stain.primary, 1);
        assert_eq!(stain.stained, 400);
        assert!(stain.agreement.unwrap() > 0.999);
        // Weighted by stained events: three parts of a, one of b.
        let want = 100.0 + (3.0 * 4_000.0 + 8_000.0) / 4.0;
        assert!((stain.positive[1] - want).abs() < 1e-9);
        let glow = pooled.control(1).unwrap();
        assert!(!glow.used);
        assert!(matches!(glow.reasons.as_slice(), [Reason::Differs(alike)] if *alike < 0.5));
        let dim = pooled.control(3).unwrap();
        assert!(!dim.used);
        assert_eq!(dim.grade, Grade::Weak);
        assert_eq!(dim.reasons, vec![Reason::Dim(12.0)]);
    }

    #[test]
    fn a_crowd_of_poor_controls_does_not_outvote_two_good_ones() {
        // Five dim wells that show something else, and the stain twice.
        let mut controls: Vec<ControlReport> = (0..5)
            .map(|_| report("dim", "PE", GLOW, 300.0, 7.0, 300))
            .collect();
        controls.push(report("a", "PE", PE, 4_000.0, 30.0, 300));
        controls.push(report("b", "PE", PE, 8_000.0, 60.0, 100));
        let pooled = pool(&analysis(controls.clone()), &PoolOptions::default());
        assert_eq!(pooled.stains[0].used, vec![5, 6]);
        assert_eq!(pooled.stains[0].grade, Grade::Good);
        assert_eq!(pooled.stains[0].primary, 1);

        // One good control alone could be the odd one, so the crowd counts.
        controls.pop();
        let pooled = pool(&analysis(controls), &PoolOptions::default());
        assert_eq!(pooled.stains[0].used.len(), 1);
        assert_eq!(pooled.stains[0].grade, Grade::Poor);
    }

    #[test]
    fn poor_controls_are_not_averaged() {
        let found = analysis(vec![
            report("a", "PE", PE, 300.0, 7.0, 300),
            report("b", "PE", PE, 400.0, 9.0, 30),
        ]);
        let pooled = pool(&found, &PoolOptions::default());
        let stain = &pooled.stains[0];
        assert_eq!(stain.used, vec![1]);
        assert_eq!(stain.grade, Grade::Poor);
        assert_eq!(stain.reasons, vec![Reason::Dim(9.0), Reason::FewStained(30)]);
    }

    #[test]
    fn controls_that_do_not_agree_leave_the_best_one_and_a_doubt() {
        let found = analysis(vec![
            report("a", "PE", PE, 4_000.0, 30.0, 300),
            report("b", "PE", GLOW, 4_000.0, 45.0, 300),
        ]);
        let pooled = pool(&found, &PoolOptions::default());
        let stain = &pooled.stains[0];
        assert_eq!(stain.used, vec![1]);
        assert_eq!(stain.grade, Grade::Weak);
        assert_eq!(stain.reasons, vec![Reason::NoAgreement]);
        assert!(matches!(
            pooled.control(0).unwrap().reasons.as_slice(),
            [Reason::Differs(_)]
        ));
    }

    #[test]
    fn two_stains_in_one_detector_cannot_be_compensated() {
        let found = analysis(vec![
            report("a", "PE", PE, 4_000.0, 30.0, 300),
            report("b", "PE-CF594", PE, 4_000.0, 30.0, 300),
        ]);
        let pooled = pool(&found, &PoolOptions::default());
        assert_eq!(pooled.stains.len(), 2);
        assert!(pooled.compensation("m", BuildOptions::default()).is_err());
    }

    #[test]
    fn rows_that_overlap_widen_each_other() {
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let outputs = |list: &[&str]| list.iter().map(|s| crate::Output::new(*s)).collect::<Vec<_>>();
        let apart = SpilloverMatrix::spectral(
            "m",
            outputs(&["A", "B"]),
            names(&["A", "B", "C"]),
            vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        )
        .unwrap();
        let found = rows(&apart);
        assert!((found[0].spread.unwrap() - 1.0).abs() < 1e-12);
        assert_eq!(found[0].nearest, Some((1, 0.0)));

        // Two rows at 60 degrees: each result is 1 / sin(60) as wide.
        let close = SpilloverMatrix::spectral(
            "m",
            outputs(&["A", "B"]),
            names(&["A", "B", "C"]),
            vec![1.0, 0.0, 0.0, 0.5, 0.75f64.sqrt(), 0.0],
        )
        .unwrap();
        let found = rows(&close);
        assert!((found[1].spread.unwrap() - 1.0 / 0.75f64.sqrt()).abs() < 1e-12);
        assert!((found[1].nearest.unwrap().1 - 0.5).abs() < 1e-12);
    }

    #[test]
    fn background_is_the_median_and_the_robust_spread() {
        let found = background_of(vec![3.0, f64::NAN, -1.0, 1.0, 0.0, 2.0]);
        assert_eq!(found.median, 1.0);
        assert!((found.spread - 1.4826).abs() < 1e-12);
    }
}
