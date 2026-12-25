//! Reading a dye in cells that are too bright for the instrument in another
//! stain, on the dye's own detectors.
//!
//! A cell that is off scale in some detectors shows less light there than it
//! gives off. Its color no longer looks like its stain, least squares makes
//! up the difference with the other rows, and the amounts of the other dyes
//! come out wrong by many times what the cell holds, mostly far below zero.
//! Leaving the detectors that are off scale out of the fit does not help
//! either: with so much stain, a hundredth of an error in its row is more
//! light than the dye gives off.
//!
//! What still tells the dye are the detectors in which the dye shines and
//! the bright stain does not. [`read`] finds them from the cells themselves,
//! as the row of the stain is not exact enough: a detector is out when its
//! reading grows with the stain by more than the cell's usual light there.
//! From the detectors left, a weighted sum is taken that gives back the
//! unmixed dye of the cells on scale, whose dye is known. The sum is shifted
//! by a share of the cell's size so that the line between live and dead
//! cells, which is an amount of dye per size, parts the cells on scale as
//! well as it can. It is a reading for telling live from dead, not an amount
//! of dye to report.
//!
//! The unmixed values themselves are not touched.

use crate::linalg::invert;
use crate::matrix::SpilloverMatrix;
use crate::work::is_autofluorescence;

/// A detector takes part when the dye's row holds at least this much there.
const DYE_LIGHT: f64 = 0.3;
/// The stain's light a detector may take on, as a multiple of what cells on
/// scale usually read there, in a cell brighter than [`BRIGHT`] of those off
/// scale.
const MOST_LEAK: f64 = 1.25;
const BRIGHT: f64 = 0.95;
/// A detector that is itself off scale in more of these cells is left out.
const OFF_ITSELF: f64 = 0.01;
/// How low in a group of cells the light is taken that the stain adds to all
/// of them: the cells differ in dye and in light of their own.
const LEAST_LIT: f64 = 0.1;
/// The fewest cells of a group to learn from.
const FEW: usize = 100;
/// The least mean share of live and of dead cells on scale that must land on
/// their side.
const LEAST_AGREEMENT: f64 = 0.8;
/// Without dead cells to learn from, live cells below this percentile of
/// their own light are live.
const LIVE_LIGHT: f64 = 0.995;
/// Places tried for the line.
const PLACES: usize = 300;
/// Cells with more light per size than this share of them are left out of the
/// fit of the weights: with next to no scatter, a few of them would decide it.
const FITTED: f64 = 0.99;
/// How strongly the weights are held back, as a share of the detectors' mean
/// square. Detectors of one dye look much alike, and without it the fit sets
/// large weights of opposite sign against each other, other ones with other
/// cells.
const HELD_BACK: f64 = 0.003;

/// Cells as rows of detector values, with the size each is measured by.
#[derive(Clone, Debug, Default)]
pub struct Cells {
    /// The light of each cell in every detector of the matrix, cell by cell.
    pub light: Vec<f64>,
    /// The scatter of each cell. Cells without a positive one are not used.
    pub size: Vec<f64>,
}

/// Cells on scale, whose dye is known.
#[derive(Clone, Debug, Default)]
pub struct KnownCells {
    /// Their light and size.
    pub cells: Cells,
    /// The unmixed dye of each.
    pub dye: Vec<f64>,
    /// Whether each is alive.
    pub live: Vec<bool>,
}

/// How to read a dye without the detectors a bright stain reaches.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// The detectors read, as positions in the matrix, and what each counts.
    pub weights: Vec<(usize, f64)>,
    /// What each unit of the cell's size adds.
    pub per_size: f64,
    /// The mean of the shares of live and of dead cells on scale that the
    /// reading puts on their side of the line. Nothing when there were too
    /// few dead cells to tell.
    pub agreement: Option<f64>,
}

/// The detectors by which cells too bright in a stain are told, and the
/// stains, as positions in the matrix.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TooBright {
    /// The detectors, the one most cells are off scale in first.
    pub detectors: Vec<usize>,
    /// The stains that shine most in them.
    pub stains: Vec<usize>,
}

