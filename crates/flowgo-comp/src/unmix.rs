//! Applying a matrix: from raw detector values to compensated or unmixed
//! values.

use flowgo_fcs::{FcsFile, ReadAt};

use crate::error::CompError;
use crate::linalg;
use crate::matrix::SpilloverMatrix;

/// A matrix made ready for one file layout.
///
/// Solving the matrix happens once, here. What is left is one weighted sum
/// per output: `output[i] = sum over j of coefficient[i][j] * raw[input[j]]`.
/// For a compensation matrix the coefficients are its inverse. For a
/// spectral matrix they are the least-squares solution, which is the same
/// thing when there are as many detectors as outputs.
///
/// An `Unmixer` is a snapshot of the matrix it was made from. After the
/// matrix is edited, make a new one.
#[derive(Clone, Debug, PartialEq)]
pub struct Unmixer {
    outputs: Vec<String>,
    inputs: Vec<usize>,
    /// `outputs.len()` rows of `inputs.len()` coefficients.
    coefficients: Vec<f64>,
    skipped: Vec<String>,
    notes: Vec<String>,
}

impl Unmixer {
    /// Prepares `matrix` for a file whose parameters are called
    /// `parameters`, in file order. Detectors are matched to parameters by
    /// exact name, and the first parameter with a name wins.
    ///
    /// A compensation matrix follows FlowJo's rule for detectors the file
    /// does not have: they are left out, together with the outputs named
    /// after them, and the rest of the matrix is applied. A spectral matrix
    /// is refused instead, because a fit over fewer detectors is a different
    /// fit and would give different numbers without saying so.
    pub fn new(matrix: &SpilloverMatrix, parameters: &[&str]) -> Result<Unmixer, CompError> {
        let detectors = matrix.detectors();
        let located: Vec<Option<usize>> = detectors
            .iter()
            .map(|d| parameters.iter().position(|p| *p == d.as_str()))
            .collect();
        let skipped: Vec<String> = detectors
            .iter()
            .zip(&located)
            .filter(|(_, at)| at.is_none())
            .map(|(d, _)| d.clone())
            .collect();
        if matrix.spectral && !skipped.is_empty() {
            return Err(CompError::Mismatch(format!(
                "the file lacks {} of the {} detectors of spectral matrix {:?}, the first being {:?}",
                skipped.len(),
                detectors.len(),
                matrix.name,
                skipped[0]
            )));
        }

        // The detectors and outputs that remain.
        let kept_detectors: Vec<usize> = (0..detectors.len()).filter(|j| located[*j].is_some()).collect();
        let kept_outputs: Vec<usize> = (0..matrix.outputs().len())
            .filter(|i| {
                matrix
                    .detector_index(&matrix.outputs()[*i].detector)
                    .is_some_and(|j| located[j].is_some())
            })
            .collect();
        let (n, m) = (kept_outputs.len(), kept_detectors.len());
        if n == 0 {
            return Err(CompError::Mismatch(format!(
                "the file has none of the detectors of matrix {:?}",
                matrix.name
            )));
        }
        if n > m {
            return Err(CompError::Mismatch(format!(
                "the file has {m} of the detectors of matrix {:?}, too few for its {n} outputs",
                matrix.name
            )));
        }

        // The model is raw = transpose(S) * abundance. With weights w, both
        // sides are scaled by sqrt(w) before solving, and the scaling is
        // folded back into the coefficients afterwards.
        let root_weights: Vec<f64> = match matrix.weights() {
            Some(weights) => kept_detectors.iter().map(|j| weights[*j].sqrt()).collect(),
            None => vec![1.0; m],
        };
        let mut design = vec![0.0; m * n];
        for (row, &j) in kept_detectors.iter().enumerate() {
            for (col, &i) in kept_outputs.iter().enumerate() {
                design[row * n + col] = matrix.values()[i * detectors.len() + j] * root_weights[row];
            }
        }
        let solved = if n == m {
            linalg::invert(n, &design)
        } else {
            linalg::pseudo_inverse(m, n, &design)
        };
        let mut coefficients = solved.ok_or_else(|| {
            CompError::Singular(format!(
                "two outputs of matrix {:?} have the same signature, or one has none",
                matrix.name
            ))
        })?;
        for row in 0..n {
            for col in 0..m {
                // Adding zero turns a negative zero into a plain one, so that
                // equal coefficients always have equal bits.
                coefficients[row * m + col] = coefficients[row * m + col] * root_weights[col] + 0.0;
            }
        }

        let mut notes = Vec::new();
        if matrix.spectral {
            if let Some(algorithm) = matrix.attribute("weightOptAlgorithmType") {
                if !algorithm.eq_ignore_ascii_case("OLS") {
                    notes.push(format!(
                        "matrix {:?} asks for the weighting {algorithm:?}, which FlowGo does not know; \
                         ordinary least squares was used",
                        matrix.name
                    ));
                }
            }
        }
        Ok(Unmixer {
            outputs: kept_outputs
                .iter()
                .filter_map(|i| matrix.output_name(*i))
                .collect(),
            inputs: kept_detectors.iter().filter_map(|j| located[*j]).collect(),
            coefficients,
            skipped,
            notes,
        })
    }

