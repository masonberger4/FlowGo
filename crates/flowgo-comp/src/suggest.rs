//! Which samples of a plate look like its controls, from the light of
//! their cells alone.
//!
//! For plates whose names say nothing. [`suggest`] looks for a set of
//! samples, the *plain* ones, against which the others show **few colours
//! that many share**. That is what a plate with controls looks like: seen
//! from its unstained wells, every well with a stain has the colour of that
//! stain, and it is the same colour in each. Seen from any other wells the
//! picture falls apart: the glow of cells differs from one kind to the
//! next, and every well then differs in its own way, or in many ways.
//!
//! 1. Sets to try: the samples of each row and each column of the plate,
//!    because controls usually stand together, and for every detector the
//!    samples with the least of their light in it.
//! 2. Against each set, every sample is looked at as
//!    [`carried`](crate::carried) looks at a control: what the glow of the
//!    set cannot explain, and the direction in detector space in which the
//!    sample has the most light more. Samples whose directions agree share
//!    a colour.
//! 3. A set scores by how many samples share a colour, more for few large
//!    groups than for many small ones, and loses for samples of its own
//!    that show one. The best sets are tried again with every sample added
//!    that showed nothing. A set that was right keeps its colours.
//! 4. A colour is [clear](Colour) when its light is a good part of the
//!    light of the events that carry it and goes one way only. The rest are
//!    differences in glow, or cannot be told from them.
//!
//! # What cannot be seen
//!
//! * **Something every sample carries**, such as a live/dead dye that went
//!   into all wells. The plain samples are those without a colour that
//!   *others* have. Whether they are unstained only a person knows.
//! * **A plate without a difference**: all unstained, or all stained alike.
//!   Then there is no colour and nothing is suggested.
//! * **Several stains in one sample.** A panel's samples share its colours,
//!   and their mixtures pass for colours of their own. Such a plate is
//!   recognized by how many directions its light needs, and refused.
//! * What a colour is called. Only its detector is known.
//!
//! So a suggestion is for a person to confirm, never to act on unasked.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::autofluor::UnstainedEvents;
use crate::carried::{CarriedOptions, Glow, Reference, median_share_beyond};
use crate::error::CompError;
use crate::quality::cosine;

/// The fewest cells a sample needs to be looked at.
const FEWEST_CELLS: usize = 300;
/// A sample with fewer cells than this share of the plate's middle sample
/// is passed over: an empty well holds noise and carry-over.
const LEAST_CELLS: f64 = 0.25;
/// The fewest samples that can be compared.
const FEWEST_SAMPLES: usize = 6;
/// The fewest detectors with which colours can be told apart.
const FEWEST_DETECTORS: usize = 6;
/// The most samples the sets are tried on. Of more, some at even steps.
const TRIED_ON: usize = 200;
/// The most cells of a sample that are looked at, and of a set.
const CELLS: usize = 400;
const SET_CELLS: usize = 4_000;
/// The most directions the glow of a set is given.
const GLOW: usize = 3;
/// The rounds in finding one of them.
const GLOW_ROUNDS: usize = 60;
/// The shares of the plate that the sets with the least light in a
/// detector take.
const DIMMEST: [f64; 2] = [0.1, 0.2];
/// The best sets that are tried again with the samples that showed nothing.
const TRIED_AGAIN: usize = 24;
/// Two samples share a colour from this cosine on.
const AGREE: f64 = 0.97;
/// The fewest samples that make a shared colour, as a number and as a share
/// of the plate.
const FEWEST_ALIKE: usize = 4;
const LEAST_ALIKE: f64 = 0.06;
/// A direction is a mixture of colours when less than this is left of it
/// without them.
const MIXTURE: f64 = 0.3;
/// Groups closer than this are one colour, seen a little differently.
const SAME: f64 = 0.8;
/// How far the light must go one way, as in
/// [`LeftoverOptions::one_sided`](crate::leftover::LeftoverOptions).
const ONE_SIDED: f64 = 1.25;
/// What makes a colour clear: the share of the light of an event that is
/// its, at the middle event of the middle sample, and how one-sided it is.
const CLEAR_LIGHT: f64 = 0.15;
const CLEAR_ONE_SIDED: f64 = 10.0;
/// A colour that this share of the plate has needs less light: agreement
/// among many is evidence too.
const MANY: f64 = 0.25;
const MANY_LIGHT: f64 = 0.1;
/// A colour of fewer samples than a group needs more.
const LONE_LIGHT: f64 = 0.5;
/// Directions that hold more than this share of a sample's light count in
/// how varied it is.
const VARIETY: f64 = 0.02;
/// A sample with so many has several stains. So does the plate when this
/// share of its samples has, or when half of them come one short of it.
const SEVERAL: usize = 4;
const SEVERAL_SAMPLES: f64 = 0.1;
const NEARLY_SAMPLES: f64 = 0.5;
/// With more colours than this, the plain samples must be the largest group:
/// few of them among many colours are easily the wrong ones.
const TOLD_APART: usize = 2;
/// Unclear colours in more of the plate than this leave the plain samples
/// in doubt.
const DOUBT: f64 = 0.1;
/// A sample is plain when at most this share of its cells lies beyond 99%
/// of the set's cells along every colour, and its middle cell at most this
/// many spreads from the set's.
const PLAIN_BEYOND: f64 = 0.03;
const PLAIN_SHIFT: f64 = 1.0;

