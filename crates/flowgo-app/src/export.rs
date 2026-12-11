//! Exporting the events of a population as FCS or CSV files, from one
//! sample or many, each to its own file or concatenated into one, with an
//! optional cap on events per sample (downsampling).
//!
//! * **What is written.** Every event of the population, or a cap of them
//!   picked at random with a fixed seed, so the same export twice gives the
//!   same file. Parameters are the sample's own and the results of its
//!   matrix (`Comp-` parameters), or the ones asked for, by name.
//! * **FCS** files are FCS 3.1 of 32-bit floats. Values are in the file's
//!   own units: for a cytometer FlowJo rescales, such as the ZE5, they are
//!   written before the rescale, so the file opens in FlowGo and FlowJo
//!   with the same values the sample shows. The source file's keywords are
//!   copied, except those that describe its layout, and except its
//!   spillover matrix when the results of a matrix are written, since they
//!   are already compensated. Three keywords record where the events came
//!   from: `FLOWGO SOURCE`, `FLOWGO POPULATION` and `FLOWGO EVENTS` (the
//!   population's count before any cap).
//! * **CSV** files have one header row of parameter names and the values as
//!   FlowGo shows them, after any rescale.
//! * **Concatenated** files hold the events of every sample in order and a
//!   last parameter, `SampleID`, numbering the samples from 1, as FlowJo's
//!   concatenation does. Their keywords are the first sample's.
//!
//! Memory use is one block of events per parameter, whatever the size of
//! the samples. Each file is written beside its target and moved into
//! place when it is complete.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use flowgo_fcs::FcsFile;
use flowgo_fcs::write::{FcsWriter, WriteParameter};
use flowgo_gate::{EventMask, EventSource, PopulationId};
use serde::{Deserialize, Serialize};

use crate::analysis::Sampled;
use crate::error::AppError;
use crate::layout::{at_name_path, file_part, name_path};
use crate::plot::{check_mask, read_error, selected};
use crate::session::Session;

/// Events read at once, per parameter. A multiple of 64, as `selected`
/// needs.
const BLOCK: usize = 4096;
/// Seed of the random pick of events when a cap is set.
const SEED: u64 = 0x466c_6f77_476f_0001;
/// The name of the parameter that numbers the samples of a concatenation.
const SAMPLE_ID: &str = "SampleID";

/// The kind of file to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EventFormat {
    /// FCS 3.1, 32-bit floats.
    Fcs,
    /// Comma-separated values with a header row.
    Csv,
}

impl EventFormat {
    fn extension(self) -> &'static str {
        match self {
            EventFormat::Fcs => "fcs",
            EventFormat::Csv => "csv",
        }
    }
}

/// What `events.export` is asked.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportEventsArgs {
    /// The sample that `population` belongs to.
    pub sample: u64,
    /// The population, or none for every event.
    #[serde(default)]
    pub population: Option<u64>,
    /// The samples to export, each with the population that has the same
    /// path of names as `population` on `sample`. Without it, `sample`.
    #[serde(default)]
    pub samples: Option<Vec<u64>>,
    /// FCS or CSV.
    pub format: EventFormat,
    /// Parameter names to write, in order. Without them, every parameter
    /// of the first sample.
    #[serde(default)]
    pub parameters: Option<Vec<String>>,
    /// The most events written from each sample.
    #[serde(default)]
    pub downsample: Option<u64>,
    /// One file for all the samples.
    #[serde(default)]
    pub concatenate: bool,
    /// The file to write, or the folder for one file per sample when
    /// several samples are exported without concatenating.
    pub path: PathBuf,
}

/// One file written.
#[derive(Debug, Clone, Serialize)]
pub struct ExportedFile {
    /// Where it was written.
    pub path: PathBuf,
    /// Events written.
    pub events: u64,
    /// The file's size.
    pub bytes: u64,
}

/// What `events.export` did.
#[derive(Debug, Clone, Serialize)]
pub struct ExportedEvents {
    /// The files written, in order.
    pub files: Vec<ExportedFile>,
    /// Samples left out, and why.
    pub warnings: Vec<String>,
}

/// One sample to export: what it is, its population there, and how many
/// events of it go out.
struct Part {
    sample: Sampled,
    population: Option<u64>,
    /// The parameter positions to write, in the order asked.
    positions: Vec<usize>,
    /// The population's events.
    count: u64,
    /// Events written, after the cap.
    kept: u64,
}

