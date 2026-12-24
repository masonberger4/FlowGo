//! The math behind one event's value of a parameter FlowGo calculates
//! (`math.event`). For a compensated or unmixed one that is the event's
//! detector values, the matrix and what the solve gives; for a derived one,
//! the values its formula names and each operation.
//!
//! A population's median cannot be worked out from the medians of what went
//! in, so the math of such a parameter is that of one event, and a statistic
//! of one opens to the event it was read from.

use std::path::Path;

use flowgo_analysis::WorkedStep;
use flowgo_comp::{EventWork, SpilloverMatrix, Unmixer};
use flowgo_fcs::FcsFile;
use flowgo_fcs::scale::flowjo_value;
use flowgo_gate::{EventMask, EventSource, PopulationId, StatWork, Work};
use serde_json::json;

use crate::analysis::Sampled;
use crate::derived::SampleDerived;
use crate::error::AppError;
use crate::gating::StatSpec;
use crate::math::{
    EventMathArgs, Math, MathEvent, MathInput, MathRow, MathStep, MathTable, Open, arg, called, input, num,
    place, population_name, step,
};
use crate::plot;
use crate::session::Session;

/// With more detectors than this the sum is not written out: the table
/// above it holds its parts.
const WRITTEN_OUT: usize = 6;

/// The first event of the population with each of these values, counted
/// from 1.
fn events_with<S: EventSource + ?Sized>(
    source: &mut S,
    parameter: usize,
    mask: Option<&EventMask>,
    values: &[f64],
) -> Result<Vec<(f64, u64)>, AppError> {
    let mut found: Vec<(f64, u64)> = Vec::new();
    let mut wanted = values.to_vec();
    let events = source.event_count();
    plot::check_mask(mask, events)?;
    let mut block = vec![0.0; flowgo_gate::CHUNK_EVENTS];
    for (first, len) in plot::blocks(0..events) {
        if wanted.is_empty() {
            break;
        }
        let block = &mut block[..len];
        source
            .read(parameter, first, block)
            .map_err(|e| plot::read_error(&e))?;
        plot::selected(mask, first as usize, len, |at| {
            if let Some(which) = wanted.iter().position(|value| *value == block[at]) {
                found.push((wanted.swap_remove(which), first + at as u64 + 1));
            }
        });
    }
    // In the order they were asked for.
    found.sort_by_key(|(value, _)| values.iter().position(|other| other == value));
    Ok(found)
}

/// The events of the population before and after `event`, all counted from 0.
fn neighbours(mask: Option<&EventMask>, event: u64, events: u64) -> (Option<u64>, Option<u64>) {
    let member = |at: &u64| mask.is_none_or(|mask| mask.contains(*at as usize));
    ((0..event).rev().find(member), (event + 1..events).find(member))
}

/// What a row of the matrix is called in a table: its label, such as "PE"
/// or "AF 1", or else the parameter's name.
fn short(sample: &Sampled, output: usize) -> String {
    let position = sample.file_parameters() + output;
    let label = sample.described(position).0;
    label.unwrap_or(&sample.names[position]).to_owned()
}

fn row(cells: Vec<String>) -> MathRow {
    MathRow { cells, open: None }
}

