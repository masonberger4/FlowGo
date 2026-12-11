//! Plate heat maps: one statistic of one population, for every well of a
//! plate.
//!
//! The interface names the samples, the population by its path of names
//! from the top of the gating tree, and the statistic. A parameter is named
//! by its short name, since the samples of a plate may not all carry it at
//! the same position. The engine answers with one cell per sample: where
//! its well sits on the plate and the value. A sample that lacks the
//! population or the parameter, or whose file cannot be read, still gets
//! its cell, without a value and with the reason, so one bad well never
//! empties the plate.

use serde::{Deserialize, Serialize};

use crate::analysis::{Sampled, StatArgs};
use crate::error::AppError;
use crate::gating::StatSpec;
use crate::session::Session;

/// The arguments of `plate.heatmap`.
#[derive(Debug, Deserialize)]
pub struct HeatmapArgs {
    /// The samples, usually those of one plate.
    pub samples: Vec<u64>,
    /// The population's names from the top of the tree down. Empty is all
    /// events.
    #[serde(default)]
    pub path: Vec<String>,
    /// The statistic, as `stats.compute` names it. `freq_of` is not offered.
    pub stat: String,
    /// The parameter's short name, for a statistic of a parameter.
    #[serde(default)]
    pub parameter: Option<String>,
    /// The percentile, 0 to 100, for `percentile`.
    #[serde(default)]
    pub percentile: Option<f64>,
}

/// One sample on the plate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeatmapCell {
    /// The sample.
    pub sample: u64,
    /// The sample's name.
    pub name: String,
    /// The well as the file names it, such as `A01`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub well: Option<String>,
    /// The well's row, counted from 0 at A.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
    /// The well's column, counted from 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    /// The statistic. Nothing when it has no value.
    pub value: Option<f64>,
    /// Why there is no value, when something stands in the way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The reply of `plate.heatmap`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeatmapReply {
    /// One cell per sample, in the order asked.
    pub cells: Vec<HeatmapCell>,
    /// The smallest value on the plate.
    pub low: Option<f64>,
    /// The largest value on the plate.
    pub high: Option<f64>,
}

/// The row and column, from 0, of a well such as `A01`, `a1` or `H12`.
/// Rows run A to P and columns 1 to 24, which covers 96 and 384 wells.
pub fn well_position(well: &str) -> Option<(u32, u32)> {
    let well = well.trim();
    let mut chars = well.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    if !('A'..='P').contains(&letter) {
        return None;
    }
    let digits = chars.as_str();
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let column: u32 = digits.parse().ok()?;
    if !(1..=24).contains(&column) {
        return None;
    }
    Some((letter as u32 - 'A' as u32, column - 1))
}

/// The well a file name starts with, as in `A01-Sample_001.fcs`.
pub(crate) fn well_of_name(name: &str) -> Option<&str> {
    let end = name
        .char_indices()
        .find(|(_, c)| !c.is_ascii_alphanumeric())
        .map_or(name.len(), |(at, _)| at);
    // A name that is only letters and digits, such as "B2.fcs" without its
    // ending, is a well; a longer word that happens to start like one is not.
    let head = &name[..end];
    well_position(head).map(|_| head)
}

impl Session {
    /// One statistic of one population for each of the samples, placed on
    /// their plate.
    pub fn plate_heatmap(&self, arguments: &HeatmapArgs) -> Result<HeatmapReply, AppError> {
        if arguments.stat == "freq_of" {
            return Err(AppError::invalid("A heat map cannot show the statistic freq_of."));
        }
        // The statistic itself is checked once, so a mistake in it is an
        // error and not the same reason in every well.
        StatSpec {
            population: None,
            stat: arguments.stat.clone(),
            parameter: arguments.parameter.as_ref().map(|_| 0),
            percentile: arguments.percentile,
            of: None,
        }
        .request()?;

        let mut cells = Vec::with_capacity(arguments.samples.len());
        for id in &arguments.samples {
            let sample = self.sampled(*id)?;
            let well = sample
                .record
                .well()
                .filter(|well| well_position(well).is_some())
                .or_else(|| well_of_name(&sample.record.name))
                .map(str::to_owned);
            let position = well.as_deref().and_then(well_position);
            let (value, problem) = match self.heatmap_value(&sample, arguments) {
                Ok(value) => (value, None),
                Err(error) => (None, Some(error.message)),
            };
            cells.push(HeatmapCell {
                sample: *id,
                name: sample.record.name.clone(),
                well,
                row: position.map(|(row, _)| row),
                column: position.map(|(_, column)| column),
                value,
                problem,
            });
        }
        let values = || cells.iter().filter_map(|cell| cell.value);
        let low = values().reduce(f64::min);
        let high = values().reduce(f64::max);
        Ok(HeatmapReply { cells, low, high })
    }

    fn heatmap_value(&self, sample: &Sampled, arguments: &HeatmapArgs) -> Result<Option<f64>, AppError> {
        let mut population = None;
        for name in &arguments.path {
            let found = sample.def.as_ref().and_then(|def| {
                def.populations()
                    .find(|(_, stored)| stored.parent == population && &stored.name == name)
            });
            let Some((id, _)) = found else {
                return Err(AppError::not_found(format!(
                    "{} has no population named {}.",
                    sample.record.name,
                    arguments.path.join(" / ")
                )));
            };
            population = Some(id);
        }
        let parameter = match &arguments.parameter {
            Some(name) => Some(sample.position(name).ok_or_else(|| {
                AppError::not_found(format!("{} has no parameter named {name}.", sample.record.name))
            })?),
            None => None,
        };
        let reply = self.statistics(&StatArgs {
            sample: sample.id,
            requests: vec![StatSpec {
                population: population.map(|id| id.0),
                stat: arguments.stat.clone(),
                parameter,
                percentile: arguments.percentile,
                of: None,
            }],
        })?;
        Ok(reply.values.first().copied().flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::{well_of_name, well_position};

    #[test]
    fn wells_are_read_padded_or_not() {
        assert_eq!(well_position("A01"), Some((0, 0)));
        assert_eq!(well_position("a1"), Some((0, 0)));
        assert_eq!(well_position(" H12 "), Some((7, 11)));
        assert_eq!(well_position("P24"), Some((15, 23)));
        assert_eq!(well_position("Q1"), None);
        assert_eq!(well_position("A0"), None);
        assert_eq!(well_position("A25"), None);
        assert_eq!(well_position("A"), None);
        assert_eq!(well_position("A123"), None);
        assert_eq!(well_position(""), None);
    }

    #[test]
    fn a_file_name_can_start_with_its_well() {
        assert_eq!(well_of_name("A01-Sample_001.fcs"), Some("A01"));
        assert_eq!(well_of_name("B2.fcs"), Some("B2"));
        assert_eq!(well_of_name("Blank-1.fcs"), None);
        assert_eq!(well_of_name("fortessa.fcs"), None);
    }
}
