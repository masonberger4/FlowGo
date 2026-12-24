//! The signature of a dim stain that every cell carries.
//!
//! [`auto::analyze`] finds a stain by its bright
//! events: those above nearly all unstained events in one detector. A
//! viability dye breaks that rule. Every cell takes up a little of it, few
//! take up much, and where it shines the cells glow too, so a well with the
//! dye alone looks no brighter than an unstained one. Left out of the
//! matrix, its light is shared out among the other stains.
//!
//! What tells the dye from the glow is its colour, not its brightness.
//! [`find`] therefore
//!
//! 1. takes out of every event what the autofluorescence signatures of the
//!    unstained cells ([`AfModel`]) can explain;
//! 2. compares what is left in a control with what is left in the unstained
//!    events, and takes the direction in detector space in which the
//!    control has the most light more;
//! 3. measures every event along that direction, where the glow counts for
//!    nothing, and asks there what `analyze` asks in a detector: do enough
//!    events lie above nearly all unstained ones?
//! 4. keeps the controls of one stain whose directions agree, when they are
//!    the majority, and pools them.
//!
//! The fourth step is what makes the result safe. The glow of cells differs
//! a little from day to day, so an unstained well too has a direction in
//! which it has more light than the others; but that direction is another
//! one in every well, while that of a dye is the same.
//!
//! # What the signature is
//!
//! Only the part of a signature that the autofluorescence signatures cannot
//! make up is seen this way. The rest cannot be measured from cells whose
//! glow varies, and it does not matter to the other stains: with the
//! autofluorescence rows in the matrix, least squares gives every other
//! stain and the dye itself the same result whatever that rest is. It only
//! moves light between the dye's row and the autofluorescence results. The
//! rest is taken from how the stained events of a control differ from its
//! own dimmer ones, which comes close, and changed as little as it takes to
//! have no detector below zero, because a dye cannot take light away. So use such a signature in a
//! matrix that has the rows of the same [`AfModel`], and nowhere else.

use crate::auto::{self, Analysis, Control, Outcome};
use crate::autofluor::{AfModel, UnstainedEvents};
use crate::error::CompError;
use crate::quality::cosine;

/// The most events of a control that are looked at, at even steps.
const CONTROL_EVENTS: usize = 5_000;
/// The most unstained events that are looked at, at even steps.
const UNSTAINED_EVENTS: usize = 40_000;
/// The most rounds in finding a direction, and in lifting a signature.
const ROUNDS: usize = 2_000;
/// A round that changes a unit vector by less than this is the last.
const STILL: f64 = 1e-12;

/// Choices in finding a dim stain. The first four mean what they mean in
/// [`AutoOptions`](crate::auto::AutoOptions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarriedOptions {
    /// An event counts as stained when it lies further along the stain's
    /// direction than this share of the unstained events. Default 0.995.
    pub unstained_quantile: f64,
    /// The share of a control's events that must be stained. Default 0.02.
    pub min_positive_fraction: f64,
    /// The share of the stained events, from the brightest, that the stain
    /// index is taken from. Default 0.5.
    pub brightest: f64,
    /// The fewest events, and the fewest stained events, of a control.
    /// Default 20.
    pub min_events: usize,
    /// Two controls agree when the cosine between their directions is at
    /// least this. Default 0.97.
    pub agree: f64,
}

impl Default for CarriedOptions {
    fn default() -> Self {
        CarriedOptions {
            unstained_quantile: 0.995,
            min_positive_fraction: 0.02,
            brightest: 0.5,
            min_events: 20,
            agree: 0.97,
        }
    }
}

/// What one control showed.
#[derive(Clone, Debug, PartialEq)]
pub struct CarriedControl {
    /// The control, as a position in [`Analysis::controls`].
    pub control: usize,
    /// Its stained events, counted among all its gated events.
    pub stained: u64,
    /// Its stain index along its own direction.
    pub index: f64,
    /// How alike its direction is to the stain's, as a cosine.
    pub agreement: f64,
    /// Whether it went into the signature.
    pub used: bool,
}

