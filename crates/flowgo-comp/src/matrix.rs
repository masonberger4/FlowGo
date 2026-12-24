//! The spillover matrix: what each stain looks like across the detectors.

use std::collections::HashSet;

use crate::error::CompError;

/// One result of a matrix: a compensated or unmixed parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    /// The detector the result is named after, by its `$PnN`. For
    /// compensation it is the detector that measures the stain. For spectral
    /// unmixing it is the stain's brightest detector, and only a label.
    pub detector: String,
    /// What the result measures, such as the fluorochrome ("PE") or
    /// "Autofluorescence". FlowGo's own: matrix files carry it in an
    /// attribute FlowJo does not write.
    pub label: Option<String>,
    /// FlowJo's `userProvidedCompInfix` attribute, kept as it was read so
    /// that it can be written back.
    pub infix: Option<String>,
}

impl Output {
    /// An output named after `detector`, with no label.
    pub fn new(detector: impl Into<String>) -> Output {
        Output {
            detector: detector.into(),
            label: None,
            infix: None,
        }
    }

    /// An output named after `detector` that measures `label`.
    pub fn labelled(detector: impl Into<String>, label: impl Into<String>) -> Output {
        Output {
            detector: detector.into(),
            label: Some(label.into()),
            infix: None,
        }
    }
}

/// A spillover matrix, for compensation or for spectral unmixing.
///
/// Row `i` is the signature of output `i`: the signal one unit of that stain
/// leaves in every detector. This is the orientation of the FCS `$SPILLOVER`
/// keyword and of FlowJo's matrix files.
///
/// * **Compensation**: as many outputs as detectors. The compensated values
///   are the raw values times the inverse of the matrix.
/// * **Spectral unmixing**: more detectors than outputs. The unmixed values
///   are the least-squares fit of the rows to each event's raw values.
///   Autofluorescence is one more row.
///
/// The matrix is plain data and can be edited with
/// [`SpilloverMatrix::set_value`]. An [`Unmixer`](crate::Unmixer) made from
/// it is a snapshot, so make a new one after an edit: its columns get new
/// names in the event cache and are computed again.
#[derive(Clone, Debug, PartialEq)]
pub struct SpilloverMatrix {
    /// The matrix's name, as shown to the user.
    pub name: String,
    /// Put before the detector name to name a result. FlowJo uses `Comp-`.
    pub prefix: String,
    /// Put after the detector name to name a result. Usually empty.
    pub suffix: String,
    /// True when the matrix was declared a spectral unmixing matrix.
    pub spectral: bool,
    /// Attributes of a FlowJo matrix element that FlowGo does not use, in
    /// the order they were read, so that they are written back unchanged.
    pub attributes: Vec<(String, String)>,
    outputs: Vec<Output>,
    detectors: Vec<String>,
    /// `outputs.len()` rows of `detectors.len()` values.
    values: Vec<f64>,
    weights: Option<Vec<f64>>,
}

impl SpilloverMatrix {
    /// A matrix with `outputs.len()` rows and `detectors.len()` columns of
    /// `values`, row by row.
    ///
    /// Every output's detector must be one of `detectors`, no name may be
    /// used twice, and there cannot be more outputs than detectors.
    pub fn new(
        name: impl Into<String>,
        outputs: Vec<Output>,
        detectors: Vec<String>,
        values: Vec<f64>,
    ) -> Result<SpilloverMatrix, CompError> {
        let (n, m) = (outputs.len(), detectors.len());
        if n == 0 || m == 0 {
            return Err(CompError::Invalid(
                "a matrix needs at least one output and one detector".into(),
            ));
        }
        if n > m {
            return Err(CompError::Invalid(format!(
                "{n} outputs cannot be solved from {m} detectors"
            )));
        }
        if values.len() != n * m {
            return Err(CompError::Invalid(format!(
                "{} values given for {n} outputs and {m} detectors",
                values.len()
            )));
        }
        if let Some(bad) = values.iter().find(|v| !v.is_finite()) {
            return Err(CompError::Invalid(format!("{bad} is not a usable coefficient")));
        }
        let mut seen = HashSet::new();
        if let Some(twice) = detectors.iter().find(|d| !seen.insert(d.as_str())) {
            return Err(CompError::Invalid(format!("detector {twice:?} is listed twice")));
        }
        let mut named = HashSet::new();
        for output in &outputs {
            if !seen.contains(output.detector.as_str()) {
                return Err(CompError::Invalid(format!(
                    "output {:?} is named after a detector the matrix does not list",
                    output.detector
                )));
            }
            if !named.insert(output.detector.as_str()) {
                return Err(CompError::Invalid(format!(
                    "two outputs are named after detector {:?}",
                    output.detector
                )));
            }
        }
        Ok(SpilloverMatrix {
            name: name.into(),
            prefix: "Comp-".into(),
            suffix: String::new(),
            spectral: false,
            attributes: Vec::new(),
            outputs,
            detectors,
            values,
            weights: None,
        })
    }

