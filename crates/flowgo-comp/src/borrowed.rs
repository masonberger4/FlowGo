//! Light of one stain in the signature of another, taken out by what the
//! brightest cells show.
//!
//! When every control of a stain also carries a second one, such as a
//! viability dye, its stained cells hold light of both. Compared with
//! unstained cells that carry neither, the second stain's light lands in the
//! first one's signature. The amount of the first stain does not suffer, but
//! that of the second does: unmixing takes light away from it in proportion
//! to the first. In the brightest cells that is more than all they hold of a
//! dye, and dead cells then read as if they had taken up none.
//!
//! The cells of one control tell the two apart. Where a detector really sees
//! the stain, cells with more of it are brighter there, by as much as its
//! signature says. Light that all cells of the control have alike belongs to
//! something else. [`give_back`] compares the brightest cells of the
//! brightest controls with the dimmer cells of the same control, per unit of
//! scatter, because larger cells have more of every light.

use crate::auto::{self, Analysis, Control};
use crate::error::CompError;
use crate::quality::{Pooled, PooledStain};

/// A stain's own detectors: those with at least this part of the light it
/// has in its strongest.
const SHINES: f64 = 0.3;
/// Controls with at least this part of the brightest one's range are asked.
const AS_BRIGHT: f64 = 0.5;
/// The brightest cells: this share of a control's.
const BRIGHTEST: f64 = 0.1;
/// The dimmer cells they are held against: this share.
const DIMMER: f64 = 0.5;
/// How low in both groups light is compared besides at the median. Dead and
/// live cells hold different amounts of a dye, and the groups may differ in
/// how many are dead.
const LOW: f64 = 0.1;
/// A signature holds borrowed light when it claims this many times the light
/// the cells gain,
const TIMES: f64 = 1.5;
/// and when what it claims beyond that is at least this part of the light
/// that the cells have there anyway. Less is within the differences between
/// cells.
const OF_USUAL: f64 = 0.15;
/// Where the cells gain this much, as a part of the peak, the stain itself
/// shines. The other stain's light would be lost in it, so these detectors
/// are not asked whether any was borrowed.
const ITS_OWN: f64 = 0.2;
/// The fewest cells of a control to compare.
const FEW: usize = 200;

/// Light that was taken out of a stain's signature.
#[derive(Clone, Debug, PartialEq)]
pub struct Borrowed {
    /// The stain, as a position in [`Pooled::stains`].
    pub stain: usize,
    /// The stain whose light it was, likewise.
    pub from: usize,
    /// The detectors concerned, as positions among the detectors, with the
    /// part of the signature's peak before and after.
    pub detectors: Vec<(usize, f64, f64)>,
    /// The controls that were asked, as positions in
    /// [`Analysis::controls`].
    pub asked: Vec<usize>,
}

/// What the cells of one control show, as parts of the light in the stain's
/// detector.
struct Shown {
    control: usize,
    /// How much brighter the brightest cells are than the dimmer ones in the
    /// stain's detector.
    range: f64,
    /// How much brighter they are in each detector asked for.
    gained: Vec<f64>,
    /// How much light the dimmer cells have there.
    usual: Vec<f64>,
}