/// A sample that has a colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Coloured {
    /// The sample, by its place among those given.
    pub sample: usize,
    /// The share of its cells that carry the colour visibly.
    pub share: f64,
    /// The share of the light of those cells that is the colour's.
    pub light: f64,
    /// Other colours it carries as well, by their place in
    /// [`Suggestion::colours`].
    pub also: Vec<usize>,
}

/// A colour that samples share and the plain ones lack.
#[derive(Clone, Debug, PartialEq)]
pub struct Colour {
    /// The detector with the most of it, by its place.
    pub detector: usize,
    /// The light the glow cannot explain, as a vector of length 1.
    pub direction: Vec<f64>,
    /// The share of the light of an event that carries it.
    pub light: f64,
    /// The samples, in the order given.
    pub samples: Vec<Coloured>,
}

impl Colour {
    /// The samples to take as its controls: those with no other colour
    /// when there are at least two (or it is the only one), else all.
    pub fn controls(&self) -> Vec<&Coloured> {
        let alone: Vec<&Coloured> = self.samples.iter().filter(|s| s.also.is_empty()).collect();
        if alone.len() >= 2.min(self.samples.len()) {
            alone
        } else {
            self.samples.iter().collect()
        }
    }
}

/// Why nothing is suggested, or less than could be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doubt {
    /// Fewer than six samples have enough cells.
    FewSamples,
    /// Fewer than six detectors.
    FewDetectors,
    /// No samples share a colour that others lack.
    NoColour,
    /// Samples carry several stains at once. Their mixtures cannot be told
    /// from single stains safely, so nothing is suggested;
    /// [`Suggestion::simple`] has the samples that carry few.
    SeveralStains,
    /// The cells of the samples differ in many ways, so that those without
    /// a stain cannot be told from the others.
    MixedCells,
    /// Every sample shows a colour, or nearly so.
    NoPlain,
}

/// What [`suggest`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Suggestion {
    /// The samples without any of the colours: unstained, or with only what
    /// every sample carries. Empty when in doubt.
    pub plain: Vec<usize>,
    /// The colours, in the order they were found.
    pub colours: Vec<Colour>,
    /// The samples with too few cells to be looked at.
    pub empty: Vec<usize>,
    /// Where samples carry several stains: those with the light of one or
    /// none, among which the controls should be.
    pub simple: Vec<usize>,
    /// What stands in the way of a full answer.
    pub doubt: Option<Doubt>,
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn length(v: &[f64]) -> f64 {
    dot(v, v).sqrt()
}

fn unit(mut v: Vec<f64>) -> Vec<f64> {
    let length = length(&v);
    if length > 0.0 {
        v.iter_mut().for_each(|x| *x /= length);
    }
    v
}

fn sorted(values: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut values: Vec<f64> = values.collect();
    values.sort_unstable_by(f64::total_cmp);
    values
}

/// The quantile `p` of values in ascending order.
fn at(sorted: &[f64], p: f64) -> f64 {
    match sorted.len() {
        0 => f64::NAN,
        n => sorted[(p * (n - 1) as f64).round() as usize],
    }
}

