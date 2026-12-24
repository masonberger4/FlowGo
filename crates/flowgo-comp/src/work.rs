//! The working behind one event's compensated or unmixed value.
//!
//! [`Unmixer::work`] computes the value with [`Unmixer::apply`], the same
//! weighted sum that fills the event cache, and keeps what went into it:
//! each detector's value and coefficient, what every stain of the matrix
//! gives in the same event, and what the autofluorescence rows changed.
//! The app shows these as the value's math.

use crate::error::CompError;
use crate::matrix::{Output, SpilloverMatrix};
use crate::unmix::Unmixer;

/// One event's value of one output, with the numbers behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct EventWork {
    /// The value: the detectors' parts added up in order. The event cache
    /// holds it rounded to single precision.
    pub value: f64,
    /// The detectors, in the order they are added up.
    pub detectors: Vec<DetectorWork>,
    /// Every output of the matrix in this event, this one included.
    pub stains: Vec<StainWork>,
    /// The position in `detectors` of the detector the output is named after.
    pub own_detector: usize,
    /// What the autofluorescence rows changed. Nothing when the matrix has
    /// none, or when the output is autofluorescence itself.
    pub autofluorescence: Option<GlowWork>,
}

/// One detector's part in the value.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectorWork {
    /// The detector.
    pub detector: String,
    /// The event's value in it, as the file holds it.
    pub measured: f64,
    /// What one unit of the output's stain leaves in it: the matrix's row.
    pub signature: f64,
    /// What the detector's value is multiplied by.
    pub coefficient: f64,
    /// `coefficient * measured`.
    pub part: f64,
    /// What all stains together leave in it, by their amounts in this event.
    pub fitted: f64,
}

/// One stain of the matrix in the event.
#[derive(Debug, Clone, PartialEq)]
pub struct StainWork {
    /// The output's position among [`Unmixer::output_names`].
    pub output: usize,
    /// Its value in this event.
    pub amount: f64,
    /// What one unit of it leaves in the detector the explained output is
    /// named after.
    pub share: f64,
    /// `amount * share`: its part of the light in that detector.
    pub light: f64,
}

/// How the autofluorescence rows changed a stain's value.
///
/// A least-squares fit with the rows gives the fit without them, minus each
/// row's amount times what that row looks like to the fit without them. So
/// `without - sum of taken` is the value, but for rounding.
#[derive(Debug, Clone, PartialEq)]
pub struct GlowWork {
    /// The value the matrix would give without its autofluorescence rows.
    pub without: f64,
    /// The rows.
    pub rows: Vec<GlowRow>,
}

/// One autofluorescence row's part.
#[derive(Debug, Clone, PartialEq)]
pub struct GlowRow {
    /// The output's position among [`Unmixer::output_names`].
    pub output: usize,
    /// How much of it the event has.
    pub amount: f64,
    /// How much of the stain one unit of it is mistaken for when the matrix
    /// has no autofluorescence rows.
    pub mistaken: f64,
    /// `amount * mistaken`: what it takes out of the value.
    pub taken: f64,
}