impl Session {
    /// Writes the events of a population as FCS or CSV files.
    pub fn export_events(&self, arguments: &ExportEventsArgs) -> Result<ExportedEvents, AppError> {
        if arguments.path.as_os_str().is_empty() {
            return Err(AppError::invalid("The export needs a file name."));
        }
        if arguments.downsample == Some(0) {
            return Err(AppError::invalid(
                "The number of events to keep must be at least 1.",
            ));
        }
        let origin = self.sampled(arguments.sample)?;
        let path_of_names = match arguments.population {
            Some(id) => Some(name_path(&origin, id).ok_or_else(|| {
                AppError::not_found(format!("{} has no population {id}.", origin.record.name))
            })?),
            None => None,
        };
        let names: Vec<String> = match &arguments.parameters {
            Some(names) if names.is_empty() => {
                return Err(AppError::invalid("The export needs at least one parameter."));
            }
            Some(names) => names.clone(),
            None => origin.names.clone(),
        };
        let ids = arguments
            .samples
            .clone()
            .unwrap_or_else(|| vec![arguments.sample]);
        if ids.is_empty() {
            return Err(AppError::invalid("The export needs at least one sample."));
        }

        let mut warnings = Vec::new();
        let mut parts = Vec::new();
        for id in ids {
            let sample = self.sampled(id)?;
            let population = match (&path_of_names, arguments.population) {
                (None, _) => None,
                (Some(_), Some(own)) if id == origin.id => Some(own),
                (Some(path), _) => match at_name_path(&sample, path) {
                    Some(found) => Some(found),
                    None => {
                        warnings.push(format!(
                            "{} has no population {}, so it was left out.",
                            sample.record.name,
                            path.join("/")
                        ));
                        continue;
                    }
                },
            };
            let mut positions = Vec::with_capacity(names.len());
            let mut missing = None;
            for name in &names {
                match sample.position(name) {
                    Some(at) => positions.push(at),
                    None => {
                        missing = Some(name.clone());
                        break;
                    }
                }
            }
            if let Some(name) = missing {
                warnings.push(format!(
                    "{} has no parameter {name}, so it was left out.",
                    sample.record.name
                ));
                continue;
            }
            let count = match self.population_mask(&sample, population, &[]) {
                Ok((mask, events)) => mask.as_ref().map_or(events, EventMask::count),
                Err(error) => {
                    warnings.push(format!("{} was left out: {}", sample.record.name, error.message));
                    continue;
                }
            };
            let kept = arguments.downsample.map_or(count, |cap| cap.min(count));
            parts.push(Part {
                sample,
                population,
                positions,
                count,
                kept,
            });
        }
        if parts.is_empty() {
            return Err(AppError::not_found(match warnings.first() {
                Some(first) => format!("Nothing could be exported. {first}"),
                None => "Nothing could be exported.".to_owned(),
            }));
        }

        let several = parts.len() > 1;
        let population_part = path_of_names
            .as_ref()
            .and_then(|path| path.last())
            .map_or_else(|| "All events".to_owned(), String::clone);
        let mut files = Vec::new();
        if arguments.concatenate || !several {
            let path = with_extension(&arguments.path, arguments.format);
            files.push(self.write_file(
                &parts,
                &names,
                arguments.format,
                arguments.concatenate && several,
                &path,
            )?);
        } else {
            fs::create_dir_all(&arguments.path).map_err(|e| io_error(&arguments.path, &e))?;
            let mut used: Vec<PathBuf> = Vec::new();
            for part in &parts {
                let stem = format!(
                    "{}_{}",
                    file_part(&part.sample.record.name),
                    file_part(&population_part)
                );
                let mut path = arguments
                    .path
                    .join(format!("{stem}.{}", arguments.format.extension()));
                let mut n = 2;
                while used.contains(&path) {
                    path = arguments
                        .path
                        .join(format!("{stem}-{n}.{}", arguments.format.extension()));
                    n += 1;
                }
                used.push(path.clone());
                files.push(self.write_file(
                    std::slice::from_ref(part),
                    &names,
                    arguments.format,
                    false,
                    &path,
                )?);
            }
        }
        Ok(ExportedEvents { files, warnings })
    }

    /// The membership of a population of a sample, or `None` for every
    /// event, and the sample's event count.
    pub(crate) fn population_mask(
        &self,
        sample: &Sampled,
        population: Option<u64>,
        extra: &[usize],
    ) -> Result<(Option<EventMask>, u64), AppError> {
        match population {
            None => {
                let source = self.source(sample, extra)?;
                Ok((None, source.event_count()))
            }
            Some(id) => {
                let (held, source) = self.evaluate(sample, extra)?;
                let mask = held.mask(PopulationId(id)).cloned().ok_or_else(|| {
                    AppError::not_found(format!("population {id} cannot be evaluated on it."))
                })?;
                Ok((Some(mask), source.event_count()))
            }
        }
    }

