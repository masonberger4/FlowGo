//! Which samples are far from the rest of their plate: whose share of one
//! population differs from the plate's median by much more than the shares
//! of the others do.
//!
//! The interface has the shares already, for its sample list, and hands
//! them to `plate.far`. `math.far` gives the working for one sample, from
//! the same code. The limits are FlowGo's own.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::AppError;
use crate::math::{Math, MathStep, MathTable, Open, input, num, opens, row, step};
use crate::plate::{HeatmapArgs, HeatmapStat};
use crate::sample::SampleRecord;
use crate::session::Session;

/// Fewer samples than this do not show what is usual.
const ENOUGH: usize = 5;
/// How many robust standard deviations from the median is far.
const FAR: f64 = 3.5;
/// Percentage points that are never far, however alike the others are.
const NEAR: f64 = 2.0;
/// Makes the median distance a standard deviation for normal data.
const TO_SD: f64 = 1.4826;

/// The arguments of `plate.far`.
#[derive(Debug, Deserialize)]
pub struct FarArgs {
    /// A sample and its share in percent, or nothing when it has none.
    pub shares: Vec<(u64, Option<f64>)>,
}

/// One sample that is far from its plate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FarSample {
    /// The sample.
    pub sample: u64,
    /// The median share of its plate.
    pub usual: f64,
    /// How far from it a sample may be before it is marked, in percentage
    /// points.
    pub limit: f64,
}

/// The arguments of `math.far`.
#[derive(Debug, Deserialize)]
pub struct FarMathArgs {
    /// The sample.
    pub sample: u64,
    /// The population's names from the top of the tree down.
    pub path: Vec<String>,
}

/// What is usual on a plate.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spread {
    median: f64,
    /// The median distance from the median, which a few bad wells do not
    /// move.
    distance: f64,
}

fn median(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut sorted: Vec<f64> = values.collect();
    sorted.sort_unstable_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    let high = *sorted.get(middle)?;
    Some(if sorted.len() % 2 == 1 {
        high
    } else {
        f64::midpoint(sorted[middle - 1], high)
    })
}

impl Spread {
    /// Nothing when there are too few shares to say.
    fn of(shares: &[f64]) -> Option<Spread> {
        if shares.len() < ENOUGH {
            return None;
        }
        let median_share = median(shares.iter().copied())?;
        Some(Spread {
            median: median_share,
            distance: median(shares.iter().map(|share| (share - median_share).abs()))?,
        })
    }

    fn deviation(&self) -> f64 {
        TO_SD * self.distance
    }

    fn limit(&self) -> f64 {
        (FAR * self.deviation()).max(NEAR)
    }

    fn is_far(&self, share: f64) -> bool {
        (share - self.median).abs() > self.limit()
    }
}

/// Samples are compared when they are of one plate and have the same
/// parameters.
fn plate_of(sample: &SampleRecord) -> (Option<&str>, &str) {
    (sample.plate(), &sample.panel)
}

impl Session {
    /// The samples whose share is far from the median of their plate.
    pub fn plate_far(&self, arguments: &FarArgs) -> Result<Vec<FarSample>, AppError> {
        let guard = self.lock();
        let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
        let mut plates: BTreeMap<_, Vec<(u64, f64)>> = BTreeMap::new();
        for (id, share) in &arguments.shares {
            // One that was removed meanwhile is on no plate.
            if let (Some(sample), Some(share)) = (open.samples.get(id), share) {
                plates.entry(plate_of(sample)).or_default().push((*id, *share));
            }
        }
        let mut far = Vec::new();
        for plate in plates.values() {
            let shares: Vec<f64> = plate.iter().map(|(_, share)| *share).collect();
            let Some(spread) = Spread::of(&shares) else {
                continue;
            };
            far.extend(
                plate
                    .iter()
                    .filter(|(_, share)| spread.is_far(*share))
                    .map(|(sample, _)| FarSample {
                        sample: *sample,
                        usual: spread.median,
                        limit: spread.limit(),
                    }),
            );
        }
        Ok(far)
    }

    /// Why a sample is, or is not, marked as far from its plate.
    pub fn far_math(&self, arguments: &FarMathArgs) -> Result<Math, AppError> {
        let Some(name) = arguments.path.last() else {
            return Err(AppError::invalid(
                "Name a population: all events are 100% everywhere.",
            ));
        };
        let (own, plate, samples) = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            let own = open.samples.get(&arguments.sample).ok_or_else(|| {
                AppError::not_found(format!("The workspace has no sample {}.", arguments.sample))
            })?;
            let samples: Vec<u64> = open
                .samples
                .iter()
                .filter(|(_, sample)| plate_of(sample) == plate_of(own) && Path::new(&sample.path).is_file())
                .map(|(id, _)| *id)
                .collect();
            (own.place(), own.plate().map(str::to_owned), samples)
        };
        let mut cells = self
            .plate_heatmap(&HeatmapArgs {
                samples,
                of: HeatmapStat {
                    path: arguments.path.clone(),
                    stat: "freq_parent".to_owned(),
                    parameter: None,
                    percentile: None,
                },
            })?
            .cells;
        cells.retain(|cell| cell.value.is_some());
        cells.sort_by(|a, b| {
            a.value
                .unwrap_or(0.0)
                .total_cmp(&b.value.unwrap_or(0.0))
                .then_with(|| a.name.cmp(&b.name))
        });
        let shares: Vec<f64> = cells.iter().filter_map(|cell| cell.value).collect();
        let share = cells
            .iter()
            .find(|cell| cell.sample == arguments.sample)
            .and_then(|cell| cell.value);
        let percent = |sample: u64| Open {
            command: "math.heatmap",
            args: json!({ "sample": sample, "path": arguments.path, "stat": "freq_parent" }),
        };