impl KnownCells {
    /// Keeps the half of the cells with the least of the bright stains.
    /// `amounts` says how much each cell has. `detectors` is how many values
    /// of light a cell has.
    pub fn keep_dimmest(&mut self, detectors: usize, amounts: &[f64]) {
        let most = at_share(&mut amounts.to_vec(), 0.5);
        let mut kept = KnownCells::default();
        for cell in (0..self.dye.len()).filter(|&cell| amounts[cell] <= most) {
            kept.cells
                .light
                .extend_from_slice(self.cells.row(detectors, cell));
            kept.cells.size.push(self.cells.size[cell]);
            kept.dye.push(self.dye[cell]);
            kept.live.push(self.live[cell]);
        }
        *self = kept;
    }
}

impl Cells {
    fn row(&self, detectors: usize, cell: usize) -> &[f64] {
        &self.light[cell * detectors..(cell + 1) * detectors]
    }

    fn usable(&self, cell: usize) -> bool {
        self.size[cell] > 0.0 && self.size[cell].is_finite()
    }
}

/// The value at a share of `values`, which are put in order.
fn at_share(values: &mut [f64], share: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let at = ((values.len() - 1) as f64 * share).round() as usize;
    *values.select_nth_unstable_by(at, f64::total_cmp).1
}

/// The fewest detectors that tell nearly all cells off scale. `marks` holds
/// one entry per such cell: whether it is off scale in each detector. Cells
/// off scale in a detector where the dye itself or the cells' own light shines
/// most are not counted: their dye is what they read.
pub fn too_bright(matrix: &SpilloverMatrix, dye: usize, marks: &[Vec<bool>]) -> TooBright {
    let brightest = |detector: usize| {
        (0..matrix.outputs().len()).max_by(|&a, &b| {
            let light = |output| matrix.value(output, detector).unwrap_or(0.0);
            light(a).total_cmp(&light(b))
        })
    };
    let mut found = TooBright::default();
    let mut left: Vec<&Vec<bool>> = marks.iter().collect();
    let least = marks.len().div_ceil(100).max(1);
    while left.len() >= least {
        let count = |detector: &usize| left.iter().filter(|marks| marks[*detector]).count();
        let Some(most) = (0..matrix.detectors().len())
            .rev()
            .max_by_key(count)
            .filter(|most| count(most) >= least)
        else {
            break;
        };
        left.retain(|marks| !marks[most]);
        match brightest(most) {
            Some(stain) if stain != dye && !matrix.outputs().get(stain).is_some_and(is_autofluorescence) => {
                found.detectors.push(most);
                if !found.stains.contains(&stain) {
                    found.stains.push(stain);
                }
            }
            _ => {}
        }
    }
    found
}