    /// Writes the parts into one file at `path`, through a `.part` file.
    fn write_file(
        &self,
        parts: &[Part],
        names: &[String],
        format: EventFormat,
        sample_ids: bool,
        path: &Path,
    ) -> Result<ExportedFile, AppError> {
        let mut part_path = path.to_path_buf().into_os_string();
        part_path.push(".part");
        let part_path = PathBuf::from(part_path);
        let written = (|| -> Result<u64, AppError> {
            let out =
                BufWriter::with_capacity(1 << 20, File::create(&part_path).map_err(|e| io_error(path, &e))?);
            let total: u64 = parts.iter().map(|part| part.kept).sum();
            let mut sink = match format {
                EventFormat::Fcs => {
                    let first = &parts[0];
                    let mut parameters: Vec<WriteParameter> = first
                        .positions
                        .iter()
                        .map(|at| {
                            let (label, range) = first.sample.described(*at);
                            WriteParameter {
                                name: first.sample.names[*at].clone(),
                                label: label.map(str::to_owned),
                                range,
                            }
                        })
                        .collect();
                    if sample_ids {
                        parameters.push(WriteParameter::new(SAMPLE_ID, (parts.len() + 1) as f64));
                    }
                    let keywords = self.keywords(parts, path, &first.sample, first.population.is_some())?;
                    Sink::Fcs(
                        FcsWriter::new(out, &parameters, total, &keywords).map_err(|e| io_error(path, &e))?,
                    )
                }
                EventFormat::Csv => {
                    let mut out = out;
                    let mut header: Vec<String> = names.iter().map(|name| csv_field(name)).collect();
                    if sample_ids {
                        header.push(SAMPLE_ID.to_owned());
                    }
                    writeln!(out, "{}", header.join(",")).map_err(|e| io_error(path, &e))?;
                    Sink::Csv(out)
                }
            };
            for (number, part) in parts.iter().enumerate() {
                let id = sample_ids.then_some((number + 1) as f32);
                self.write_part(part, id, format, &mut sink, path)?;
            }
            let out = match sink {
                Sink::Fcs(writer) => writer.finish().map_err(|e| io_error(path, &e))?,
                Sink::Csv(out) => out,
            };
            let file = out.into_inner().map_err(|e| io_error(path, e.error()))?;
            file.sync_all().map_err(|e| io_error(path, &e))?;
            Ok(total)
        })();
        let events = match written {
            Ok(events) => events,
            Err(error) => {
                let _ = fs::remove_file(&part_path);
                return Err(error);
            }
        };
        if let Err(error) = fs::rename(&part_path, path) {
            let _ = fs::remove_file(&part_path);
            return Err(io_error(path, &error));
        }
        Ok(ExportedFile {
            path: path.to_path_buf(),
            events,
            bytes: fs::metadata(path).map_or(0, |meta| meta.len()),
        })
    }

    /// The events of one part, block by block.
    fn write_part(
        &self,
        part: &Part,
        sample_id: Option<f32>,
        format: EventFormat,
        sink: &mut Sink,
        path: &Path,
    ) -> Result<(), AppError> {
        let sample = &part.sample;
        let (mask, _) = self.population_mask(sample, part.population, &part.positions)?;
        let mut source = self.source(sample, &part.positions)?;
        let events = source.event_count();
        check_mask(mask.as_ref(), events)?;
        let mut pick = Pick::new(part.count, part.kept, SEED ^ sample.id);
        // Values go out in the file's units for FCS, and as shown for CSV.
        let factor = match format {
            EventFormat::Fcs => sample.rescale,
            EventFormat::Csv => 1.0,
        };
        let width = part.positions.len() + usize::from(sample_id.is_some());
        let mut columns = vec![vec![0.0f64; BLOCK]; part.positions.len()];
        let mut row = vec![0.0f32; width];
        let mut line = String::new();
        let mut first = 0u64;
        let mut failure: Option<AppError> = None;
        while first < events {
            let len = (events - first).min(BLOCK as u64) as usize;
            for (column, at) in columns.iter_mut().zip(&part.positions) {
                source
                    .read(*at, first, &mut column[..len])
                    .map_err(|e| read_error(&e))?;
            }
            selected(mask.as_ref(), first as usize, len, |place| {
                if failure.is_some() || !pick.next() {
                    return;
                }
                let result = match sink {
                    Sink::Fcs(writer) => {
                        for (value, column) in row.iter_mut().zip(&columns) {
                            *value = (column[place] * factor) as f32;
                        }
                        if let Some(id) = sample_id {
                            row[width - 1] = id;
                        }
                        writer.write_event(&row)
                    }
                    Sink::Csv(out) => {
                        line.clear();
                        for (n, column) in columns.iter().enumerate() {
                            if n > 0 {
                                line.push(',');
                            }
                            let value = (column[place] * factor) as f32;
                            if value.is_finite() {
                                line.push_str(&value.to_string());
                            }
                        }
                        if let Some(id) = sample_id {
                            line.push(',');
                            line.push_str(&id.to_string());
                        }
                        line.push('\n');
                        out.write_all(line.as_bytes())
                    }
                };
                if let Err(error) = result {
                    failure = Some(io_error(path, &error));
                }
            });
            if let Some(error) = failure.take() {
                return Err(error);
            }
            first += len as u64;
        }
        Ok(())
    }