    /// A compensation matrix: one output per detector, `values` row by row.
    pub fn compensation(
        name: impl Into<String>,
        detectors: Vec<String>,
        values: Vec<f64>,
    ) -> Result<SpilloverMatrix, CompError> {
        let outputs = detectors.iter().map(Output::new).collect();
        SpilloverMatrix::new(name, outputs, detectors, values)
    }

    /// A spectral unmixing matrix: one row of `values` per output, one
    /// column per detector.
    pub fn spectral(
        name: impl Into<String>,
        outputs: Vec<Output>,
        detectors: Vec<String>,
        values: Vec<f64>,
    ) -> Result<SpilloverMatrix, CompError> {
        let mut matrix = SpilloverMatrix::new(name, outputs, detectors, values)?;
        matrix.spectral = true;
        Ok(matrix)
    }

    /// The outputs, one per row.
    pub fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    /// The detectors, one per column, by their `$PnN`.
    pub fn detectors(&self) -> &[String] {
        &self.detectors
    }

    /// All coefficients, row by row.
    pub fn values(&self) -> &[f64] {
        &self.values
    }

    /// The signature of output `output` across the detectors.
    pub fn row(&self, output: usize) -> Option<&[f64]> {
        let m = self.detectors.len();
        (output < self.outputs.len()).then(|| &self.values[output * m..(output + 1) * m])
    }

    /// The signal of output `output` in detector `detector`.
    pub fn value(&self, output: usize, detector: usize) -> Option<f64> {
        self.row(output)?.get(detector).copied()
    }

    /// Changes one coefficient.
    pub fn set_value(&mut self, output: usize, detector: usize, value: f64) -> Result<(), CompError> {
        let m = self.detectors.len();
        if output >= self.outputs.len() || detector >= m {
            return Err(CompError::Invalid(format!(
                "no coefficient at output {output}, detector {detector}"
            )));
        }
        if !value.is_finite() {
            return Err(CompError::Invalid(format!("{value} is not a usable coefficient")));
        }
        self.values[output * m + detector] = value;
        Ok(())
    }

    /// The name of the parameter that holds output `output`: the prefix, the
    /// detector name and the suffix, as FlowJo names compensated parameters.
    pub fn output_name(&self, output: usize) -> Option<String> {
        let detector = &self.outputs.get(output)?.detector;
        Some(format!("{}{}{}", self.prefix, detector, self.suffix))
    }

    /// The names of all outputs. See [`SpilloverMatrix::output_name`].
    pub fn output_names(&self) -> Vec<String> {
        (0..self.outputs.len())
            .filter_map(|i| self.output_name(i))
            .collect()
    }

    /// The position of the detector called `name`.
    pub fn detector_index(&self, name: &str) -> Option<usize> {
        self.detectors.iter().position(|d| d == name)
    }

    /// The weight of each detector in the fit, when weights were set.
    pub fn weights(&self) -> Option<&[f64]> {
        self.weights.as_deref()
    }