/// The detectors of the dye that the light of the bright stain leaves alone.
fn own_detectors(
    matrix: &SpilloverMatrix,
    dye: usize,
    off: &Cells,
    marks: &[Vec<bool>],
    on: &Cells,
) -> Vec<usize> {
    let count = matrix.detectors().len();
    let usable: Vec<usize> = (0..off.size.len()).filter(|&cell| off.usable(cell)).collect();
    if usable.len() < 2 {
        return Vec::new();
    }
    let never: Vec<bool> = (0..count)
        .map(|d| {
            let itself = marks.iter().filter(|marks| marks[d]).count();
            itself as f64 <= OFF_ITSELF * marks.len() as f64
        })
        .collect();
    let per_size = |cells: &Cells, cell: usize, d: usize| cells.row(count, cell)[d] / cells.size[cell];
    let usual: Vec<f64> = (0..count)
        .map(|d| {
            let mut values: Vec<f64> = (0..on.size.len())
                .filter(|&cell| on.usable(cell))
                .map(|cell| per_size(on, cell, d))
                .collect();
            at_share(&mut values, 0.5)
        })
        .collect();
    let column = |d: usize| -> Vec<f64> { usable.iter().map(|&cell| per_size(off, cell, d)).collect() };
    // The detector on scale in which these cells stand out most says how much
    // of the stain each holds. Where the stain reaches no detector on scale
    // that is one of the dye's own, and the dye counts as not readable.
    let stands_out = |d: usize| at_share(&mut column(d), 0.5) / usual[d];
    let Some(gauge) = (0..count)
        .filter(|&d| never[d] && usual[d] > 0.0)
        .max_by(|&a, &b| stands_out(a).total_cmp(&stands_out(b)))
    else {
        return Vec::new();
    };
    let stain = column(gauge);
    let limit = |share| at_share(&mut stain.clone(), share);
    let (low, high, bright) = (limit(0.5), limit(0.9), limit(BRIGHT));
    let of = |values: &[f64], keep: &dyn Fn(f64) -> bool| -> Vec<f64> {
        let kept = values.iter().zip(&stain).filter(|(_, stain)| keep(**stain));
        kept.map(|(value, _)| *value).collect()
    };
    let (dim, lit) = (|s: f64| s <= low, |s: f64| s >= high);
    let more = at_share(&mut of(&stain, &lit), 0.5) - at_share(&mut of(&stain, &dim), 0.5);
    if more <= 0.0 {
        return Vec::new();
    }
    let row = matrix.row(dye).unwrap_or(&[]);
    let most = row.iter().copied().fold(0.0, f64::max);
    (0..count)
        .filter(|&d| d != gauge && never[d] && usual[d] > 0.0 && row[d] >= DYE_LIGHT * most)
        .filter(|&d| {
            let values = column(d);
            let grown =
                at_share(&mut of(&values, &lit), LEAST_LIT) - at_share(&mut of(&values, &dim), LEAST_LIT);
            grown / more * bright < MOST_LEAK * usual[d]
        })
        .collect()
}