    /// Prepares `matrix` for `file`, matching detectors to `$PnN`.
    pub fn for_file<S: ReadAt>(matrix: &SpilloverMatrix, file: &FcsFile<S>) -> Result<Unmixer, CompError> {
        let names: Vec<&str> = file.parameters().iter().map(|p| p.name.as_str()).collect();
        Unmixer::new(matrix, &names)
    }

    /// The names of the outputs, such as `Comp-B5 (575)-A`.
    pub fn output_names(&self) -> &[String] {
        &self.outputs
    }

    /// The position of the output called `name`.
    pub fn output_index(&self, name: &str) -> Option<usize> {
        self.outputs.iter().position(|o| o == name)
    }

    /// The file's parameters the outputs are computed from, by 0-based
    /// position, in the order the coefficients use them.
    pub fn inputs(&self) -> &[usize] {
        &self.inputs
    }

    /// The coefficients of output `output`, one per input.
    pub fn coefficients(&self, output: usize) -> Option<&[f64]> {
        let m = self.inputs.len();
        (output < self.outputs.len()).then(|| &self.coefficients[output * m..(output + 1) * m])
    }

    /// Detectors of the matrix that the file does not have. They were left
    /// out, with the outputs named after them.
    pub fn skipped(&self) -> &[String] {
        &self.skipped
    }

    /// Things the user should be told, such as a weighting FlowGo does not
    /// know. Empty when the matrix was applied as declared.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Computes every output for a run of events held in memory.
    ///
    /// `raw[j]` holds the values of input `j` (see [`Unmixer::inputs`]) and
    /// all of them must have the same length. The result has one vector per
    /// output.
    pub fn apply(&self, raw: &[&[f64]]) -> Result<Vec<Vec<f64>>, CompError> {
        let events = self.check(raw)?;
        let rows: Vec<usize> = (0..self.outputs.len()).collect();
        let mut out = vec![Vec::new(); rows.len()];
        self.accumulate(
            &rows,
            events,
            |j, buffer| {
                buffer.extend_from_slice(raw[j]);
                Ok(())
            },
            &mut out,
        )?;
        Ok(out)
    }

    fn check(&self, raw: &[&[f64]]) -> Result<usize, CompError> {
        if raw.len() != self.inputs.len() {
            return Err(CompError::Invalid(format!(
                "{} columns given for {} inputs",
                raw.len(),
                self.inputs.len()
            )));
        }
        let events = raw.first().map_or(0, |c| c.len());
        if raw.iter().any(|c| c.len() != events) {
            return Err(CompError::Invalid("the input columns differ in length".into()));
        }
        Ok(events)
    }