fn rows(cells: &UnstainedEvents) -> impl Iterator<Item = &[f64]> {
    (0..cells.len()).filter_map(|event| cells.event(event))
}

/// The events of `samples` together, at most `limit` of each.
fn gather<'a>(
    samples: impl Iterator<Item = &'a UnstainedEvents>,
    detectors: &[String],
    limit: usize,
) -> Result<UnstainedEvents, CompError> {
    let mut all = UnstainedEvents::new(detectors)?.with_limit(limit);
    for cells in samples {
        let mut columns = vec![Vec::new(); detectors.len()];
        for event in rows(cells) {
            columns.iter_mut().zip(event).for_each(|(c, v)| c.push(*v));
        }
        all.push(&columns.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())?;
    }
    Ok(all)
}

/// The `count` directions that hold the most light of `cells`, every event
/// at length 1 or, when it is dim, less, and the share of the light each
/// holds.
fn leading(cells: &UnstainedEvents, count: usize) -> Vec<(Vec<f64>, f64)> {
    let m = cells.detectors().len();
    let floor = at(&sorted(rows(cells).map(length)), 0.5).max(f64::MIN_POSITIVE);
    let mut moments = vec![0.0; m * m];
    for event in rows(cells) {
        let scale = length(event).max(floor).powi(2);
        for a in 0..m {
            let x = event[a] / scale;
            for b in a..m {
                moments[a * m + b] += x * event[b];
            }
        }
    }
    for a in 0..m {
        for b in 0..a {
            moments[a * m + b] = moments[b * m + a];
        }
    }
    let all: f64 = (0..m).map(|j| moments[j * m + j]).sum();
    let mut found: Vec<(Vec<f64>, f64)> = Vec::new();
    for turn in 0..count {
        // Any start that is not perpendicular to the direction will do.
        let mut v = unit((0..m).map(|j| 1.0 + ((j * 7 + turn * 13) % 11) as f64).collect());
        let mut share = 0.0;
        for _ in 0..GLOW_ROUNDS {
            let mut next: Vec<f64> = moments.chunks(m).map(|row| dot(row, &v)).collect();
            for (known, _) in &found {
                let part = dot(&next, known);
                next.iter_mut().zip(known).for_each(|(x, k)| *x -= part * k);
            }
            share = length(&next) / all.max(f64::MIN_POSITIVE);
            v = unit(next);
        }
        found.push((v, share));
    }
    found
}

fn glow_of(cells: &UnstainedEvents) -> Glow {
    let basis = leading(cells, GLOW.min(cells.detectors().len() / 3));
    Glow::spanned(basis.iter().map(|(direction, _)| direction.as_slice()))
}

/// How many directions the light of a sample needs, counted up to four. An
/// unstained sample needs one or two, one stain and a live/dead dye at most
/// three.
fn variety(cells: &UnstainedEvents) -> usize {
    leading(cells, SEVERAL)
        .iter()
        .filter(|(_, share)| *share > VARIETY)
        .count()
}

/// What is left of `direction` without any mixture of `colours`, and how
/// many of them the nearest mixture needs.
fn beyond_mixture(direction: &[f64], colours: &[&[f64]]) -> (f64, usize) {
    let mut amounts = vec![0.0f64; colours.len()];
    let mut left = direction.to_vec();
    for _ in 0..100 {
        for (amount, colour) in amounts.iter_mut().zip(colours) {
            let next = (*amount + dot(&left, colour)).max(0.0);
            let step = next - *amount;
            *amount = next;
            left.iter_mut().zip(*colour).for_each(|(l, c)| *l -= step * c);
        }
    }
    (length(&left), amounts.iter().filter(|a| **a > 0.2).count())
}

/// What a sample showed against a set.
struct Seen {
    sample: usize,
    direction: Vec<f64>,
    light: f64,
    share: f64,
    one_sided: f64,
}