/// Takes light of other stains out of the signatures in `pooled` where the
/// brightest cells of the stain's own controls show that it is not the
/// stain's. `controls` are those `analysis` was made from.
///
/// Only the light of a dimmer stain is looked for. A stain is left alone when
/// its cells confirm its signature, when they differ too much among
/// themselves to tell, or when its controls have too few cells.
///
/// Returns what was changed.
pub fn give_back(
    pooled: &mut Pooled,
    analysis: &Analysis,
    controls: &[Control],
) -> Result<Vec<Borrowed>, CompError> {
    let rows: Vec<Vec<f64>> = pooled.stains.iter().map(row).collect();
    let mut found = Vec::new();
    for (at, mine) in rows.iter().enumerate() {
        let stain = &pooled.stains[at];
        // The other stains that shine where this one claims light, the one
        // most of it could come from first.
        let mut others: Vec<(usize, Vec<usize>, f64)> = rows
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != at)
            .map(|(other, theirs)| {
                let own: Vec<usize> = (0..theirs.len())
                    .filter(|d| *d != stain.primary && theirs[*d] >= SHINES)
                    .collect();
                let claimed = part_of(mine, theirs, &own);
                (other, own, claimed)
            })
            .filter(|(_, own, claimed)| !own.is_empty() && *claimed > 0.0)
            .collect();
        others.sort_by(|a, b| b.2.total_cmp(&a.2));
        if others.is_empty() {
            continue;
        }
        let asked = grouped(stain, analysis, controls)?;
        let most = brightness(&asked);
        // In cells that hold no more of this stain than of the other, light
        // in the wrong place is a small part of either.
        let mut dimmer = Vec::with_capacity(others.len());
        for other in others {
            if brightness(&grouped(&pooled.stains[other.0], analysis, controls)?) < most {
                dimmer.push(other);
            }
        }
        if dimmer.is_empty() {
            continue;
        }
        let shown = compared(stain, controls, &asked)?;
        if shown.is_empty() {
            continue;
        }
        let middle = |pick: &dyn Fn(&Shown) -> &Vec<f64>| -> Vec<f64> {
            (0..mine.len())
                .map(|d| {
                    let mut values: Vec<f64> = shown.iter().map(|shown| pick(shown)[d]).collect();
                    crate::controls::median(&mut values).unwrap_or(0.0)
                })
                .collect()
        };
        let gained: Vec<f64> = middle(&|shown| &shown.gained)
            .into_iter()
            .map(|light| light.max(0.0))
            .collect();
        let usual = middle(&|shown| &shown.usual);
        let borrowed = dimmer.into_iter().find(|(other, own, _)| {
            let telling: Vec<usize> = own.iter().copied().filter(|d| gained[*d] < ITS_OWN).collect();
            let part = |light: &[f64]| part_of(light, &rows[*other], &telling);
            let (claimed, real, anyway) = (part(mine), part(&gained), part(&usual));
            claimed > TIMES * real && claimed - real > OF_USUAL * anyway
        });
        let Some((from, own, _)) = borrowed else {
            continue;
        };
        let detectors: Vec<(usize, f64, f64)> = own
            .into_iter()
            .filter(|d| gained[*d] < mine[*d])
            .map(|d| (d, mine[d], gained[d]))
            .collect();
        found.push(Borrowed {
            stain: at,
            from,
            detectors,
            asked: shown.iter().map(|shown| shown.control).collect(),
        });
    }
    for borrowed in &found {
        let stain = &mut pooled.stains[borrowed.stain];
        let peak = peak(stain);
        for (d, _, after) in &borrowed.detectors {
            stain.positive[*d] = stain.negative[*d] + after * peak;
        }
    }
    Ok(found)
}

fn peak(stain: &PooledStain) -> f64 {
    let light = stain.positive.iter().zip(&stain.negative).map(|(p, n)| p - n);
    light.fold(0.0, f64::max)
}

/// The signature of a stain as the matrix will hold it.
fn row(stain: &PooledStain) -> Vec<f64> {
    let peak = peak(stain);
    let light = stain.positive.iter().zip(&stain.negative);
    light
        .map(|(p, n)| {
            if peak > 0.0 {
                ((p - n) / peak).max(0.0)
            } else {
                0.0
            }
        })
        .collect()
}

/// How much of `theirs` the light of `mine` in the detectors `own` makes up:
/// least squares with this one row.
fn part_of(mine: &[f64], theirs: &[f64], own: &[usize]) -> f64 {
    let product = |a: &[f64], b: &[f64]| own.iter().map(|d| a[*d] * b[*d]).sum::<f64>();
    let all = product(theirs, theirs);
    if all > 0.0 {
        product(mine, theirs) / all
    } else {
        0.0
    }
}