    /// Gives each detector a weight in the least-squares fit, or none. A
    /// detector with a larger weight pulls the fit harder towards its own
    /// value. Weights must be positive. They are FlowGo's own and are not
    /// written to FlowJo matrix files.
    pub fn set_weights(&mut self, weights: Option<Vec<f64>>) -> Result<(), CompError> {
        if let Some(weights) = &weights {
            if weights.len() != self.detectors.len() {
                return Err(CompError::Invalid(format!(
                    "{} weights given for {} detectors",
                    weights.len(),
                    self.detectors.len()
                )));
            }
            if let Some(bad) = weights.iter().find(|w| !(w.is_finite() && **w > 0.0)) {
                return Err(CompError::Invalid(format!("{bad} is not a usable weight")));
            }
        }
        self.weights = weights;
        Ok(())
    }

    /// True when every output is exactly its own detector, so that applying
    /// the matrix changes nothing. Instruments write such a matrix when no
    /// compensation was set up.
    pub fn is_identity(&self) -> bool {
        let m = self.detectors.len();
        self.outputs.iter().enumerate().all(|(i, output)| {
            let own = self.detector_index(&output.detector);
            (0..m).all(|j| self.values[i * m + j] == if Some(j) == own { 1.0 } else { 0.0 })
        })
    }

    /// The value of a FlowJo attribute that FlowGo keeps but does not use,
    /// such as `weightOptAlgorithmType`.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn a_compensation_matrix_names_its_outputs_like_flowjo() {
        let matrix =
            SpilloverMatrix::compensation("m", names(&["FITC-A", "PE-A"]), vec![1.0, 0.1, 0.02, 1.0])
                .unwrap();
        assert_eq!(matrix.output_names(), ["Comp-FITC-A", "Comp-PE-A"]);
        assert_eq!(matrix.value(0, 1), Some(0.1));
        assert_eq!(matrix.row(1), Some(&[0.02, 1.0][..]));
        assert!(!matrix.spectral);
        assert!(!matrix.is_identity());
    }

    #[test]
    fn identity_is_recognised_whatever_the_column_order() {
        let outputs = vec![Output::new("B"), Output::new("A")];
        let matrix = SpilloverMatrix::new(
            "m",
            outputs,
            names(&["A", "B", "C"]),
            vec![0.0, 1.0, 0.0, 1.0, 0.0, 0.0],
        )
        .unwrap();
        assert!(matrix.is_identity());
    }

    #[test]
    fn bad_shapes_and_names_are_refused() {
        let two = || names(&["A", "B"]);
        assert!(SpilloverMatrix::compensation("m", two(), vec![1.0; 3]).is_err());
        assert!(SpilloverMatrix::compensation("m", names(&["A", "A"]), vec![1.0; 4]).is_err());
        assert!(SpilloverMatrix::compensation("m", two(), vec![1.0, 0.0, f64::NAN, 1.0]).is_err());
        assert!(SpilloverMatrix::new("m", vec![Output::new("Z")], two(), vec![1.0; 2]).is_err());
        assert!(
            SpilloverMatrix::new("m", vec![Output::new("A"), Output::new("A")], two(), vec![1.0; 4]).is_err()
        );
        let three = vec![Output::new("A"), Output::new("B"), Output::new("C")];
        assert!(SpilloverMatrix::new("m", three, two(), vec![1.0; 6]).is_err());
        assert!(SpilloverMatrix::new("m", Vec::new(), two(), Vec::new()).is_err());
    }

    #[test]
    fn edits_and_weights_are_checked() {
        let mut matrix =
            SpilloverMatrix::compensation("m", names(&["A", "B"]), vec![1.0, 0.0, 0.0, 1.0]).unwrap();
        matrix.set_value(0, 1, 0.25).unwrap();
        assert_eq!(matrix.value(0, 1), Some(0.25));
        assert!(matrix.set_value(2, 0, 0.1).is_err());
        assert!(matrix.set_value(0, 0, f64::INFINITY).is_err());
        assert!(matrix.set_weights(Some(vec![1.0])).is_err());
        assert!(matrix.set_weights(Some(vec![1.0, 0.0])).is_err());
        matrix.set_weights(Some(vec![1.0, 2.0])).unwrap();
        assert_eq!(matrix.weights(), Some(&[1.0, 2.0][..]));
    }
}
