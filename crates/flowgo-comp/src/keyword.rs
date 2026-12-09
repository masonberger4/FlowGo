//! The compensation matrix an instrument stores in an FCS file.
//!
//! FCS 3.1 and later use the keyword `$SPILLOVER`. BD software has long
//! written the same text under `SPILL`. Its value is the number of
//! parameters `n`, their `n` names, and `n * n` coefficients row by row,
//! all separated by commas. Row `i`, column `j` is the signal of stain `i`
//! in detector `j`.
//!
//! The older `$COMP` (FCS 3.0) and `$DFCiTOj` (FCS 2.0) keywords are not
//! read.

use flowgo_fcs::{FcsFile, ReadAt};

use crate::error::CompError;
use crate::matrix::SpilloverMatrix;

/// The keywords that hold a spillover matrix, in the order they are tried.
pub const SPILLOVER_KEYWORDS: [&str; 4] = ["$SPILLOVER", "SPILL", "$SPILL", "SPILLOVER"];

/// The name FlowGo gives a matrix read from an FCS file.
pub const ACQUISITION_NAME: &str = "Acquisition-defined";

/// Reads the value of a `$SPILLOVER` or `SPILL` keyword.
pub fn parse_spillover(value: &str) -> Result<SpilloverMatrix, CompError> {
    let mut fields: Vec<&str> = value.split(',').map(str::trim).collect();
    // Some writers end the value with a comma.
    while fields.last().is_some_and(|f| f.is_empty()) {
        fields.pop();
    }
    let n: usize = fields
        .first()
        .and_then(|f| f.parse().ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            CompError::Parse("a spillover keyword must start with its number of parameters".into())
        })?;
    let expected = n.checked_mul(n).and_then(|sq| sq.checked_add(n + 1));
    if expected != Some(fields.len()) {
        return Err(CompError::Parse(format!(
            "a spillover keyword for {n} parameters needs {n} names and {} values, and this one has {} fields after the count",
            n.saturating_mul(n),
            fields.len() - 1
        )));
    }
    let detectors: Vec<String> = fields[1..=n].iter().map(|f| (*f).to_string()).collect();
    let values = fields[n + 1..]
        .iter()
        .map(|f| {
            f.parse::<f64>()
                .map_err(|_| CompError::Parse(format!("{f:?} is not a number")))
        })
        .collect::<Result<Vec<f64>, CompError>>()?;
    SpilloverMatrix::compensation(ACQUISITION_NAME, detectors, values)
}

/// Writes a compensation matrix as the value of a `$SPILLOVER` keyword.
///
/// Only a matrix with one output per detector, in the same order, fits the
/// keyword. A spectral matrix does not.
pub fn format_spillover(matrix: &SpilloverMatrix) -> Result<String, CompError> {
    let detectors = matrix.detectors();
    let square = matrix.outputs().len() == detectors.len()
        && matrix
            .outputs()
            .iter()
            .zip(detectors)
            .all(|(o, d)| o.detector == *d);
    if !square {
        return Err(CompError::Invalid(
            "only a matrix with one output per detector, in the same order, fits a spillover keyword".into(),
        ));
    }
    if let Some(bad) = detectors.iter().find(|d| d.contains(',')) {
        return Err(CompError::Invalid(format!(
            "detector name {bad:?} holds a comma and cannot go into a spillover keyword"
        )));
    }
    let mut text = detectors.len().to_string();
    for detector in detectors {
        text.push(',');
        text.push_str(detector);
    }
    for value in matrix.values() {
        text.push(',');
        text.push_str(&value.to_string());
    }
    Ok(text)
}

/// The compensation matrix stored in `file`, if it has one.
///
/// A matrix that says nothing (see [`SpilloverMatrix::is_identity`]) is
/// returned like any other, so that the caller can tell "no compensation
/// set up" from "no matrix at all".
pub fn acquisition_matrix<S: ReadAt>(file: &FcsFile<S>) -> Result<Option<SpilloverMatrix>, CompError> {
    for keyword in SPILLOVER_KEYWORDS {
        if let Some(value) = file.keyword(keyword)? {
            if !value.trim().is_empty() {
                return parse_spillover(&value).map(Some);
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyword_is_read_row_by_row() {
        let matrix = parse_spillover("3,FITC-A,PE-A,APC-A,1,0.25,0,0.08,1,0.1,0,0.03,1").unwrap();
        assert_eq!(matrix.name, ACQUISITION_NAME);
        assert_eq!(matrix.detectors(), ["FITC-A", "PE-A", "APC-A"]);
        assert_eq!(matrix.value(0, 1), Some(0.25));
        assert_eq!(matrix.value(1, 0), Some(0.08));
        assert_eq!(matrix.value(2, 1), Some(0.03));
        assert_eq!(matrix.output_names(), ["Comp-FITC-A", "Comp-PE-A", "Comp-APC-A"]);
        assert!(!matrix.spectral);
    }

    #[test]
    fn spaces_and_a_trailing_comma_are_tolerated() {
        let matrix = parse_spillover(" 2, A , B ,1, 0.5 ,0,1, ").unwrap();
        assert_eq!(matrix.detectors(), ["A", "B"]);
        assert_eq!(matrix.values(), [1.0, 0.5, 0.0, 1.0]);
    }

    #[test]
    fn a_keyword_survives_a_round_trip() {
        let text = "2,B5 (575)-A,V6 (515)-A,1,0.0021,0,1";
        let matrix = parse_spillover(text).unwrap();
        assert_eq!(format_spillover(&matrix).unwrap(), text);
        assert_eq!(
            parse_spillover(&format_spillover(&matrix).unwrap()).unwrap(),
            matrix
        );
    }

    #[test]
    fn broken_keywords_are_refused() {
        for text in [
            "",
            "x,A,1",
            "0",
            "2,A,B,1,0,0",
            "2,A,B,1,0,0,1,5",
            "2,A,B,1,zero,0,1",
            "2,A,A,1,0,0,1",
        ] {
            assert!(parse_spillover(text).is_err(), "{text:?} was accepted");
        }
    }

    #[test]
    fn a_spectral_matrix_does_not_fit_the_keyword() {
        use crate::matrix::Output;
        let detectors = vec!["A".to_string(), "B".to_string()];
        let matrix =
            SpilloverMatrix::spectral("s", vec![Output::new("A")], detectors, vec![1.0, 0.5]).unwrap();
        assert!(format_spillover(&matrix).is_err());
    }
}