/// A dim stain found in one or more controls.
#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    /// The controls that showed more light than unstained events, in the
    /// order given. The others are not listed.
    pub controls: Vec<CarriedControl>,
    /// What the stain adds in every detector, in the units of the
    /// detectors: at the median of the stained events that were used.
    pub signal: Vec<f64>,
    /// The part of the signature the autofluorescence cannot make up, as a
    /// vector of length 1.
    pub direction: Vec<f64>,
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn unit(mut v: Vec<f64>) -> Option<Vec<f64>> {
    let length = dot(&v, &v).sqrt();
    if !(length > 0.0 && length.is_finite()) {
        return None;
    }
    v.iter_mut().for_each(|x| *x /= length);
    Some(v)
}

/// The value below which the share `p` of `values` lies; `values` are
/// reordered.
fn quantile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_unstable_by(f64::total_cmp);
    values[(p * (values.len() - 1) as f64).round() as usize]
}

/// The space the autofluorescence signatures span, as perpendicular unit
/// vectors.
#[derive(Clone, Debug)]
pub(crate) struct Glow(Vec<Vec<f64>>);

impl Glow {
    pub(crate) fn of(model: &AfModel) -> Glow {
        Glow::spanned(
            model
                .signatures()
                .iter()
                .map(|signature| signature.signal.as_slice()),
        )
    }

    /// The space that `signatures` span.
    pub(crate) fn spanned<'a>(signatures: impl Iterator<Item = &'a [f64]>) -> Glow {
        Glow(Vec::new()).with(signatures)
    }

    /// The space of this glow and of `more` signatures together.
    pub(crate) fn with<'a>(&self, more: impl Iterator<Item = &'a [f64]>) -> Glow {
        let mut basis = self.0.clone();
        for signal in more {
            let Some(row) = unit(signal.to_vec()) else {
                continue;
            };
            let mut left = row;
            // Twice, so that rounding leaves nothing of the earlier ones.
            for _ in 0..2 {
                for known in &basis {
                    let share = dot(&left, known);
                    left.iter_mut().zip(known).for_each(|(x, k)| *x -= share * k);
                }
            }
            if dot(&left, &left) > 1e-12
                && let Some(new) = unit(left)
            {
                basis.push(new);
            }
        }
        Glow(basis)
    }

    /// What the glow cannot make up of `signal`.
    pub(crate) fn beyond(&self, signal: &[f64]) -> Vec<f64> {
        let mut left = signal.to_vec();
        self.take_out(&mut left);
        left
    }

    /// Takes out of `event` what the glow can explain.
    fn take_out(&self, event: &mut [f64]) {
        for known in &self.0 {
            let share = dot(event, known);
            event.iter_mut().zip(known).for_each(|(x, k)| *x -= share * k);
        }
    }

    /// The part of `v` the glow can explain.
    fn part(&self, v: &[f64]) -> Vec<f64> {
        let mut part = vec![0.0; v.len()];
        for known in &self.0 {
            let share = dot(v, known);
            part.iter_mut().zip(known).for_each(|(x, k)| *x += share * k);
        }
        part
    }

    /// The vector nearest to `seen` that has nothing below zero and is
    /// `direction` once the glow is taken out: Dykstra's alternating
    /// projections between the two conditions. Where no vector meets both, a
    /// close one.
    fn lift(&self, direction: &[f64], seen: &[f64]) -> Vec<f64> {
        let part = self.part(seen);
        let mut lifted: Vec<f64> = direction.iter().zip(part).map(|(d, p)| d + p).collect();
        let mut owed = vec![0.0; direction.len()];
        for _ in 0..ROUNDS {
            let mut above = Vec::with_capacity(lifted.len());
            for (x, p) in lifted.iter().zip(owed.iter_mut()) {
                let y = (x + *p).max(0.0);
                *p += x - y;
                above.push(y);
            }
            let part = self.part(&above);
            let mut moved = 0.0f64;
            for ((x, d), a) in lifted.iter_mut().zip(direction).zip(part) {
                moved = moved.max((d + a - *x).abs());
                *x = d + a;
            }
            if moved < STILL {
                break;
            }
        }
        lifted.iter_mut().for_each(|x| *x = x.max(0.0));
        lifted
    }
}