/// Looks at one of `samples`. `None` when it has no light more than the set,
/// or as much less.
fn look_at(reference: &Reference<'_>, samples: &[UnstainedEvents], sample: usize) -> Option<Seen> {
    let cells = &samples[sample];
    let look = reference.look(cells, &CarriedOptions::default())?;
    (look.one_sided > ONE_SIDED).then(|| Seen {
        sample,
        light: median_share_beyond(reference, cells, &look),
        share: look.stained.len() as f64 / cells.len() as f64,
        one_sided: look.one_sided,
        direction: look.direction,
    })
}

/// Samples that agree on a direction.
struct Group {
    direction: Vec<f64>,
    /// By their place among what was seen.
    members: Vec<usize>,
}

/// The largest group of those that agree with one of them, then the
/// largest of the rest, down to groups of `least`.
fn groups(seen: &[Seen], least: usize) -> Vec<Group> {
    let near: Vec<Vec<usize>> = seen
        .iter()
        .map(|a| {
            (0..seen.len())
                .filter(|b| cosine(&a.direction, &seen[*b].direction) >= AGREE)
                .collect()
        })
        .collect();
    let mut free = vec![true; seen.len()];
    let mut found = Vec::new();
    loop {
        let members = near
            .iter()
            .enumerate()
            .filter(|(i, _)| free[*i])
            .map(|(_, near)| near.iter().copied().filter(|j| free[*j]).collect::<Vec<usize>>())
            .reduce(|best, next| if next.len() > best.len() { next } else { best })
            .unwrap_or_default();
        if members.len() < least.max(1) {
            return found;
        }
        let mut sum = vec![0.0; seen[members[0]].direction.len()];
        for member in &members {
            free[*member] = false;
            sum.iter_mut()
                .zip(&seen[*member].direction)
                .for_each(|(s, d)| *s += d);
        }
        found.push(Group {
            direction: unit(sum),
            members,
        });
    }
}

/// The fewest samples of a plate of `samples` that make a shared colour.
fn least_alike(samples: usize) -> usize {
    FEWEST_ALIKE.max((LEAST_ALIKE * samples as f64) as usize)
}

/// The colours found so far, the clear ones apart from the rest.
struct Found {
    /// How many samples were looked at.
    plate: usize,
    colours: Vec<Colour>,
    /// Shared directions that are no clear colour, with how many samples
    /// have them.
    unclear: Vec<(Vec<f64>, usize)>,
}

impl Found {
    /// Sorts what was seen into colours. `beside` is the colour all of it
    /// was seen beside.
    fn add(&mut self, seen: &[Seen], beside: Option<usize>) {
        let least = if beside.is_some() {
            least_alike(self.plate)
        } else {
            1
        };
        for group in groups(seen, least) {
            let known: Vec<&[f64]> = self.colours.iter().map(|c| c.direction.as_slice()).collect();
            let (left, parts) = beyond_mixture(&group.direction, &known);
            // A colour already sorted, seen a little differently, or a
            // mixture of them.
            if known
                .iter()
                .copied()
                .chain(self.unclear.iter().map(|(direction, _)| direction.as_slice()))
                .any(|c| cosine(c, &group.direction) >= SAME)
                || (left < MIXTURE && parts > 1)
            {
                continue;
            }
            let middle = |of: fn(&Seen) -> f64| at(&sorted(group.members.iter().map(|m| of(&seen[*m]))), 0.5);
            let light = middle(|s| s.light);
            let count = group.members.len();
            let needed = if count as f64 >= MANY * self.plate as f64 {
                MANY_LIGHT
            } else if count >= least_alike(self.plate) {
                CLEAR_LIGHT
            } else {
                LONE_LIGHT
            };
            if middle(|s| s.one_sided) < CLEAR_ONE_SIDED {
                continue;
            }
            if light < needed {
                if count >= least_alike(self.plate) && beside.is_none() {
                    self.unclear.push((group.direction, count));
                }
                continue;
            }
            let new = self.colours.len();
            let mut samples: Vec<Coloured> = Vec::with_capacity(count);
            for member in &group.members {
                let seen = &seen[*member];
                samples.push(Coloured {
                    sample: seen.sample,
                    share: seen.share,
                    light: seen.light,
                    also: beside.into_iter().collect(),
                });
                if let Some(first) = beside
                    && let Some(first) = self.colours[first]
                        .samples
                        .iter_mut()
                        .find(|s| s.sample == seen.sample)
                {
                    first.also.push(new);
                }
            }
            samples.sort_by_key(|s| s.sample);
            let most = (0..group.direction.len())
                .max_by(|a, b| group.direction[*a].total_cmp(&group.direction[*b]))
                .unwrap_or(0);
            self.colours.push(Colour {
                detector: most,
                direction: group.direction,
                light,
                samples,
            });
        }
    }
}