    /// Fills `out[k]` with output `rows[k]` for `events` events. `load(j,
    /// buffer)` must append the `events` values of input `j` to `buffer`.
    ///
    /// The sum runs over the inputs in order, in 64-bit floats, so the same
    /// values always give the same result, whatever the block size.
    pub(crate) fn accumulate(
        &self,
        rows: &[usize],
        events: usize,
        mut load: impl FnMut(usize, &mut Vec<f64>) -> Result<(), CompError>,
        out: &mut [Vec<f64>],
    ) -> Result<(), CompError> {
        let m = self.inputs.len();
        for column in out.iter_mut() {
            column.clear();
            column.resize(events, 0.0);
        }
        let mut buffer = Vec::with_capacity(events);
        for j in 0..m {
            if rows.iter().all(|row| self.coefficients[row * m + j] == 0.0) {
                continue;
            }
            buffer.clear();
            load(j, &mut buffer)?;
            if buffer.len() != events {
                return Err(CompError::Invalid(format!(
                    "input {j} gave {} values for {events} events",
                    buffer.len()
                )));
            }
            for (column, row) in out.iter_mut().zip(rows) {
                let coefficient = self.coefficients[row * m + j];
                if coefficient == 0.0 {
                    continue;
                }
                for (sum, value) in column.iter_mut().zip(&buffer) {
                    *sum += coefficient * *value;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix::Output;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    /// Mixes `abundance` (one vector per output) through the matrix.
    fn mix(matrix: &SpilloverMatrix, abundance: &[Vec<f64>]) -> Vec<Vec<f64>> {
        let m = matrix.detectors().len();
        let events = abundance[0].len();
        (0..m)
            .map(|j| {
                (0..events)
                    .map(|e| {
                        (0..abundance.len())
                            .map(|i| abundance[i][e] * matrix.values()[i * m + j])
                            .sum()
                    })
                    .collect()
            })
            .collect()
    }

    fn assert_close(got: &[Vec<f64>], want: &[Vec<f64>], tolerance: f64) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(g.len(), w.len());
            for (x, y) in g.iter().zip(w) {
                assert!((x - y).abs() <= tolerance * y.abs().max(1.0), "{x} against {y}");
            }
        }
    }

    #[test]
    fn compensation_recovers_what_was_mixed() {
        let matrix = SpilloverMatrix::compensation(
            "m",
            names(&["FITC-A", "PE-A", "APC-A"]),
            vec![1.0, 0.25, 0.01, 0.08, 1.0, 0.12, 0.0, 0.03, 1.0],
        )
        .unwrap();
        let truth = vec![
            vec![1000.0, 0.0, 250.5, -3.0],
            vec![0.0, 52000.0, 10.0, 7.5],
            vec![12.0, 0.0, 9000.0, 0.0],
        ];
        let raw = mix(&matrix, &truth);
        // The file has the detectors in another order, among other parameters.
        let unmixer = Unmixer::new(&matrix, &["FSC-A", "APC-A", "FITC-A", "Time", "PE-A"]).unwrap();
        assert_eq!(unmixer.inputs(), [2, 4, 1]);
        assert_eq!(unmixer.output_names(), ["Comp-FITC-A", "Comp-PE-A", "Comp-APC-A"]);
        assert_eq!(unmixer.output_index("Comp-PE-A"), Some(1));
        assert!(unmixer.skipped().is_empty() && unmixer.notes().is_empty());
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        assert_close(&unmixer.apply(&columns).unwrap(), &truth, 1e-12);
    }

    #[test]
    fn an_identity_matrix_changes_nothing() {
        let matrix =
            SpilloverMatrix::compensation("m", names(&["A", "B"]), vec![1.0, 0.0, 0.0, 1.0]).unwrap();
        let unmixer = Unmixer::new(&matrix, &["A", "B"]).unwrap();
        let raw = [vec![1.5, -2.25, 1e7], vec![0.1, 0.2, 0.3]];
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        assert_eq!(unmixer.apply(&columns).unwrap(), raw);
    }

    #[test]
    fn compensation_skips_detectors_the_file_lacks() {
        let matrix = SpilloverMatrix::compensation(
            "m",
            names(&["A", "B", "C"]),
            vec![1.0, 0.2, 0.5, 0.1, 1.0, 0.5, 0.3, 0.3, 1.0],
        )
        .unwrap();
        let unmixer = Unmixer::new(&matrix, &["B", "A"]).unwrap();
        assert_eq!(unmixer.skipped(), ["C"]);
        assert_eq!(unmixer.output_names(), ["Comp-A", "Comp-B"]);
        // The same as the two-colour matrix without C.
        let small = SpilloverMatrix::compensation("m", names(&["A", "B"]), vec![1.0, 0.2, 0.1, 1.0]).unwrap();
        let want = Unmixer::new(&small, &["B", "A"]).unwrap();
        assert_eq!(unmixer.coefficients(0), want.coefficients(0));
        assert_eq!(unmixer.coefficients(1), want.coefficients(1));
        assert!(matches!(
            Unmixer::new(&matrix, &["X", "Y"]),
            Err(CompError::Mismatch(_))
        ));
    }

    fn spectral() -> SpilloverMatrix {
        SpilloverMatrix::spectral(
            "s",
            vec![Output::labelled("D2", "PE"), Output::labelled("D4", "AF")],
            names(&["D1", "D2", "D3", "D4", "D5"]),
            vec![0.2, 1.0, 0.6, 0.1, 0.0, 0.5, 0.3, 0.4, 1.0, 0.7],
        )
        .unwrap()
    }

    #[test]
    fn unmixing_recovers_what_was_mixed() {
        let matrix = spectral();
        let truth = vec![vec![5000.0, 0.0, 123.0], vec![300.0, 310.0, 0.0]];
        let raw = mix(&matrix, &truth);
        let unmixer = Unmixer::new(&matrix, &["D1", "D2", "D3", "D4", "D5"]).unwrap();
        assert_eq!(unmixer.output_names(), ["Comp-D2", "Comp-D4"]);
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        assert_close(&unmixer.apply(&columns).unwrap(), &truth, 1e-12);
    }

    #[test]
    fn unmixing_is_the_least_squares_fit() {
        // An event no mixture explains exactly: the residual of the fit must
        // be at right angles to both spectra.
        let matrix = spectral();
        let unmixer = Unmixer::new(&matrix, &["D1", "D2", "D3", "D4", "D5"]).unwrap();
        let event = [10.0, -4.0, 7.0, 1.0, 3.0];
        let raw: Vec<Vec<f64>> = event.iter().map(|v| vec![*v]).collect();
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let fit = unmixer.apply(&columns).unwrap();
        for row in 0..2 {
            let spectrum = matrix.row(row).unwrap();
            let dot: f64 = (0..5)
                .map(|j| {
                    let model =
                        fit[0][0] * matrix.value(0, j).unwrap() + fit[1][0] * matrix.value(1, j).unwrap();
                    (event[j] - model) * spectrum[j]
                })
                .sum();
            assert!(dot.abs() < 1e-10, "residual is not orthogonal: {dot}");
        }
    }

    #[test]
    fn a_spectral_matrix_needs_all_its_detectors() {
        let error = Unmixer::new(&spectral(), &["D1", "D2", "D3", "D4"]).unwrap_err();
        assert!(matches!(error, CompError::Mismatch(_)), "{error}");
    }

    #[test]
    fn weights_pull_the_fit_towards_heavy_detectors() {
        let mut matrix =
            SpilloverMatrix::spectral("s", vec![Output::new("D1")], names(&["D1", "D2"]), vec![1.0, 1.0])
                .unwrap();
        let raw = [vec![10.0], vec![20.0]];
        let columns: Vec<&[f64]> = raw.iter().map(Vec::as_slice).collect();
        let plain = Unmixer::new(&matrix, &["D1", "D2"])
            .unwrap()
            .apply(&columns)
            .unwrap();
        assert!((plain[0][0] - 15.0).abs() < 1e-12);
        matrix.set_weights(Some(vec![1.0, 3.0])).unwrap();
        let weighted = Unmixer::new(&matrix, &["D1", "D2"])
            .unwrap()
            .apply(&columns)
            .unwrap();
        assert!((weighted[0][0] - 17.5).abs() < 1e-12);
    }

    #[test]
    fn rows_that_cannot_be_told_apart_are_refused() {
        let matrix = SpilloverMatrix::spectral(
            "s",
            vec![Output::new("D1"), Output::new("D2")],
            names(&["D1", "D2", "D3"]),
            vec![1.0, 0.5, 0.25, 2.0, 1.0, 0.5],
        )
        .unwrap();
        assert!(matches!(
            Unmixer::new(&matrix, &["D1", "D2", "D3"]),
            Err(CompError::Singular(_))
        ));
    }

    #[test]
    fn an_unknown_flowjo_weighting_is_reported() {
        let mut matrix = spectral();
        matrix
            .attributes
            .push(("weightOptAlgorithmType".into(), "OLS".into()));
        let names = ["D1", "D2", "D3", "D4", "D5"];
        assert!(Unmixer::new(&matrix, &names).unwrap().notes().is_empty());
        matrix.attributes[0].1 = "WLS".into();
        assert_eq!(Unmixer::new(&matrix, &names).unwrap().notes().len(), 1);
    }

    #[test]
    fn inputs_must_line_up() {
        let unmixer = Unmixer::new(&spectral(), &["D1", "D2", "D3", "D4", "D5"]).unwrap();
        assert!(unmixer.apply(&[&[1.0]]).is_err());
        let short = [1.0];
        let long = [1.0, 2.0];
        assert!(unmixer.apply(&[&short, &short, &short, &short, &long]).is_err());
    }
}