/// What the autofluorescence signatures of `model` cannot make up of
/// `signal`, a value for each of the model's detectors.
pub fn beyond_glow(model: &AfModel, signal: &[f64]) -> Vec<f64> {
    Glow::of(model).beyond(signal)
}

/// The mean of `r rᵀ` over events, where `r` is what the glow leaves of an
/// event after it was scaled to length 1, or by `floor` when it is dimmer.
fn moments<'a>(events: impl Iterator<Item = &'a [f64]>, glow: &Glow, floor: f64, m: usize) -> Vec<f64> {
    let mut sum = vec![0.0; m * m];
    let mut count = 0u64;
    let mut left = vec![0.0; m];
    for event in events {
        let scale = dot(event, event).sqrt().max(floor);
        left.iter_mut().zip(event).for_each(|(l, v)| *l = v / scale);
        glow.take_out(&mut left);
        for a in 0..m {
            for b in a..m {
                sum[a * m + b] += left[a] * left[b];
            }
        }
        count += 1;
    }
    let count = count.max(1) as f64;
    for a in 0..m {
        for b in a..m {
            sum[a * m + b] /= count;
            sum[b * m + a] = sum[a * m + b];
        }
    }
    sum
}

/// The direction in which `theirs` exceeds `ours` the most: the leading
/// eigenvector of their difference, by power iteration. `None` when it
/// exceeds in none.
fn most_more(theirs: &[f64], ours: &[f64], m: usize) -> Option<Vec<f64>> {
    // `ours` has no negative eigenvalue, so with its trace added to the
    // diagonal the difference has none either.
    let shift: f64 = (0..m).map(|j| ours[j * m + j]).sum();
    let more = |j: usize| theirs[j * m + j] - ours[j * m + j];
    let start = (0..m).max_by(|a, b| more(*a).total_cmp(&more(*b)))?;
    let times = |v: &[f64], shift: f64| -> Vec<f64> {
        (0..m)
            .map(|a| {
                let row = a * m..(a + 1) * m;
                dot(&theirs[row.clone()], v) - dot(&ours[row], v) + shift * v[a]
            })
            .collect()
    };
    let mut direction = vec![0.0; m];
    direction[start] = 1.0;
    for _ in 0..ROUNDS {
        let next = unit(times(&direction, shift))?;
        let moved = next
            .iter()
            .zip(&direction)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        direction = next;
        if moved < STILL {
            break;
        }
    }
    (dot(&times(&direction, 0.0), &direction) > 0.0).then_some(direction)
}

/// Unstained events, and the light that is already explained: what the
/// events of a sample are held against.
pub(crate) struct Reference<'a> {
    plain: Vec<&'a [f64]>,
    glow: Glow,
    /// The length of an unstained event in the middle of the dimmest and
    /// the brightest.
    floor: f64,
    moments: Vec<f64>,
}

/// A sample along the direction in which it has the most light more than
/// the unstained events, once the explained light is taken out.
pub(crate) struct Look {
    moments: Vec<f64>,
    pub(crate) direction: Vec<f64>,
    /// How far every event of the sample lies along the direction.
    along: Vec<f64>,
    /// The median and the spread of the unstained events along it.
    middle: f64,
    spread: f64,
    /// The events beyond this lie further than nearly all unstained ones.
    threshold: f64,
    /// Those of the sample that do.
    pub(crate) stained: Vec<f64>,
    /// How far they lie beyond the threshold, all together, over how far
    /// the others lie beyond nearly all unstained ones the other way. Near
    /// 1 for noise, which goes both ways.
    pub(crate) one_sided: f64,
}