fn columns(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Puts the working of one event's value into words.
fn write(
    sample: &Sampled,
    matrix: &SpilloverMatrix,
    unmixer: &Unmixer,
    output: usize,
    work: &EventWork,
    open: impl Fn(usize) -> Open,
) -> Math {
    let stain = short(sample, output);
    let own = &work.detectors[work.own_detector];
    let mut math = Math {
        formula: if matrix.spectral {
            let weights = if matrix.weights().is_some() {
                ", each detector counting by its weight"
            } else {
                ""
            };
            format!(
                "The amounts of all the matrix's rows that together come closest to the event's detector values (least squares{weights}). For one row that is the sum of value × coefficient over the detectors"
            )
        } else {
            "The event's detector values × the inverse of the matrix. For one parameter that is the sum of value × coefficient over the detectors".into()
        },
        ..Math::default()
    };
    math.inputs.push(input("Matrix", matrix.name.clone()));

    math.tables.push(MathTable {
        title: "The detectors of this event".into(),
        about: format!(
            "Each detector's value times its coefficient. The coefficients are {stain}'s row of the solved matrix. Times {stain}'s own signature they add up to 1, and times any other row's signature to 0, but for rounding."
        ),
        columns: vec![
            "Detector".into(),
            format!("Signature of {stain}"),
            "Value".into(),
            "Coefficient".into(),
            "Value × coefficient".into(),
        ],
        rows: work
            .detectors
            .iter()
            .map(|d| {
                row(vec![
                    d.detector.clone(),
                    num(d.signature),
                    num(d.measured),
                    num(d.coefficient),
                    num(d.part),
                ])
            })
            .collect(),
        totals: Vec::new(),
    });

    if let Some(glow) = &work.autofluorescence {
        let taken: f64 = glow.rows.iter().map(|r| r.taken).sum();
        math.tables.push(MathTable {
            title: "Autofluorescence taken out".into(),
            about: format!(
                "What the value would be if the matrix had no autofluorescence rows, and what each row takes out of it: its amount in this event × how much {stain} one unit of it is mistaken for."
            ),
            columns: columns(&["Row", "Amount", "Mistaken per unit", "Taken out"]),
            rows: glow
                .rows
                .iter()
                .map(|r| MathRow {
                    cells: vec![short(sample, r.output), num(r.amount), num(r.mistaken), num(r.taken)],
                    open: Some(open(r.output)),
                })
                .collect(),
            totals: [
                ("Without these rows", glow.without),
                ("Taken out", taken),
                ("With them", glow.without - taken),
            ]
            .iter()
            .map(|(name, value)| vec![(*name).to_owned(), String::new(), String::new(), num(*value)])
            .collect(),
        });
    }

    math.tables.push(MathTable {
        title: format!("Where the light in {} comes from", own.detector),
        about: format!(
            "Each row's amount in this event × what one unit of it leaves in {}, the detector {stain} is named after.",
            own.detector
        ),
        columns: columns(&["Row", "Amount", "Per unit", "Light"]),
        rows: work
            .stains
            .iter()
            .map(|s| MathRow {
                cells: vec![short(sample, s.output), num(s.amount), num(s.share), num(s.light)],
                open: (s.output != output).then(|| open(s.output)),
            })
            .collect(),
        totals: [
            ("All together", own.fitted),
            ("Measured", own.measured),
            ("Not explained", own.measured - own.fitted),
        ]
        .iter()
        .map(|(name, value)| vec![(*name).to_owned(), String::new(), String::new(), num(*value)])
        .collect(),
    });

    if work.detectors.len() > work.stains.len() {
        math.tables.push(MathTable {
            title: "How close the fit comes".into(),
            about: "What all the rows together give in each detector, against what was measured. The rows cannot match more detectors than there are rows, so something is left.".into(),
            columns: columns(&["Detector", "Measured", "All rows together", "Not explained"]),
            rows: work
                .detectors
                .iter()
                .map(|d| {
                    row(vec![
                        d.detector.clone(),
                        num(d.measured),
                        num(d.fitted),
                        num(d.measured - d.fitted),
                    ])
                })
                .collect(),
            totals: Vec::new(),
        });
    } else {
        math.notes.push("The matrix has as many rows as detectors, so the parts add back up to every detector's value, but for rounding.".into());
    }

    let sum = if work.detectors.len() <= WRITTEN_OUT {
        work.detectors
            .iter()
            .map(|d| format!("{} × {}", arg(d.measured), arg(d.coefficient)))
            .collect::<Vec<_>>()
            .join(" + ")
    } else {
        format!(
            "the sum of value × coefficient over the {} detectors",
            work.detectors.len()
        )
    };
    math.steps
        .push(step("Added up in the order of the detectors", sum, work.value));
    let single = f64::from(work.value as f32);
    if single != work.value {
        math.steps.push(step(
            "Kept in single precision",
            format!("{} rounded", num(work.value)),
            single,
        ));
    }
    if sample.rescale != 1.0 {
        math.steps.push(step(
            "In the units FlowJo shows for this cytometer, in single precision",
            format!("{} ÷ {}", num(single), num(sample.rescale)),
            flowjo_value(single, sample.rescale),
        ));
        math.notes.push(format!(
            "The tables are in the units of the file. FlowJo and FlowGo show values divided by {}.",
            num(sample.rescale)
        ));
    }
    if !unmixer.skipped().is_empty() {
        math.notes.push(format!(
            "The file has no {}, so the matrix was applied without it.",
            unmixer.skipped().join(", ")
        ));
    }
    math.notes
        .extend(unmixer.notes().iter().map(|note| format!("Weighting: {note}.")));
    math.notes
        .push("Amounts in the tables are before rounding to single precision.".into());
    math.notes.push("This is the textbook calculation. FlowGo's compensated and unmixed values have not been compared with FlowJo's own.".into());
    math
}

/// The math of one event's value of a result of the sample's matrix. The
/// detectors' values are read from the file, as the unmixing does.
fn unmixed_event(
    sample: &Sampled,
    matrix: Option<&SpilloverMatrix>,
    parameter: usize,
    event: u64,
    open: impl Fn(usize) -> Open,
) -> Result<Math, AppError> {
    let (Some(unmixer), Some(matrix)) = (sample.unmixer.as_ref(), matrix) else {
        return Err(AppError::internal("The sample's matrix is not there."));
    };
    let output = parameter - sample.file_parameters();
    let path = Path::new(&sample.record.path);
    let fcs = |e| AppError::fcs(path, &e);
    let file = FcsFile::open(path).map_err(fcs)?;
    let mut reader = file.events_in(event..event + 1, 1).map_err(fcs)?;
    let block = reader
        .next_block()
        .map_err(fcs)?
        .ok_or_else(|| AppError::internal("The event could not be read."))?;
    let raw = unmixer
        .inputs()
        .iter()
        .map(|input| block.value(0, *input))
        .collect::<Result<Vec<f64>, _>>()
        .map_err(fcs)?;
    let work = unmixer
        .work(matrix, output, &raw)
        .map_err(|e| AppError::internal(format!("The matrix could not be worked through: {e}.")))?;
    Ok(write(sample, matrix, unmixer, output, &work, |other| {
        open(sample.file_parameters() + other)
    }))
}

/// A number of a formula, or what stands in its place.
fn shown(value: f64) -> String {
    if value.is_nan() {
        "not a number".into()
    } else if value.is_infinite() {
        if value > 0.0 { "infinity" } else { "-infinity" }.into()
    } else {
        num(value)
    }
}

/// One operation of a formula with its numbers filled in.
fn written_out(step: &WorkedStep) -> String {
    let inside = |value: f64| {
        let text = shown(value);
        if text.starts_with('-') {
            format!("({text})")
        } else {
            text
        }
    };
    match step.values[..] {
        [x, y] if !step.function => format!("{} {} {}", inside(x), step.sign, inside(y)),
        [x] if !step.function => format!("{}({})", step.sign, shown(x)),
        _ => {
            let values: Vec<String> = step.values.iter().map(|value| shown(*value)).collect();
            format!("{}({})", step.sign, values.join(", "))
        }
    }
}

/// Puts the working of one event's derived value into words. `values` are
/// the event's values of the formula's inputs.
fn write_derived(
    sample: &Sampled,
    derived: &SampleDerived,
    values: &[f64],
    open: impl Fn(usize) -> Open,
) -> Math {
    let mut math = Math {
        formula: derived.text.clone(),
        ..Math::default()
    };
    for (position, value) in derived.formula.inputs().iter().zip(values) {
        math.inputs.push(MathInput {
            name: called(sample, *position),
            value: Some(shown(*value)),
            open: sample.calculated().contains(position).then(|| open(*position)),
        });
    }
    let work = derived.formula.work(values);
    math.steps.extend(work.steps.iter().map(|step| MathStep {
        what: String::new(),
        math: written_out(step),
        result: Some(shown(step.result)),
    }));
    let mut value = work.value;
    if !value.is_finite() {
        value = 0.0;
        math.steps.push(step(
            "Not a finite number, so the event is given 0",
            shown(work.value),
            value,
        ));
        math.notes.push("A division by zero or the logarithm of a negative number gives no finite number. FlowGo then uses 0, so that plots and gates can place the event. Whether FlowJo does the same is not checked.".into());
    }
    let single = f64::from(value as f32);
    if single != value || math.steps.is_empty() {
        math.steps.push(step(
            "Kept in single precision",
            format!("{} rounded", num(value)),
            single,
        ));
    }
    if work.steps.len() > 1 {
        math.notes
            .push(format!("FlowGo reads the formula as {}.", derived.reads_as));
    }
    math.notes
        .push("The values that went in are the ones plots, gates and statistics use.".into());
    math.notes
        .push("FlowGo's derived parameters have not been compared with FlowJo's own.".into());
    math
}

impl Session {
    /// The math behind one event's compensated, unmixed or derived value.
    pub fn event_math(&self, arguments: &EventMathArgs) -> Result<Math, AppError> {
        // The sample and its matrix, as they are at one moment.
        let (sample, matrix) = {
            let guard = self.lock();
            let open = guard.as_ref().ok_or_else(AppError::no_workspace)?;
            let sample = Sampled::of(open, arguments.sample)?;
            let matrix = open
                .model
                .matrix_of(&sample.key)
                .and_then(|id| open.model.matrix(id))
                .cloned();
            (sample, matrix)
        };
        let parameter = arguments.parameter;
        sample.check(parameter)?;
        if !sample.calculated().contains(&parameter) {
            let name = called(&sample, parameter);
            return Err(AppError::invalid(if parameter < sample.file_parameters() {
                format!("{name} is measured by the cytometer, not calculated.")
            } else {
                format!(
                    "{name} is not a compensated, unmixed or derived parameter, and only those show the math of one event."
                )
            }));
        }

        let population = arguments.population.map(PopulationId);
        let (held, mut source) = self.evaluate(&sample, &[parameter])?;
        let mask = match population {
            Some(id) => Some(held.mask(id).ok_or_else(|| sample.not_shown(id.0))?),
            None => None,
        };
        let events = source.event_count();
        let number = match arguments.event {
            Some(number) => number,
            None => {
                let middle = self
                    .middle(&sample, arguments.population, parameter)?
                    .ok_or_else(|| {
                        AppError::not_found(format!(
                            "{} has no events to show the math of.",
                            population_name(&sample, population)
                        ))
                    })?;
                let found = events_with(&mut source, parameter, mask, &[middle])?;
                found
                    .first()
                    .map(|(_, event)| *event)
                    .ok_or_else(|| AppError::internal("The event at the median was not found."))?
            }
        };
        let Some(event) = number.checked_sub(1).filter(|event| *event < events) else {
            return Err(AppError::invalid(format!(
                "{} has events 1 to {events}, so no event {number}.",
                sample.record.name
            )));
        };

        let open = |other: usize| Open {
            command: "math.event",
            args: json!({
                "sample": sample.id,
                "population": arguments.population,
                "parameter": other,
                "event": number,
            }),
        };
        let mut math = if let Some(derived) = sample.formula_at(parameter) {
            let mut values = Vec::new();
            for input in derived.formula.inputs() {
                let mut value = [0.0];
                source
                    .read(*input, event, &mut value)
                    .map_err(|e| plot::read_error(&e))?;
                values.push(value[0]);
            }
            write_derived(&sample, derived, &values, open)
        } else {
            unmixed_event(&sample, matrix.as_ref(), parameter, event, open)?
        };
        math.title = format!("{} of event {number}", called(&sample, parameter));
        math.place = place(&sample, population);
        let (previous, next) = neighbours(mask, event, events);
        math.event = Some(MathEvent {
            number,
            of: events,
            previous: previous.map(|at| at + 1),
            next: next.map(|at| at + 1),
        });
        if mask.is_some_and(|mask| !mask.contains(event as usize)) {
            math.notes.insert(
                0,
                format!("This event is not in {}.", population_name(&sample, population)),
            );
        }
        // The number every plot, gate and statistic reads for this event.
        let mut shown = [0.0];
        source
            .read(parameter, event, &mut shown)
            .map_err(|e| plot::read_error(&e))?;
        math.result = Some(shown[0]).filter(|value| value.is_finite()).map(num);
        if math.result.is_none() {
            math.notes
                .push("A value that went in has no number for this event, or the result is too large, so this has no value.".into());
        }
        Ok(math)
    }

    /// The value of the event in the middle of a population, or nothing
    /// when it is empty.
    fn middle(
        &self,
        sample: &Sampled,
        population: Option<u64>,
        parameter: usize,
    ) -> Result<Option<f64>, AppError> {
        let median = StatSpec {
            population,
            stat: "median".into(),
            parameter: Some(parameter),
            percentile: None,
            of: None,
        };
        Ok(match self.statistic_work(sample, &median)?.1.work {
            Work::Percentile(at) => at.map(|at| at.low),
            _ => None,
        })
    }

    /// Events that show how a statistic's values came about, each with its
    /// value: those a percentile lies between, or the one in the middle for
    /// a statistic over all events. None for a parameter FlowGo does not
    /// calculate event by event.
    pub(crate) fn example_events(
        &self,
        sample: &Sampled,
        request: &StatSpec,
        work: &StatWork,
    ) -> Result<Vec<(f64, u64)>, AppError> {
        let own = sample.calculated();
        let Some(parameter) = request.parameter.filter(|position| own.contains(position)) else {
            return Ok(Vec::new());
        };
        let values: Vec<f64> = match &work.work {
            Work::Percentile(Some(at)) if at.low == at.high => vec![at.low],
            Work::Percentile(Some(at)) => vec![at.low, at.high],
            Work::Moments(_) | Work::ChannelMean(_) | Work::LogMean { .. } | Work::Mode { .. } => self
                .middle(sample, request.population, parameter)?
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        if values.is_empty() {
            return Ok(Vec::new());
        }
        let (held, mut source) = self.evaluate(sample, &[parameter])?;
        let mask = request.population.and_then(|id| held.mask(PopulationId(id)));
        events_with(&mut source, parameter, mask, &values)
    }
}
