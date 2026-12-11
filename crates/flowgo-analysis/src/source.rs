//! The events of a sample, read for the gating engine from the event cache.

use std::fmt;

use flowgo_cache::{Column, ColumnKey, EventCache, SourceId, ValueType, Values};
use flowgo_comp::Unmixer;
use flowgo_fcs::scale::flowjo_value;
use flowgo_fcs::{FcsFile, ReadAt};
use flowgo_gate::{EventSource, GatingTree, ParameterId, Rule, SourceError};

use crate::error::AnalysisError;
use crate::formula::BoundFormula;

/// Events of each input read at a time while a derived parameter is
/// computed.
pub const DERIVED_BLOCK: u64 = 1 << 16;

/// The parameters of one sample as the gating engine reads them, backed by
/// columns of the [`EventCache`].
///
/// A parameter's position is its position in the FCS file. The compensated
/// or unmixed parameters of the sample's matrix follow the file's own, in
/// the order of [`Unmixer::output_names`]; [`sample_parameters`] gives the
/// names in that order.
///
/// # Memory
///
/// The source holds column handles and no values. Each
/// [`read`](EventSource::read) brings in the cache window that covers the
/// block, charged to the memory budget, copies the block out and lets go of
/// the window before it returns. It never holds one window while it asks
/// for another, so it cannot be part of a wait between threads, and the
/// budget is free to drop the window as soon as it needs the room.
///
/// # Values
///
/// Values are what the cache stores, which is what the FCS reader decodes,
/// divided by the cytometer's FlowJo rescale the way FlowJo divides (see
/// [`flowjo_value`]). That is the value path FlowJo's stored counts were
/// reproduced with.
#[derive(Debug, Clone)]
pub struct CacheSource {
    source: SourceId,
    events: u64,
    slots: Vec<Option<Slot>>,
}

#[derive(Debug, Clone)]
struct Slot {
    column: Column,
    rescale: f64,
    fingerprint: u128,
}

impl CacheSource {
    /// A source with no parameters yet, for the data set `source` of
    /// `events` events.
    pub fn new(source: SourceId, events: u64) -> CacheSource {
        CacheSource {
            source,
            events,
            slots: Vec::new(),
        }
    }

    /// Gives the parameter at `parameter` the values of `column`, each
    /// divided by `rescale` as FlowJo divides. A rescale of 1 leaves the
    /// values as they are.
    ///
    /// # Errors
    ///
    /// When the column is not as long as the sample.
    pub fn set(&mut self, parameter: ParameterId, column: Column, rescale: f64) -> Result<(), AnalysisError> {
        if column.len() != self.events {
            return Err(AnalysisError::Invalid(format!(
                "a column of {} events cannot be a parameter of a sample of {}",
                column.len(),
                self.events
            )));
        }
        if self.slots.len() <= parameter {
            self.slots.resize_with(parameter + 1, || None);
        }
        let fingerprint = fingerprint(self.source, column.key(), rescale);
        self.slots[parameter] = Some(Slot {
            column,
            rescale,
            fingerprint,
        });
        Ok(())
    }

    /// The data set the columns are of.
    pub fn source_id(&self) -> SourceId {
        self.source
    }

    /// Whether the parameter at `parameter` can be read.
    pub fn has(&self, parameter: ParameterId) -> bool {
        self.slots.get(parameter).is_some_and(Option::is_some)
    }

    /// Gives the parameter at `parameter` the values of a derived
    /// parameter: `formula` computed from parameters this source holds
    /// already.
    ///
    /// The result is a cache column filed under a hash of the formula's
    /// arithmetic and of the fingerprints of its inputs, so it is computed
    /// once and found again until an input or the formula changes. The
    /// values are computed from the inputs as the gating engine reads them,
    /// after the FlowJo rescale, and stored as 32-bit floats. About
    /// [`DERIVED_BLOCK`] events of each input are in memory at a time,
    /// charged to the cache's budget.
    ///
    /// # Errors
    ///
    /// When the source does not hold an input, or the cache cannot read
    /// an input or store the result.
    pub fn add_derived(
        &mut self,
        cache: &EventCache,
        parameter: ParameterId,
        formula: &BoundFormula,
    ) -> Result<(), AnalysisError> {
        if let Some(missing) = formula.inputs().iter().find(|input| !self.has(**input)) {
            return Err(AnalysisError::Invalid(format!(
                "the parameter at position {missing} is needed for a derived parameter and is not loaded"
            )));
        }
        let key = ColumnKey::Derived(derived_key(formula, |input| self.fingerprint(input)));
        let column = match cache.lookup(self.source, key)? {
            Some(column) => column,
            None => self.build_derived(cache, key, formula)?,
        };
        self.set(parameter, column, 1.0)
    }