impl<'a> Reference<'a> {
    /// `None` when there are no unstained events with light, or when the
    /// explained light takes up every direction there is.
    pub(crate) fn new(unstained: &'a UnstainedEvents, glow: Glow) -> Option<Reference<'a>> {
        let m = unstained.detectors().len();
        if unstained.is_empty() || glow.0.len() >= m {
            return None;
        }
        let step = unstained.len().div_ceil(UNSTAINED_EVENTS);
        let plain: Vec<&[f64]> = (0..unstained.len())
            .step_by(step)
            .filter_map(|at| unstained.event(at))
            .collect();
        let mut lengths: Vec<f64> = plain.iter().map(|event| dot(event, event).sqrt()).collect();
        let floor = quantile(&mut lengths, 0.5);
        if floor.is_nan() || floor <= 0.0 {
            return None;
        }
        let moments = moments(plain.iter().copied(), &glow, floor, m);
        Some(Reference {
            plain,
            glow,
            floor,
            moments,
        })
    }

    /// The direction in which samples with these moments have the most
    /// light more than the unstained events.
    pub(crate) fn most_more(&self, theirs: &[f64]) -> Option<Vec<f64>> {
        most_more(theirs, &self.moments, self.detectors())
    }

    fn detectors(&self) -> usize {
        self.plain.first().map_or(0, |event| event.len())
    }

    /// Looks at the events of one sample. `None` when too few of them lie
    /// beyond nearly all unstained ones.
    pub(crate) fn look(&self, events: &UnstainedEvents, options: &CarriedOptions) -> Option<Look> {
        if events.len() < options.min_events {
            return None;
        }
        let rows = || (0..events.len()).filter_map(|at| events.event(at));
        let theirs = moments(rows(), &self.glow, self.floor, self.detectors());
        let mut direction = self.most_more(&theirs)?;
        let mut along: Vec<f64> = rows().map(|event| dot(event, &direction)).collect();
        if along.iter().sum::<f64>() < 0.0 {
            direction.iter_mut().for_each(|x| *x = -*x);
            along.iter_mut().for_each(|x| *x = -*x);
        }
        let mut reference: Vec<f64> = self.plain.iter().map(|event| dot(event, &direction)).collect();
        let threshold = quantile(&mut reference, options.unstained_quantile);
        let middle = quantile(&mut reference, 0.5);
        let spread = (quantile(&mut reference, 0.8413) - quantile(&mut reference, 0.1587)) / 2.0;
        let stained: Vec<f64> = along.iter().copied().filter(|t| *t > threshold).collect();
        let share = stained.len() as f64 / along.len() as f64;
        if stained.len() < options.min_events || share < options.min_positive_fraction || spread <= 0.0 {
            return None;
        }
        let other_end = quantile(&mut reference, 1.0 - options.unstained_quantile);
        let further: f64 = stained.iter().map(|t| t - threshold).sum();
        let other_way: f64 = along.iter().map(|t| (other_end - t).max(0.0)).sum();
        let one_sided = further / other_way;
        Some(Look {
            moments: theirs,
            direction,
            along,
            middle,
            spread,
            threshold,
            stained,
            one_sided,
        })
    }
}

/// Of the events of a sample beyond the threshold of `look`: how much of an
/// event's light the reference cannot explain, as a share of its length, at
/// the median event.
pub(crate) fn median_share_beyond(reference: &Reference<'_>, events: &UnstainedEvents, look: &Look) -> f64 {
    let mut shares: Vec<f64> = (0..events.len())
        .filter_map(|at| events.event(at))
        .zip(&look.along)
        .filter(|(_, along)| **along > look.threshold)
        .map(|(event, _)| {
            let left = reference.glow.beyond(event);
            (dot(&left, &left) / dot(event, event)).sqrt()
        })
        .collect();
    quantile(&mut shares, 0.5)
}

/// One control along its own direction.
struct Shown {
    control: usize,
    moments: Vec<f64>,
    direction: Vec<f64>,
    stained: u64,
    index: f64,
    /// How far its brighter stained events lie along the direction.
    amount: f64,
    /// How those events differ in every detector from the dimmer half of
    /// the control, per unit along the direction.
    seen: Vec<f64>,
}

/// Looks for one stain in the controls at `positions` of `analysis`, which
/// all carry it and nothing else. See the [module](self) for the method.
///
/// `controls` are those given to [`auto::analyze`], in that order,
/// `unstained` the unstained events and `model` the autofluorescence
/// signatures found in them. `Ok(None)` when no control has more light than
/// the unstained events in a way that repeats: of several controls at least
/// two must agree, and more than half of those that show something.
pub fn find(
    analysis: &Analysis,
    controls: &[Control],
    positions: &[usize],
    unstained: &UnstainedEvents,
    model: &AfModel,
    options: &CarriedOptions,
) -> Result<Option<Carried>, CompError> {
    let names: Vec<String> = analysis.detectors.iter().map(|d| d.name.clone()).collect();
    if model.detectors() != names || unstained.detectors() != names {
        return Err(CompError::Mismatch(
            "the autofluorescence was not found over the detectors of these controls".into(),
        ));
    }
    let m = names.len();
    let Some(reference) = Reference::new(unstained, Glow::of(model)) else {
        return Ok(None);
    };

    let mut shown: Vec<Shown> = Vec::new();
    for at in positions {
        let (Some(control), Some(report)) = (controls.get(*at), analysis.controls.get(*at)) else {
            return Err(CompError::Invalid(format!("there is no control {at}")));
        };
        if matches!(report.outcome, Outcome::Unstained { .. }) || control.detectors.len() != m {
            continue;
        }
        let mut raw = Vec::with_capacity(m);
        for column in &control.detectors {
            let all = auto::whole(column)?;
            let mut kept = Vec::with_capacity(report.gated.count() as usize);
            auto::selected(&report.gated, |event| kept.extend(all.get(event)));
            raw.push(kept);
        }
        let mut events = UnstainedEvents::new(&names)?.with_limit(CONTROL_EVENTS);
        events.push(&raw.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())?;
        let Some(look) = reference.look(&events, options) else {
            continue;
        };
        let rows = || (0..events.len()).filter_map(|at| events.event(at));
        let Look {
            moments,
            direction,
            along,
            middle,
            spread,
            threshold,
            mut stained,
            ..
        } = look;
        let share = stained.len() as f64 / along.len() as f64;
        let cut = quantile(&mut stained, 1.0 - options.brightest);
        stained.retain(|t| *t >= cut);
        let amount = quantile(&mut stained, 0.5) - middle;
        let half = quantile(&mut along.clone(), 0.5);
        let mut seen: Vec<f64> = (0..m)
            .map(|j| {
                let pick = |keep: &dyn Fn(f64) -> bool| {
                    let mut values: Vec<f64> = rows()
                        .zip(&along)
                        .filter(|(_, t)| keep(**t))
                        .map(|(event, _)| event[j])
                        .collect();
                    quantile(&mut values, 0.5)
                };
                pick(&|t| t > threshold && t >= cut) - pick(&|t| t < half)
            })
            .collect();
        let along_it = dot(&seen, &direction);
        if along_it > 0.0 {
            seen.iter_mut().for_each(|x| *x /= along_it);
        } else {
            seen.fill(0.0);
        }
        shown.push(Shown {
            control: *at,
            moments,
            direction,
            stained: (share * report.gated.count() as f64).round() as u64,
            index: amount / (2.0 * spread),
            amount,
            seen,
        });
    }

    // The control most others agree with; among equals the one with the
    // higher index, and among those the one given first.
    let agrees = |a: usize, b: usize| cosine(&shown[a].direction, &shown[b].direction) >= options.agree;
    let partners = |at: usize| (0..shown.len()).filter(|b| *b != at && agrees(at, *b)).count();
    let Some(anchor) = (0..shown.len()).max_by(|a, b| {
        partners(*a)
            .cmp(&partners(*b))
            .then(shown[*a].index.total_cmp(&shown[*b].index))
            .then(b.cmp(a))
    }) else {
        return Ok(None);
    };
    let used: Vec<usize> = (0..shown.len())
        .filter(|at| *at == anchor || agrees(*at, anchor))
        .collect();
    if positions.len() > 1 && (used.len() < 2 || 2 * used.len() <= shown.len()) {
        return Ok(None);
    }
    let mut together = vec![0.0; m * m];
    for at in &used {
        for (sum, value) in together.iter_mut().zip(&shown[*at].moments) {
            *sum += value / used.len() as f64;
        }
    }
    let Some(mut direction) = reference.most_more(&together) else {
        return Ok(None);
    };
    if dot(&direction, &shown[anchor].direction) < 0.0 {
        direction.iter_mut().for_each(|x| *x = -*x);
    }
    let mut amounts: Vec<f64> = used.iter().map(|at| shown[*at].amount).collect();
    let amount = quantile(&mut amounts, 0.5);
    let seen: Vec<f64> = (0..m)
        .map(|j| {
            let mut values: Vec<f64> = used.iter().map(|at| shown[*at].seen[j]).collect();
            quantile(&mut values, 0.5)
        })
        .collect();
    let signal: Vec<f64> = reference
        .glow
        .lift(&direction, &seen)
        .iter()
        .map(|x| x * amount)
        .collect();
    if !signal.iter().any(|x| *x > 0.0) {
        return Ok(None);
    }
    Ok(Some(Carried {
        controls: shown
            .iter()
            .enumerate()
            .map(|(at, control)| CarriedControl {
                control: control.control,
                stained: control.stained,
                index: control.index,
                agreement: cosine(&control.direction, &direction),
                used: used.contains(&at),
            })
            .collect(),
        signal,
        direction,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glow() -> (AfModel, Glow) {
        let names: Vec<String> = (0..4).map(|j| format!("D{j}")).collect();
        let mut events = UnstainedEvents::new(&names).unwrap();
        let row = |scale: f64| [scale, 2.0 * scale, scale, 0.0];
        let columns: Vec<Vec<f64>> = (0..4)
            .map(|j| (1..200).map(|i| row(f64::from(i))[j]).collect())
            .collect();
        let slices: Vec<&[f64]> = columns.iter().map(Vec::as_slice).collect();
        events.push(&slices).unwrap();
        let model = AfModel::discover(&events, &Default::default()).unwrap();
        let glow = Glow::of(&model);
        (model, glow)
    }

    #[test]
    fn a_lifted_signature_has_no_light_below_zero_and_keeps_its_direction() {
        let (_, glow) = glow();
        let dye = [0.2, 1.0, 0.9, 0.3];
        let mut direction = dye.to_vec();
        glow.take_out(&mut direction);
        let direction = unit(direction).unwrap();
        assert!(direction.iter().any(|x| *x < 0.0));
        // With nothing seen, the smallest that will do: a detector at zero.
        let smallest = glow.lift(&direction, &[0.0; 4]);
        assert!(smallest.iter().any(|x| *x < 1e-9));
        // With the dye itself seen, the dye.
        let along = dot(&dye, &direction);
        let whole = glow.lift(&direction, &dye.map(|x| x / along));
        assert!(cosine(&whole, &dye) > 0.99, "{whole:?}");
        for lifted in [smallest, whole] {
            assert!(lifted.iter().all(|x| *x >= 0.0));
            let mut again = lifted.clone();
            glow.take_out(&mut again);
            assert!(cosine(&again, &direction) > 1.0 - 1e-9);
        }
    }

    #[test]
    fn the_direction_with_the_most_more_is_found_and_its_absence_said() {
        let ours = [1.0, 0.0, 0.0, 5.0];
        let theirs = [3.0, 0.0, 0.0, 6.0];
        let found = most_more(&theirs, &ours, 2).unwrap();
        assert!((found[0].abs() - 1.0).abs() < 1e-6, "{found:?}");
        assert!(most_more(&ours, &theirs, 2).is_none());
    }
}