/// A control's cells in two groups, by how much of the stain they have.
struct Groups {
    control: usize,
    /// The light of the brightest cells in the stain's detector.
    amount: f64,
    dimmer: Vec<usize>,
    brightest: Vec<usize>,
    /// The scatter of every event.
    size: Vec<f64>,
}

/// The light of the brightest cells among all these controls.
fn brightness(groups: &[Groups]) -> f64 {
    groups.iter().map(|group| group.amount).fold(0.0, f64::max)
}

/// The two groups of cells in each control behind a stain's signature.
fn grouped(stain: &PooledStain, analysis: &Analysis, controls: &[Control]) -> Result<Vec<Groups>, CompError> {
    let mut all = Vec::new();
    for at in &stain.used {
        let (Some(control), Some(report)) = (controls.get(*at), analysis.controls.get(*at)) else {
            continue;
        };
        let light = auto::whole(&control.detectors[stain.primary])?;
        let size = match &control.scatter {
            Some([_, side]) => auto::whole(side)?,
            None => vec![1.0; light.len()],
        };
        let mut cells: Vec<(usize, f64)> = Vec::with_capacity(report.gated.count() as usize);
        auto::selected(&report.gated, |cell| {
            let value = light[cell] / size[cell];
            if size[cell] > 0.0 && value.is_finite() {
                cells.push((cell, value));
            }
        });
        if cells.len() < FEW {
            continue;
        }
        cells.sort_by(|a, b| a.1.total_cmp(&b.1));
        let dim = (cells.len() as f64 * DIMMER) as usize;
        let bright = cells.len() - (cells.len() as f64 * BRIGHTEST) as usize;
        let of = |part: &[(usize, f64)]| part.iter().map(|(cell, _)| *cell).collect::<Vec<usize>>();
        let (dimmer, brightest) = (of(&cells[..dim]), of(&cells[bright..]));
        // Controls are ranked by light, not by light per size: in a bright
        // cell the light of its own counts least.
        let mut amounts: Vec<f64> = brightest.iter().map(|cell| light[*cell]).collect();
        all.push(Groups {
            control: *at,
            amount: crate::controls::median(&mut amounts).unwrap_or(0.0),
            dimmer,
            brightest,
            size,
        });
    }
    Ok(all)
}

/// What the brightest of these controls show.
fn compared(stain: &PooledStain, controls: &[Control], groups: &[Groups]) -> Result<Vec<Shown>, CompError> {
    let most = brightness(groups);
    let mut all = Vec::new();
    for group in groups {
        if group.amount <= 0.0 || group.amount < AS_BRIGHT * most {
            continue;
        }
        let mut shown = Shown {
            control: group.control,
            range: 0.0,
            gained: Vec::new(),
            usual: Vec::new(),
        };
        for (d, column) in controls[group.control].detectors.iter().enumerate() {
            let light = auto::whole(column)?;
            let sorted = |cells: &[usize]| {
                let mut values: Vec<f64> = cells
                    .iter()
                    .map(|cell| light[*cell] / group.size[*cell])
                    .filter(|value| !value.is_nan())
                    .collect();
                values.sort_unstable_by(f64::total_cmp);
                values
            };
            let (dim, lit) = (sorted(&group.dimmer), sorted(&group.brightest));
            let more = |share| auto::quantile(&lit, share) - auto::quantile(&dim, share);
            if d == stain.primary {
                shown.range = more(0.5);
            }
            shown.gained.push(more(LOW).max(more(0.5)));
            shown.usual.push(auto::quantile(&dim, 0.5));
        }
        if shown.range > 0.0 {
            let range = shown.range;
            let parts = shown.gained.iter_mut().chain(&mut shown.usual);
            parts.for_each(|light| *light /= range);
            all.push(shown);
        }
    }
    Ok(all)
}