/// True for an output that measures the cells' own light, which FlowGo
/// labels "AF 1" to "AF 99" or "Autofluorescence". A higher number is a
/// dye: "AF 488" is Alexa Fluor 488. FlowJo's matrix files carry no labels,
/// so their autofluorescence rows are not recognised.
pub fn is_autofluorescence(output: &Output) -> bool {
    let Some(label) = output.label.as_deref().map(str::trim) else {
        return false;
    };
    let number = label.strip_prefix("AF ").and_then(|n| n.parse::<u32>().ok());
    label.eq_ignore_ascii_case("autofluorescence") || number.is_some_and(|n| (1..100).contains(&n))
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

impl Unmixer {
    /// The value of output `output` for one event, with the numbers behind
    /// it.
    ///
    /// `matrix` must be the one this unmixer was made from. `raw` holds the
    /// event's value of each input (see [`Unmixer::inputs`]).
    pub fn work(&self, matrix: &SpilloverMatrix, output: usize, raw: &[f64]) -> Result<EventWork, CompError> {
        let columns: Vec<&[f64]> = raw.chunks(1).collect();
        let amounts: Vec<f64> = self.apply(&columns)?.into_iter().flatten().collect();
        let other = || CompError::Mismatch(format!("this is not the working of matrix {:?}", matrix.name));
        let coefficients = self.coefficients(output).ok_or_else(other)?;

        // The rows and columns of the matrix that this file uses.
        let kept: Vec<usize> = (0..matrix.detectors().len())
            .filter(|j| !self.skipped().contains(&matrix.detectors()[*j]))
            .collect();
        let rows: Vec<usize> = self
            .output_names()
            .iter()
            .map(|name| (0..matrix.outputs().len()).find(|i| matrix.output_name(*i).as_deref() == Some(name)))
            .collect::<Option<_>>()
            .ok_or_else(other)?;
        if kept.len() != raw.len() {
            return Err(other());
        }
        let signature = |row: usize| -> Vec<f64> {
            let whole = matrix.row(row).unwrap_or_default();
            kept.iter().map(|j| whole[*j]).collect()
        };
        let signatures: Vec<Vec<f64>> = rows.iter().map(|row| signature(*row)).collect();

        let detectors: Vec<DetectorWork> = (0..kept.len())
            .map(|j| DetectorWork {
                detector: matrix.detectors()[kept[j]].clone(),
                measured: raw[j],
                signature: signatures[output][j],
                coefficient: coefficients[j],
                // A detector that plays no part is not read at all.
                part: if coefficients[j] == 0.0 {
                    0.0
                } else {
                    coefficients[j] * raw[j]
                },
                fitted: signatures.iter().zip(&amounts).map(|(s, a)| s[j] * a).sum(),
            })
            .collect();
        let own = &matrix.outputs()[rows[output]].detector;
        let own_detector = detectors
            .iter()
            .position(|d| d.detector == *own)
            .ok_or_else(other)?;
        let stains = amounts
            .iter()
            .enumerate()
            .map(|(at, amount)| {
                let share = signatures[at][own_detector];
                StainWork {
                    output: at,
                    amount: *amount,
                    share,
                    light: amount * share,
                }
            })
            .collect();

        let glows: Vec<bool> = rows
            .iter()
            .map(|row| matrix.spectral && is_autofluorescence(&matrix.outputs()[*row]))
            .collect();
        let autofluorescence = if glows[output] || !glows.contains(&true) {
            None
        } else {
            // The same matrix without its autofluorescence rows. A spectral
            // matrix is only applied to a file with all of its detectors.
            let stained: Vec<usize> = (0..rows.len()).filter(|at| !glows[*at]).collect();
            let mut plain = SpilloverMatrix::spectral(
                matrix.name.clone(),
                stained
                    .iter()
                    .map(|at| matrix.outputs()[rows[*at]].clone())
                    .collect(),
                matrix.detectors().to_vec(),
                stained.iter().flat_map(|at| signatures[*at].clone()).collect(),
            )?;
            plain.set_weights(matrix.weights().map(<[f64]>::to_vec))?;
            let names: Vec<&str> = plain.detectors().iter().map(String::as_str).collect();
            let plain = Unmixer::new(&plain, &names)?;
            let at = stained.iter().position(|at| *at == output).ok_or_else(other)?;
            let without = plain.coefficients(at).ok_or_else(other)?;
            let rows = (0..rows.len())
                .filter(|at| glows[*at])
                .map(|at| {
                    let mistaken = dot(without, &signatures[at]);
                    GlowRow {
                        output: at,
                        amount: amounts[at],
                        mistaken,
                        taken: amounts[at] * mistaken,
                    }
                })
                .collect();
            Some(GlowWork {
                without: dot(without, raw),
                rows,
            })
        };
        Ok(EventWork {
            value: amounts[output],
            detectors,
            stains,
            own_detector,
            autofluorescence,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{a} is not {b}");
    }

    #[test]
    fn a_compensated_value_is_its_parts_and_the_light_adds_back_up() {
        let matrix = SpilloverMatrix::compensation(
            "m",
            names(&["A", "B", "C"]),
            vec![1.0, 0.25, 0.01, 0.08, 1.0, 0.12, 0.0, 0.03, 1.0],
        )
        .unwrap();
        let unmixer = Unmixer::new(&matrix, &["C", "A", "Time", "B"]).unwrap();
        let raw = [1200.5, 340.25, -12.0];
        let work = unmixer.work(&matrix, 1, &raw).unwrap();
        assert_eq!(work.value, work.detectors.iter().map(|d| d.part).sum::<f64>());
        assert_eq!(
            work.value,
            unmixer.apply(&[&raw[..1], &raw[1..2], &raw[2..]]).unwrap()[1][0]
        );
        assert_eq!(work.detectors[work.own_detector].detector, "B");
        assert_eq!(work.detectors[2].signature, 0.12);
        for detector in &work.detectors {
            near(detector.fitted, detector.measured);
        }
        near(work.stains.iter().map(|s| s.light).sum(), 340.25);
        assert_eq!(work.autofluorescence, None);
    }

    #[test]
    fn a_detector_the_file_lacks_is_left_out() {
        let matrix = SpilloverMatrix::compensation(
            "m",
            names(&["A", "B", "C"]),
            vec![1.0, 0.2, 0.5, 0.1, 1.0, 0.5, 0.3, 0.3, 1.0],
        )
        .unwrap();
        let unmixer = Unmixer::new(&matrix, &["C", "A"]).unwrap();
        let work = unmixer.work(&matrix, 1, &[10.0, 20.0]).unwrap();
        let found: Vec<&str> = work.detectors.iter().map(|d| d.detector.as_str()).collect();
        assert_eq!(found, ["A", "C"]);
        assert_eq!(work.detectors[0].signature, 0.3);
        assert_eq!(work.stains.len(), 2);
        near(work.detectors[0].fitted, 10.0);
    }

    fn glowing(weights: Option<Vec<f64>>) -> SpilloverMatrix {
        let mut matrix = SpilloverMatrix::spectral(
            "s",
            vec![
                Output::labelled("A", "FITC"),
                Output::labelled("E", "AF 488"),
                Output::labelled("C", "AF 1"),
                Output::labelled("B", "AF 2"),
            ],
            names(&["A", "B", "C", "D", "E"]),
            vec![
                1.0, 0.35, 0.1, 0.02, 0.0, //
                0.0, 0.02, 0.2, 0.45, 1.0, //
                0.5, 0.6, 1.0, 0.8, 0.3, //
                0.7, 1.0, 0.4, 0.1, 0.0,
            ],
        )
        .unwrap();
        matrix.set_weights(weights).unwrap();
        matrix
    }

    #[test]
    fn autofluorescence_is_what_the_fit_without_it_had_too_much() {
        for weights in [None, Some(vec![1.0, 2.0, 0.5, 1.0, 3.0])] {
            let matrix = glowing(weights);
            let unmixer = Unmixer::new(&matrix, &["A", "B", "C", "D", "E"]).unwrap();
            let raw = [800.0, 512.5, 301.0, 260.0, 90.0];
            for output in [0, 1] {
                let work = unmixer.work(&matrix, output, &raw).unwrap();
                let glow = work.autofluorescence.unwrap();
                assert_eq!(glow.rows.iter().map(|r| r.output).collect::<Vec<_>>(), [2, 3]);
                let taken: f64 = glow.rows.iter().map(|r| r.taken).sum();
                assert!(taken.abs() > 1.0);
                near(glow.without - taken, work.value);
            }
            // The rows themselves have none to take out.
            let own = unmixer.work(&matrix, 2, &raw).unwrap();
            assert_eq!(own.autofluorescence, None);
        }
    }

    #[test]
    fn alexa_fluor_is_not_autofluorescence() {
        let of = |label: &str| is_autofluorescence(&Output::labelled("A", label));
        assert!(of("AF 1") && of("AF 12") && of("Autofluorescence") && of("autofluorescence"));
        assert!(!of("AF 488") && !of("AF488") && !of("AF 350") && !of("PE") && !of("AF 0"));
        assert!(!is_autofluorescence(&Output::new("AF 1")));
    }

    #[test]
    fn another_matrix_is_refused() {
        let matrix = glowing(None);
        let unmixer = Unmixer::new(&matrix, &["A", "B", "C", "D", "E"]).unwrap();
        let other = SpilloverMatrix::compensation("m", names(&["A", "B"]), vec![1.0, 0.0, 0.0, 1.0]).unwrap();
        assert!(unmixer.work(&other, 0, &[1.0; 5]).is_err());
        assert!(unmixer.work(&matrix, 9, &[1.0; 5]).is_err());
        assert!(unmixer.work(&matrix, 0, &[1.0; 4]).is_err());
    }
}