    fn build_derived(
        &mut self,
        cache: &EventCache,
        key: ColumnKey,
        formula: &BoundFormula,
    ) -> Result<Column, AnalysisError> {
        let inputs = formula.inputs().len();
        // Per event of a block: each input, the formula's working values
        // (a few columns deep), the result and its narrowed copy.
        let per_event = 8 * (inputs as u64 + 4) + 8 + 4;
        let scratch = DERIVED_BLOCK.saturating_mul(per_event);
        let mut builder =
            cache.builder_with_scratch(self.source, self.events, &[(key, ValueType::F32)], scratch)?;
        let block = usize::try_from(DERIVED_BLOCK).unwrap_or(usize::MAX);
        let mut columns: Vec<Vec<f64>> = vec![Vec::new(); inputs];
        let mut out = Vec::new();
        let mut narrow: Vec<f32> = Vec::new();
        let mut first = 0_u64;
        while first < self.events {
            let n = usize::try_from((self.events - first).min(DERIVED_BLOCK)).unwrap_or(block);
            for (column, input) in columns.iter_mut().zip(formula.inputs()) {
                column.resize(n, 0.0);
                self.read(*input, first, column)
                    .map_err(|e| AnalysisError::Invalid(e.to_string()))?;
            }
            let views: Vec<&[f64]> = columns.iter().map(Vec::as_slice).collect();
            out.resize(n, 0.0);
            formula.evaluate(&views, &mut out);
            narrow.clear();
            narrow.extend(out.iter().map(|v| *v as f32));
            builder.push_f32(0, &narrow)?;
            first += n as u64;
        }
        let mut built = builder.finish()?;
        built
            .pop()
            .ok_or_else(|| AnalysisError::Invalid("the cache built no column".into()))
    }

    /// The source for the parameters `wanted` of a sample.
    ///
    /// Positions below the file's parameter count are the file's own
    /// parameters. Missing columns are built in one pass over the file.
    /// Positions from there on are the outputs of `unmixer`, which are
    /// computed and cached the first time they are asked for. `rescale` is
    /// the cytometer's FlowJo rescale, `flowgo_fcs::scale::flowjo_rescale`
    /// of `$CYT`, or 1.
    ///
    /// Not checked against FlowJo: the rescale is applied to compensated
    /// and unmixed values after the matrix. FlowJo may apply it before,
    /// which differs in the last digits only.
    ///
    /// # Errors
    ///
    /// When a position is beyond the sample's parameters, the matrix does
    /// not fit the file, or the cache cannot build a column.
    pub fn for_sample<S: ReadAt>(
        cache: &EventCache,
        file: &FcsFile<S>,
        source: SourceId,
        unmixer: Option<&Unmixer>,
        wanted: &[ParameterId],
        rescale: f64,
    ) -> Result<CacheSource, AnalysisError> {
        let own = file.parameters().len();
        let outputs = unmixer.map_or(0, |unmixer| unmixer.output_names().len());
        if let Some(beyond) = wanted.iter().find(|p| **p >= own + outputs) {
            return Err(AnalysisError::Invalid(format!(
                "the sample has {} parameters, so none at position {beyond}",
                own + outputs
            )));
        }
        let mut result = CacheSource::new(source, file.event_count());
        let raw: Vec<ParameterId> = wanted.iter().copied().filter(|p| *p < own).collect();
        if !raw.is_empty() {
            for (parameter, column) in raw.iter().zip(cache.columns(file, source, &raw)?) {
                result.set(*parameter, column, rescale)?;
            }
        }
        if let Some(unmixer) = unmixer.filter(|_| wanted.iter().any(|p| *p >= own)) {
            for (output, column) in unmixer.columns(cache, file, source)?.into_iter().enumerate() {
                if wanted.contains(&(own + output)) {
                    result.set(own + output, column, rescale)?;
                }
            }
        }
        Ok(result)
    }
}