        let mut math = Math {
            title: format!("Is {name} far from its plate?"),
            place: format!("{} · {own}", arguments.path.join(" / ")),
            formula: format!(
                "A sample is marked when its percent of parent is further from the median of its plate than {FAR} robust standard deviations and than {NEAR} percentage points"
            ),
            ..Math::default()
        };
        if let Some(share) = share {
            math.inputs.push(opens(
                "Percent of parent in this sample",
                share,
                Some(percent(arguments.sample)),
            ));
        }
        math.inputs
            .push(input("Samples compared", shares.len().to_string()));
        let spread = Spread::of(&shares);
        if let Some(spread) = &spread {
            math.steps.push(MathStep {
                what: "The median of the plate".into(),
                math: format!("the middle of the {} percents in the table", shares.len()),
                result: Some(num(spread.median)),
            });
            math.steps.push(MathStep {
                what: "The usual distance from it".into(),
                math: "the middle of the distances in the table".into(),
                result: Some(num(spread.distance)),
            });
            math.steps.push(step(
                "The robust standard deviation",
                format!("{TO_SD} × {}", num(spread.distance)),
                spread.deviation(),
            ));
            math.steps.push(step(
                "How far is still usual",
                format!("the larger of {FAR} × {} and {NEAR}", num(spread.deviation())),
                spread.limit(),
            ));
            if let Some(share) = share {
                let distance = (share - spread.median).abs();
                math.steps.push(step(
                    "The distance of this sample",
                    format!("|{} − {}|", num(share), num(spread.median)),
                    distance,
                ));
                let (sign, verdict) = if spread.is_far(share) {
                    (">", "marked as far from the plate")
                } else {
                    ("≤", "not marked")
                };
                math.steps.push(MathStep {
                    what: "Compared".into(),
                    math: format!("{} {sign} {}", num(distance), num(spread.limit())),
                    result: Some(verdict.into()),
                });
                math.result = Some(verdict.into());
            }
            math.tables.push(MathTable {
                title: "The samples compared".into(),
                about:
                    "In the order of their percent. The distance is from the median, in percentage points."
                        .into(),
                columns: ["Sample", "Percent of parent", "Distance"]
                    .map(str::to_owned)
                    .to_vec(),
                rows: cells
                    .iter()
                    .filter_map(|cell| {
                        let value = cell.value?;
                        let distance = (value - spread.median).abs();
                        Some(row(
                            vec![cell.name.clone(), num(value), num(distance)],
                            Some(percent(cell.sample)),
                        ))
                    })
                    .collect(),
                totals: Vec::new(),
            });
        }
        if share.is_none() {
            math.notes.push(format!(
                "This sample has no percent of {name} to compare: it lacks the population, its parent holds no events, or its file cannot be read."
            ));
        }
        if spread.is_none() {
            math.notes.push(format!(
                "Fewer than {ENOUGH} samples do not show what is usual, so none is marked."
            ));
        }
        math.notes.push(match plate {
            Some(plate) => format!(
                "Compared are the samples of plate {plate} that have the same parameters and a percent of {name}."
            ),
            None => format!(
                "The file names no plate, so all samples without one that have the same parameters and a percent of {name} are compared."
            ),
        });
        math.notes.push(
            "The mark says that a sample differs, not that its gate is wrong: a control or another treatment can differ too.".into(),
        );
        math.notes.push(
            "A robust standard deviation is made from medians, so a few unusual samples do not hide themselves by widening it. The two limits are FlowGo's own and are not taken from FlowJo.".into(),
        );
        Ok(math)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn far(shares: &[f64]) -> Vec<usize> {
        let Some(spread) = Spread::of(shares) else {
            return Vec::new();
        };
        (0..shares.len())
            .filter(|at| spread.is_far(shares[*at]))
            .collect()
    }

    #[test]
    fn finds_the_one_bad_well() {
        assert_eq!(far(&[80.0, 81.0, 40.0, 82.0, 79.0, 80.5]), [2]);
    }

    #[test]
    fn leaves_small_differences_on_a_tight_plate_alone() {
        assert_eq!(far(&[80.0, 80.0, 80.0, 80.0, 81.5]), [0_usize; 0]);
        assert_eq!(far(&[80.0, 80.0, 80.0, 80.0, 82.5]), [4]);
    }

    #[test]
    fn marks_none_on_a_plate_that_varies_or_with_too_few_wells() {
        assert_eq!(far(&[10.0, 25.0, 40.0, 55.0, 70.0, 85.0]), [0_usize; 0]);
        assert_eq!(far(&[90.0, 90.0, 90.0, 10.0]), [0_usize; 0]);
    }
}