/// A set of samples taken as plain, and how the plate looks from it.
struct Trial {
    set: Vec<usize>,
    seen: Vec<Seen>,
    groups: Vec<Group>,
    /// Which samples have a colour or a mixture of them.
    coloured: Vec<bool>,
    score: f64,
}

fn try_set(samples: &[UnstainedEvents], set: Vec<usize>) -> Result<Option<Trial>, CompError> {
    if set.is_empty() {
        return Ok(None);
    }
    let pool = gather(
        set.iter().map(|s| &samples[*s]),
        samples[0].detectors(),
        SET_CELLS.div_ceil(set.len()),
    )?;
    let Some(reference) = Reference::new(&pool, glow_of(&pool)) else {
        return Ok(None);
    };
    let seen: Vec<Seen> = (0..samples.len())
        .filter_map(|sample| look_at(&reference, samples, sample))
        .collect();
    let n = samples.len() as f64;
    let groups = groups(&seen, least_alike(samples.len()));
    let directions: Vec<&[f64]> = groups.iter().map(|g| g.direction.as_slice()).collect();
    let mut own = vec![false; samples.len()];
    set.iter().for_each(|s| own[*s] = true);
    let mut coloured = vec![false; samples.len()];
    if !groups.is_empty() {
        for one in &seen {
            coloured[one.sample] = beyond_mixture(&one.direction, &directions).0 < MIXTURE;
        }
        for member in groups.iter().flat_map(|g| &g.members) {
            coloured[seen[*member].sample] = true;
        }
    }
    let alike: f64 = groups
        .iter()
        .map(|g| g.members.iter().filter(|m| !own[seen[**m].sample]).count() as f64 / n)
        .map(|share| share.powf(1.5))
        .sum();
    let count = |inside: bool| {
        (0..samples.len())
            .filter(|s| coloured[*s] && own[*s] == inside)
            .count() as f64
    };
    let score = alike + (0.5 * count(false) - 3.0 * count(true)) / n;
    Ok(Some(Trial {
        set,
        seen,
        groups,
        coloured,
        score,
    }))
}

/// The sets to try.
fn sets(samples: &[UnstainedEvents], lines: &[&[String]]) -> Vec<Vec<usize>> {
    let all = 0..samples.len();
    let mut names: Vec<&String> = lines.iter().copied().flatten().collect();
    names.sort_unstable();
    names.dedup();
    let mut sets: Vec<Vec<usize>> = names
        .iter()
        .map(|name| all.clone().filter(|s| lines[*s].contains(name)).collect())
        .collect();
    let m = samples[0].detectors().len();
    let middles: Vec<Vec<f64>> = samples
        .iter()
        .map(|cells| {
            unit(
                (0..m)
                    .map(|j| at(&sorted(rows(cells).map(|e| e[j])), 0.5))
                    .collect(),
            )
        })
        .collect();
    for detector in 0..m {
        let least = |s: &usize| middles[*s].get(detector).copied().unwrap_or(0.0);
        let mut order: Vec<usize> = all.clone().collect();
        order.sort_by(|a, b| least(a).total_cmp(&least(b)));
        for share in DIMMEST {
            let mut set = order[..samples
                .len()
                .min(FEWEST_ALIKE.max((share * samples.len() as f64) as usize))]
                .to_vec();
            set.sort_unstable();
            sets.push(set);
        }
    }
    let mut known: Vec<Vec<usize>> = Vec::new();
    for set in sets {
        if set.len() >= 3 && !known.contains(&set) {
            known.push(set);
        }
    }
    known
}