/// How to read the dye in the cells `off`, which are too bright in another
/// stain, so that `line`, the most dye per unit of size a live cell has,
/// tells live from dead ones among them as well. `marks` says in which
/// detectors each of them is off scale. `known` are cells on scale with
/// little of that stain. `None` when no detector is left to read the dye on,
/// or when what is left does not tell the cells on scale apart.
pub fn read(
    matrix: &SpilloverMatrix,
    dye: usize,
    off: &Cells,
    marks: &[Vec<bool>],
    known: &KnownCells,
    line: f64,
) -> Option<Reading> {
    let count = matrix.detectors().len();
    let own = own_detectors(matrix, dye, off, marks, &known.cells);
    if own.is_empty() {
        return None;
    }
    let cells: Vec<usize> = (0..known.dye.len())
        .filter(|&c| known.cells.usable(c) && known.dye[c].is_finite())
        .collect();
    let dead = cells.iter().filter(|&&c| !known.live[c]).count();
    if cells.len() - dead < FEW {
        return None;
    }
    if dead < FEW {
        return by_live_light(matrix, dye, &own, known, &cells, line);
    }

    let light = |cell: usize| {
        let row = known.cells.row(count, cell);
        own.iter()
            .map(|&d| row[d] / known.cells.size[cell])
            .collect::<Vec<f64>>()
    };
    let weights = steady_weights(own.len(), &cells, light, |cell| {
        known.dye[cell] / known.cells.size[cell]
    })?;

    // The place of the line among these readings.
    let mut sides = [Vec::new(), Vec::new()];
    let mut all = Vec::with_capacity(cells.len());
    for &cell in &cells {
        let reading: f64 = light(cell).iter().zip(&weights).map(|(a, b)| a * b).sum();
        sides[usize::from(!known.live[cell])].push(reading);
        all.push(reading);
    }
    for values in sides.iter_mut().chain([&mut all]) {
        values.sort_unstable_by(f64::total_cmp);
    }
    let [live, dead] = &sides;
    let share = |values: &[f64], place: f64| {
        values.partition_point(|value| *value <= place) as f64 / values.len() as f64
    };
    let (agreement, place) = (0..PLACES)
        .map(|at| {
            let share_at = 0.01 + 0.98 * at as f64 / (PLACES - 1) as f64;
            let place = all[((all.len() - 1) as f64 * share_at) as usize];
            ((share(live, place) + 1.0 - share(dead, place)) / 2.0, place)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    (agreement >= LEAST_AGREEMENT).then(|| Reading {
        weights: own.into_iter().zip(weights).collect(),
        per_size: line - place,
        agreement: Some(agreement),
    })
}

/// What each of `n` detectors counts, so that the sum of a cell's light per
/// size comes close to its dye per size. Least squares, where every cell
/// counts the same whatever its size, made so that other cells of the same
/// plate give about the same weights: without the cells that hold the most
/// light per size, and with large weights held back.
fn steady_weights(
    n: usize,
    cells: &[usize],
    light: impl Fn(usize) -> Vec<f64>,
    dye: impl Fn(usize) -> f64,
) -> Option<Vec<f64>> {
    let square = |values: &[f64]| values.iter().map(|value| value * value).sum::<f64>();
    let mut lit: Vec<f64> = cells.iter().map(|&cell| square(&light(cell))).collect();
    let most = at_share(&mut lit, FITTED);
    let (mut squares, mut products, mut fitted) = (vec![0.0; n * n], vec![0.0; n], 0.0);
    let mut sums = vec![0.0; n];
    for &cell in cells {
        let values = light(cell);
        if square(&values) > most {
            continue;
        }
        let dye = dye(cell);
        fitted += 1.0;
        for (i, a) in values.iter().enumerate() {
            sums[i] += a;
            products[i] += a * dye;
            for (j, b) in values.iter().enumerate() {
                squares[i * n + j] += a * b;
            }
        }
    }
    // Each detector in units of its own spread, so that all are held back
    // alike.
    let spread: Vec<f64> = (0..n)
        .map(|i| (squares[i * n + i] / fitted - (sums[i] / fitted).powi(2)).sqrt())
        .collect();
    if !spread.iter().all(|spread| *spread > 0.0) {
        return None;
    }
    for i in 0..n {
        products[i] /= spread[i];
        for j in 0..n {
            squares[i * n + j] /= spread[i] * spread[j];
        }
    }
    let held = HELD_BACK * (0..n).map(|i| squares[i * n + i]).sum::<f64>() / n as f64;
    for i in 0..n {
        squares[i * n + i] += held;
    }
    let inverse = invert(n, &squares)?;
    Some(
        inverse
            .chunks(n)
            .zip(&spread)
            .map(|(row, spread)| row.iter().zip(&products).map(|(a, b)| a * b).sum::<f64>() / spread)
            .collect(),
    )
}

/// The reading of a plate without dead cells: the dye's best detector alone,
/// in proportion, with nearly all of the live cells below the line.
fn by_live_light(
    matrix: &SpilloverMatrix,
    dye: usize,
    own: &[usize],
    known: &KnownCells,
    cells: &[usize],
    line: f64,
) -> Option<Reading> {
    let count = matrix.detectors().len();
    let light = |d: &usize| matrix.value(dye, *d).unwrap_or(0.0);
    let best = *own.iter().max_by(|a, b| light(a).total_cmp(&light(b)))?;
    let mut values: Vec<f64> = cells
        .iter()
        .filter(|&&cell| known.live[cell])
        .map(|&cell| known.cells.row(count, cell)[best] / known.cells.size[cell])
        .collect();
    let most = at_share(&mut values, LIVE_LIGHT);
    (most > 0.0 && line > 0.0).then(|| Reading {
        weights: vec![(best, line / most)],
        per_size: 0.0,
        agreement: None,
    })
}

impl Reading {
    /// The mean of the shares of live and of dead cells on scale that this
    /// reading puts on their side of `line`. Nothing with too few of either.
    pub fn agreement_on(&self, matrix: &SpilloverMatrix, known: &KnownCells, line: f64) -> Option<f64> {
        let count = matrix.detectors().len();
        // Cells of each side, and those on the right side of the line.
        let mut sides = [[0_usize; 2]; 2];
        for cell in (0..known.dye.len()).filter(|&cell| known.cells.usable(cell)) {
            let size = known.cells.size[cell];
            let below = self.of(known.cells.row(count, cell), size) <= line * size;
            let side = &mut sides[usize::from(known.live[cell])];
            side[0] += 1;
            side[1] += usize::from(below == known.live[cell]);
        }
        let share = |[all, right]: [usize; 2]| right as f64 / all as f64;
        sides
            .iter()
            .all(|side| side[0] >= FEW)
            .then(|| (share(sides[0]) + share(sides[1])) / 2.0)
    }

    /// The share of `cells` that this reading and `other` put on the same
    /// side of `line`. Two readings can part the cells on scale equally well
    /// and still tell many of those off scale differently.
    pub fn same_side(&self, other: &Reading, matrix: &SpilloverMatrix, cells: &Cells, line: f64) -> f64 {
        let count = matrix.detectors().len();
        let (mut all, mut same) = (0_usize, 0_usize);
        for cell in (0..cells.size.len()).filter(|&cell| cells.usable(cell)) {
            let size = cells.size[cell];
            let below = |reading: &Reading| reading.of(cells.row(count, cell), size) <= line * size;
            all += 1;
            same += usize::from(below(self) == below(other));
        }
        same as f64 / all.max(1) as f64
    }

    /// The reading of one cell from its light in every detector of the
    /// matrix, in the units of the unmixed dye.
    pub fn of(&self, light: &[f64], size: f64) -> f64 {
        let sum: f64 = self.weights.iter().map(|(d, weight)| weight * light[*d]).sum();
        sum + self.per_size * size
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix::Output;

    /// Four detectors: two of the dye, one both reach, one of the stain.
    const STAIN: [f64; 4] = [0.0, 0.0, 0.4, 1.0];
    const DYE: [f64; 4] = [0.6, 1.0, 0.8, 0.1];

    /// `stain_row` is what the matrix takes the stain for.
    fn matrix(stain_row: [f64; 4]) -> SpilloverMatrix {
        let outputs = vec![Output::labelled("D4", "PE"), Output::labelled("D2", "Live/Dead")];
        let detectors = ["D1", "D2", "D3", "D4"].map(str::to_owned).to_vec();
        SpilloverMatrix::spectral("m", outputs, detectors, [stain_row, DYE].concat()).unwrap()
    }

    /// The light of a cell of size 100: background, dye and stain.
    fn light(at: usize, dye: f64, stain: f64) -> Vec<f64> {
        let wobble = 1.0 + 0.1 * ((at * 7 % 11) as f64 / 11.0 - 0.5);
        (0..4)
            .map(|d| 10.0 * wobble * (1.0 + 0.1 * d as f64) + dye * DYE[d] + stain * STAIN[d])
            .collect()
    }

    /// Every other cell is dead, unless all are alive.
    fn dye_of(at: usize, dead: bool) -> f64 {
        let spread = 1.0 + 0.4 * ((at * 5 % 13) as f64 / 13.0 - 0.5);
        spread * if dead && at % 2 == 1 { 500.0 } else { 5.0 }
    }

    fn known(dead: bool) -> KnownCells {
        let mut known = KnownCells::default();
        for at in 0..600 {
            let dye = dye_of(at, dead);
            known.cells.light.extend(light(at, dye, 0.0));
            known.cells.size.push(100.0);
            known.dye.push(dye);
            known.live.push(dye < 50.0);
        }
        known
    }

    /// Cells far off scale in D4, half of them dead.
    fn off() -> (Cells, Vec<Vec<bool>>) {
        let (mut cells, mut marks) = (Cells::default(), Vec::new());
        for at in 0..400 {
            let stain = 1.0e4 * (1.0 + (at * 3 % 17) as f64);
            let mut light = light(at, dye_of(at, true), stain);
            light[3] = light[3].min(9_000.0);
            cells.light.extend(light);
            cells.size.push(100.0);
            marks.push(vec![false, false, false, true]);
        }
        (cells, marks)
    }

    #[test]
    fn the_dye_is_read_where_the_stain_does_not_reach() {
        let (off, marks) = off();
        // The row is wrong by a few percent in the dye's detectors.
        let matrix = matrix([0.03, 0.05, 0.4, 1.0]);
        let bright = too_bright(&matrix, 1, &marks);
        assert_eq!((bright.detectors, bright.stains), (vec![3], vec![0]));
        let known = known(true);
        let line = 0.5;
        let reading = read(&matrix, 1, &off, &marks, &known, line).unwrap();
        let on: Vec<usize> = reading.weights.iter().map(|(d, _)| *d).collect();
        assert_eq!(on, [0, 1]);
        assert!(reading.agreement.unwrap() > 0.99);
        assert!(reading.agreement_on(&matrix, &known, line).unwrap() > 0.99);
        for at in 0..400 {
            let value = reading.of(off.row(4, at), 100.0);
            assert_eq!(value <= line * 100.0 + 1e-6, at % 2 == 0, "cell {at}: {value}");
        }
    }

    /// Cells on scale whose dye detectors look alike, a few of them with next
    /// to no scatter and light that has nothing to do with their dye.
    fn known_with_outliers(from: usize) -> KnownCells {
        let mut known = known(true);
        for at in 0..3 {
            let odd = (at + from) * 7 % 5;
            known
                .cells
                .light
                .extend([40.0 + 30.0 * odd as f64, 90.0 - 15.0 * odd as f64, 50.0, 10.0]);
            known.cells.size.push(0.02);
            known.dye.push(if odd % 2 == 0 { 5.0 } else { 60.0 });
            known.live.push(odd % 2 == 0);
        }
        known
    }

    #[test]
    fn a_few_cells_with_next_to_no_scatter_do_not_decide_the_reading() {
        let (off, marks) = off();
        let matrix = matrix([0.03, 0.05, 0.4, 1.0]);
        let reading = |known: &KnownCells| read(&matrix, 1, &off, &marks, known, 0.5).unwrap();
        let plain = reading(&known(true));
        for from in 0..5 {
            let with = reading(&known_with_outliers(from));
            for ((_, a), (_, b)) in plain.weights.iter().zip(&with.weights) {
                assert!(
                    (a - b).abs() < 0.05,
                    "{:?} against {:?}",
                    plain.weights,
                    with.weights
                );
            }
            assert!(plain.same_side(&with, &matrix, &off, 0.5) > 0.99);
        }
    }

    #[test]
    fn readings_that_tell_cells_off_scale_differently_are_told_apart() {
        let (off, marks) = off();
        let matrix = matrix(STAIN);
        let reading = read(&matrix, 1, &off, &marks, &known(true), 0.5).unwrap();
        assert_eq!(reading.same_side(&reading, &matrix, &off, 0.5), 1.0);
        let mut other = reading.clone();
        // Half of the cells are dead, and this one takes them all for live.
        other.per_size -= 100.0;
        assert_eq!(reading.same_side(&other, &matrix, &off, 0.5), 0.5);
    }

    #[test]
    fn without_dead_cells_the_light_of_live_ones_is_the_measure() {
        let (off, marks) = off();
        let matrix = matrix(STAIN);
        let reading = read(&matrix, 1, &off, &marks, &known(false), 0.5).unwrap();
        assert_eq!(reading.agreement, None);
        assert_eq!(reading.weights.len(), 1);
        for at in 0..400 {
            let value = reading.of(off.row(4, at), 100.0);
            assert_eq!(value <= 50.0 * 1.05, at % 2 == 0, "cell {at}: {value}");
        }
    }

    #[test]
    fn a_dye_without_detectors_of_its_own_is_not_read() {
        let (mut off, marks) = off();
        // The stain shines in every detector of the dye.
        for (at, value) in off.light.iter_mut().enumerate() {
            let stain = 1.0e4 * (1.0 + (at / 4 * 3 % 17) as f64);
            *value += if at % 4 < 3 { 0.3 * stain } else { 0.0 };
        }
        assert_eq!(read(&matrix(STAIN), 1, &off, &marks, &known(true), 0.5), None);
    }

    #[test]
    fn cells_off_scale_in_the_dye_itself_are_not_counted() {
        let marks = vec![vec![false, true, false, false]; 50];
        assert_eq!(too_bright(&matrix(STAIN), 1, &marks), TooBright::default());
    }
}