    /// The keywords of an FCS export: the first sample's own, without its
    /// spillover matrix when results of a matrix are written, and FlowGo's
    /// record of where the events came from.
    fn keywords(
        &self,
        parts: &[Part],
        path: &Path,
        first: &Sampled,
        gated: bool,
    ) -> Result<Vec<(String, String)>, AppError> {
        let source_path = Path::new(&first.record.path);
        let file = FcsFile::open(source_path).map_err(|e| AppError::fcs(source_path, &e))?;
        let compensated = parts.iter().any(|part| {
            part.positions
                .iter()
                .any(|at| (part.sample.file_parameters()..part.sample.matrix_end()).contains(at))
        });
        let mut keywords = Vec::with_capacity(file.keywords().len() + 4);
        for keyword in file.keywords().iter() {
            let upper = keyword.key.to_ascii_uppercase();
            if upper == "$FIL" || upper.starts_with("FLOWGO ") {
                continue;
            }
            if compensated && matches!(upper.as_str(), "$SPILLOVER" | "SPILL" | "$SPILL" | "$COMP") {
                continue;
            }
            let value = file
                .keyword_value(keyword)
                .map_err(|e| AppError::fcs(source_path, &e))?;
            keywords.push((keyword.key.to_owned(), value.into_owned()));
        }
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        keywords.push(("$FIL".to_owned(), name));
        let sources: Vec<&str> = parts
            .iter()
            .map(|part| part.sample.record.name.as_str())
            .collect();
        keywords.push(("FLOWGO SOURCE".to_owned(), sources.join(", ")));
        let population = if gated {
            parts[0]
                .population
                .and_then(|id| name_path(&parts[0].sample, id))
                .map_or_else(String::new, |path| path.join("/"))
        } else {
            "All events".to_owned()
        };
        keywords.push(("FLOWGO POPULATION".to_owned(), population));
        let counts: Vec<String> = parts.iter().map(|part| part.count.to_string()).collect();
        keywords.push(("FLOWGO EVENTS".to_owned(), counts.join(", ")));
        Ok(keywords)
    }
}

enum Sink {
    Fcs(FcsWriter<BufWriter<File>>),
    Csv(BufWriter<File>),
}

/// A uniform random pick of `want` of `of` events, made one event at a
/// time in order (Knuth's selection sampling): exactly `want` are picked,
/// and every set of that size is equally likely.
struct Pick {
    left: u64,
    want: u64,
    state: u64,
}

impl Pick {
    fn new(of: u64, want: u64, seed: u64) -> Pick {
        Pick {
            left: of,
            want: want.min(of),
            state: seed,
        }
    }

    /// Whether the next event is picked.
    fn next(&mut self) -> bool {
        if self.left == 0 {
            return false;
        }
        let take = if self.want == self.left {
            true
        } else if self.want == 0 {
            false
        } else {
            // splitmix64
            self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            // Picked with probability want / left.
            ((u128::from(z) * u128::from(self.left)) >> 64) < u128::from(self.want)
        };
        self.left -= 1;
        if take {
            self.want -= 1;
        }
        take
    }
}

fn with_extension(path: &Path, format: EventFormat) -> PathBuf {
    let mut path = path.to_path_buf();
    if path.extension().is_none() {
        path.set_extension(format.extension());
    }
    path
}

fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

fn io_error(path: &Path, error: &io::Error) -> AppError {
    AppError::new("io", format!("{} could not be written: {error}.", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_exactly_the_number_asked() {
        for (of, want) in [(0, 0), (10, 0), (10, 10), (10, 3), (100_000, 777), (5, 9)] {
            let mut pick = Pick::new(of, want, 42);
            let taken = (0..of).filter(|_| pick.next()).count() as u64;
            assert_eq!(taken, want.min(of), "{want} of {of}");
        }
    }

    #[test]
    fn picks_spread_over_the_events() {
        let mut pick = Pick::new(100_000, 10_000, 7);
        let picked: Vec<u64> = (0..100_000).filter(|_| pick.next()).collect();
        let first_half = picked.iter().filter(|at| **at < 50_000).count();
        assert!((4_700..5_300).contains(&first_half), "{first_half}");
    }

    #[test]
    fn csv_fields_are_quoted() {
        assert_eq!(csv_field("FSC-A"), "FSC-A");
        assert_eq!(csv_field("B5 (575), PE"), "\"B5 (575), PE\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
    }
}