/// Does `work` for each of `jobs` on all processors and keeps the order.
fn each<T: Send, J: Sync>(
    jobs: &[J],
    work: impl Fn(&J) -> Result<Option<T>, CompError> + Sync,
) -> Result<Vec<T>, CompError> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(jobs.len().max(1));
    let done: Vec<Result<Vec<(usize, T)>, CompError>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    while let Some((place, job)) = {
                        let place = next.fetch_add(1, Ordering::Relaxed);
                        jobs.get(place).map(|job| (place, job))
                    } {
                        if let Some(result) = work(job)? {
                            done.push((place, result));
                        }
                    }
                    Ok(done)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    let mut all = Vec::with_capacity(jobs.len());
    for part in done {
        all.extend(part?);
    }
    all.sort_by_key(|(place, _)| *place);
    Ok(all.into_iter().map(|(_, result)| result).collect())
}

/// The set from which the plate looks most like a plate with controls.
fn best_set(samples: &[UnstainedEvents], lines: &[&[String]]) -> Result<Option<Vec<usize>>, CompError> {
    let mut trials = each(&sets(samples, lines), |set| try_set(samples, set.clone()))?;
    trials.retain(|trial| !trial.groups.is_empty());
    trials.sort_by(|a, b| b.score.total_cmp(&a.score));
    trials.truncate(TRIED_AGAIN);
    let again = |trial: &Trial| -> Result<Option<Trial>, CompError> {
        let set = (0..samples.len()).filter(|s| !trial.coloured[*s]).collect();
        try_set(samples, set)
    };
    let totals = each(&trials, |trial| {
        let mut total = trial.score.min(1.0);
        if let Some(wider) = again(trial)? {
            total += wider.score;
            total += again(&wider)?.map_or(0.0, |widest| widest.score);
        }
        Ok(Some(total))
    })?;
    let mut best: Option<(f64, Trial)> = None;
    for (total, trial) in totals.into_iter().zip(trials) {
        if best.as_ref().is_none_or(|(most, _)| total > *most) {
            best = Some((total, trial));
        }
    }
    Ok(best.map(|(_, trial)| trial.set))
}

/// Which samples are plain, against the set they were found with.
fn plain(samples: &[UnstainedEvents], pool: &UnstainedEvents, colours: &[Colour]) -> Vec<usize> {
    let mut plain = vec![true; samples.len()];
    for colour in colours {
        let along_it = |cells: &UnstainedEvents| {
            sorted(
                rows(cells).map(|event| dot(event, &colour.direction) / length(event).max(f64::MIN_POSITIVE)),
            )
        };
        let own = along_it(pool);
        let spread = (at(&own, 0.8413) - at(&own, 0.1587)) / 2.0;
        for (plain, cells) in plain.iter_mut().zip(samples) {
            let along = along_it(cells);
            let beyond = along.iter().filter(|t| **t > at(&own, 0.99)).count() as f64 / along.len() as f64;
            *plain &= beyond <= PLAIN_BEYOND && at(&along, 0.5) - at(&own, 0.5) <= PLAIN_SHIFT * spread;
        }
    }
    (0..samples.len()).filter(|s| plain[*s]).collect()
}