/// The names of a sample's parameters by position: the file's own `$PnN`
/// names, then the outputs of its matrix.
pub fn sample_parameters<S: ReadAt>(file: &FcsFile<S>, unmixer: Option<&Unmixer>) -> Vec<String> {
    let mut names: Vec<String> = file.parameters().iter().map(|p| p.name.clone()).collect();
    if let Some(unmixer) = unmixer {
        names.extend(unmixer.output_names().iter().cloned());
    }
    names
}

/// The parameters the gates of a tree are on, in order, each once: what a
/// [`CacheSource`] must hold to evaluate the tree.
pub fn gate_parameters(tree: &GatingTree) -> Vec<ParameterId> {
    let mut parameters = Vec::new();
    for population in tree.populations() {
        if let Rule::Gate(gate) = &population.rule {
            let (x, y) = gate.parameters();
            parameters.push(x);
            parameters.extend(y);
        }
    }
    parameters.sort_unstable();
    parameters.dedup();
    parameters
}

/// The cache key of a derived parameter: a 128-bit FNV-1a hash of the
/// formula's arithmetic and of its inputs' fingerprints, in order.
fn derived_key(formula: &BoundFormula, fingerprint: impl Fn(ParameterId) -> u128) -> u128 {
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash = (hash ^ u128::from(*byte)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
    };
    // Change the domain when the way values are computed changes in a way
    // the formula does not show, so that old columns are not reused.
    feed(b"flowgo derived parameter v1 f32\0");
    feed(formula.canonical().as_bytes());
    feed(&[0]);
    for input in formula.inputs() {
        feed(&fingerprint(*input).to_le_bytes());
    }
    hash
}

/// A number that changes whenever the values of a column can: with the data
/// set, with the column's key (which for a derived column is a hash of the
/// arithmetic that produces it) and with the rescale. 128-bit FNV-1a.
fn fingerprint(source: SourceId, key: ColumnKey, rescale: f64) -> u128 {
    let (kind, id) = match key {
        ColumnKey::Parameter(index) => (1_u8, u128::from(index)),
        ColumnKey::Derived(id) => (2_u8, id),
    };
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash = (hash ^ u128::from(*byte)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
    };
    feed(source.as_bytes());
    feed(&[kind]);
    feed(&id.to_le_bytes());
    feed(&rescale.to_bits().to_le_bytes());
    // Zero is what a source without fingerprints returns.
    hash.max(1)
}

impl EventSource for CacheSource {
    fn event_count(&self) -> u64 {
        self.events
    }

    fn read(&mut self, parameter: ParameterId, first_event: u64, out: &mut [f64]) -> Result<(), SourceError> {
        let missing = || -> SourceError {
            Box::new(Missing {
                parameter,
                first_event,
            })
        };
        let slot = self
            .slots
            .get(parameter)
            .and_then(Option::as_ref)
            .ok_or_else(missing)?;
        if first_event
            .checked_add(out.len() as u64)
            .is_none_or(|end| end > self.events)
        {
            return Err(missing());
        }
        let grid = slot.column.window_events();
        let mut next = first_event;
        let mut filled = 0;
        while filled < out.len() {
            // One window at a time, dropped at the end of each turn.
            let window = slot.column.window(next / grid)?;
            let from = usize::try_from(next - window.first_event()).map_err(|_| missing())?;
            let take = (window.len() - from).min(out.len() - filled);
            let out = &mut out[filled..filled + take];
            match window.values() {
                Values::F32(values) => {
                    for (out, value) in out.iter_mut().zip(&values[from..from + take]) {
                        *out = f64::from(*value);
                    }
                }
                Values::F64(values) => out.copy_from_slice(&values[from..from + take]),
            }
            if slot.rescale != 1.0 {
                for value in out.iter_mut() {
                    *value = flowjo_value(*value, slot.rescale);
                }
            }
            filled += take;
            next += take as u64;
        }
        Ok(())
    }

    fn fingerprint(&self, parameter: ParameterId) -> u128 {
        self.slots
            .get(parameter)
            .and_then(Option::as_ref)
            .map_or(0, |slot| slot.fingerprint)
    }
}

/// A read of something the source does not hold.
#[derive(Debug)]
struct Missing {
    parameter: ParameterId,
    first_event: u64,
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the sample's source has no parameter {} with events from {}",
            self.parameter, self.first_event
        )
    }
}

impl std::error::Error for Missing {}