/// Looks for the controls among `samples`: the cells of each, as
/// [`auto::cells_of`](crate::auto::cells_of) reads them, all in the same
/// detectors. `lines` names for each sample the row and the column it
/// stands in, in any way that is the same for its neighbours; it may be
/// empty. See the [module](self) for the method and its limits.
pub fn suggest(samples: &[UnstainedEvents], lines: &[Vec<String>]) -> Result<Suggestion, CompError> {
    let doubt = |doubt: Doubt, empty: Vec<usize>| Suggestion {
        doubt: Some(doubt),
        empty,
        ..Suggestion::default()
    };
    let Some(first) = samples.first() else {
        return Ok(doubt(Doubt::FewSamples, Vec::new()));
    };
    if lines.len() != samples.len() || samples.iter().any(|s| s.detectors() != first.detectors()) {
        return Err(CompError::Mismatch(
            "the samples differ in their detectors, or not every one has its place".into(),
        ));
    }
    let middle = at(&sorted(samples.iter().map(|s| s.len() as f64)), 0.5);
    let need = FEWEST_CELLS.max((LEAST_CELLS * middle) as usize);
    let (kept, empty): (Vec<usize>, Vec<usize>) = (0..samples.len()).partition(|s| samples[*s].len() >= need);
    if first.detectors().len() < FEWEST_DETECTORS {
        return Ok(doubt(Doubt::FewDetectors, empty));
    }
    if kept.len() < FEWEST_SAMPLES {
        return Ok(doubt(Doubt::FewSamples, empty));
    }
    let cells: Vec<UnstainedEvents> = kept
        .iter()
        .map(|s| gather(std::iter::once(&samples[*s]), first.detectors(), CELLS))
        .collect::<Result<_, _>>()?;

    let varieties: Vec<usize> = cells.iter().map(variety).collect();
    let share = |least: usize| varieties.iter().filter(|v| **v >= least).count() as f64 / cells.len() as f64;
    if share(SEVERAL) >= SEVERAL_SAMPLES || share(SEVERAL - 1) >= NEARLY_SAMPLES {
        return Ok(Suggestion {
            simple: (0..kept.len())
                .filter(|s| varieties[*s] + 1 < SEVERAL)
                .map(|s| kept[s])
                .collect(),
            ..doubt(Doubt::SeveralStains, empty)
        });
    }

    let step = kept.len().div_ceil(TRIED_ON);
    let some: Vec<usize> = (0..kept.len()).step_by(step).collect();
    let tried: Vec<UnstainedEvents> = some.iter().map(|s| cells[*s].clone()).collect();
    let places: Vec<&[String]> = some.iter().map(|s| lines[kept[*s]].as_slice()).collect();
    let Some(set) = best_set(&tried, &places)? else {
        return Ok(doubt(Doubt::NoColour, empty));
    };
    let set: Vec<usize> = set.into_iter().map(|s| some[s]).collect();
    let Some(trial) = try_set(&cells, set)? else {
        return Ok(doubt(Doubt::NoColour, empty));
    };

    let mut found = Found {
        plate: cells.len(),
        colours: Vec::new(),
        unclear: Vec::new(),
    };
    found.add(&trial.seen, None);
    if found.colours.is_empty() {
        return Ok(doubt(Doubt::NoColour, empty));
    }

    // What the samples of a colour show besides it: a colour already found,
    // or one that always comes with this one.
    let pool = gather(
        trial.set.iter().map(|s| &cells[*s]),
        first.detectors(),
        SET_CELLS.div_ceil(trial.set.len()),
    )?;
    let glow = glow_of(&pool);
    let mut place = 0;
    while place < found.colours.len() {
        let own = found.colours[place].direction.clone();
        let wider = glow.with(std::iter::once(own.as_slice()));
        if let Some(reference) = Reference::new(&pool, wider.clone()) {
            let mut rest = Vec::new();
            for member in 0..found.colours[place].samples.len() {
                let sample = found.colours[place].samples[member].sample;
                let Some(seen) = look_at(&reference, &cells, sample) else {
                    continue;
                };
                let known: Vec<usize> = (0..found.colours.len())
                    .filter(|other| {
                        let left = wider.beyond(&found.colours[*other].direction);
                        *other != place && cosine(&left, &seen.direction) >= SAME
                    })
                    .collect();
                if known.is_empty() {
                    rest.push(seen);
                } else {
                    found.colours[place].samples[member].also = known;
                }
            }
            found.add(&rest, Some(place));
        }
        place += 1;
    }
    let Found {
        mut colours, unclear, ..
    } = found;
    let unclear: usize = unclear.iter().map(|(_, samples)| samples).sum();

    let mut plain = plain(&cells, &pool, &colours);
    let largest = colours.iter().map(|c| c.samples.len()).max().unwrap_or(0);
    if colours.len() > TOLD_APART && plain.len() < largest {
        return Ok(doubt(Doubt::MixedCells, empty));
    }
    let mut doubt = None;
    if unclear as f64 > DOUBT * cells.len() as f64 {
        plain.clear();
        doubt = Some(Doubt::MixedCells);
    } else if plain.is_empty() {
        doubt = Some(Doubt::NoPlain);
    }
    for member in colours.iter_mut().flat_map(|c| &mut c.samples) {
        member.sample = kept[member.sample];
    }
    Ok(Suggestion {
        plain: plain.into_iter().map(|s| kept[s]).collect(),
        colours,
        empty,
        simple: Vec::new(),
        doubt,
    })
}
