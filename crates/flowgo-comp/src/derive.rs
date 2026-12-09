//! Compensated and unmixed parameters as columns of the event cache.
//!
//! The outputs of an [`Unmixer`] are stored in the cache as derived columns,
//! next to the columns of the file's own parameters. Each output's
//! [`ColumnKey`] is a hash of its coefficients and of the parameters they
//! apply to. So the cache holds an output for as long as nothing about its
//! computation changes, and an edited matrix asks for columns under new
//! keys, which are then computed. The columns of the old matrix are never
//! asked for again and age out of the cache like any other unused pack.

use flowgo_cache::{CacheError, Column, ColumnKey, EventCache, SourceId, ValueType};
use flowgo_fcs::{FcsFile, ReadAt};
use sha2::{Digest, Sha256};

use crate::error::CompError;
use crate::unmix::Unmixer;

/// Bytes of the FCS file read per step, as in the cache's own builds.
const BLOCK_BYTES: usize = 1 << 20;

/// Starts every key hash. Change it when the way outputs are computed
/// changes in a way the coefficients do not show, so that columns computed
/// the old way are not reused.
const KEY_DOMAIN: &[u8] = b"flowgo-comp derived column v1";

impl Unmixer {
    /// The cache key of output `output` stored as `value_type`.
    ///
    /// Two unmixers give an output the same key exactly when they compute it
    /// from the same parameters with the same coefficients. The matrix's
    /// name and the output's name play no part.
    pub fn column_key(&self, output: usize, value_type: ValueType) -> Option<ColumnKey> {
        let coefficients = self.coefficients(output)?;
        let mut hash = Sha256::new();
        hash.update(KEY_DOMAIN);
        hash.update([match value_type {
            ValueType::F32 => 1u8,
            ValueType::F64 => 2u8,
        }]);
        hash.update((self.inputs().len() as u64).to_le_bytes());
        for input in self.inputs() {
            hash.update((*input as u64).to_le_bytes());
        }
        for coefficient in coefficients {
            hash.update(coefficient.to_bits().to_le_bytes());
        }
        let digest = hash.finalize();
        let mut id = [0u8; 16];
        id.copy_from_slice(&digest[..16]);
        Some(ColumnKey::Derived(u128::from_le_bytes(id)))
    }

    /// The outputs for `file` as cache columns of 32-bit floats, in the
    /// order of [`Unmixer::output_names`]. See [`Unmixer::columns_as`].
    pub fn columns<S: ReadAt>(
        &self,
        cache: &EventCache,
        file: &FcsFile<S>,
        source: SourceId,
    ) -> Result<Vec<Column>, CompError> {
        self.columns_as(cache, file, source, ValueType::F32)
    }

    /// The outputs for `file` as cache columns stored as `value_type`.
    ///
    /// `source` must be [`SourceId::of`] the same file, and the unmixer must
    /// have been made for it (see [`Unmixer::for_file`]). Outputs that are
    /// in the cache are returned as they are. The missing ones are computed
    /// together in one pass over the FCS file, in 64-bit floats, and stored.
    /// The raw detectors are read straight from the file, so they do not
    /// take up cache space unless something else asks for them.
    ///
    /// Memory use does not depend on the size of the file: about 1 MiB of
    /// events is in memory at a time, charged to the cache's budget.
    pub fn columns_as<S: ReadAt>(
        &self,
        cache: &EventCache,
        file: &FcsFile<S>,
        source: SourceId,
        value_type: ValueType,
    ) -> Result<Vec<Column>, CompError> {
        let parameters = file.parameters().len();
        if let Some(bad) = self.inputs().iter().find(|input| **input >= parameters) {
            return Err(CompError::Mismatch(format!(
                "the matrix was prepared for a file with a parameter {bad}, and this file has {parameters}"
            )));
        }
        let keys: Vec<ColumnKey> = (0..self.output_names().len())
            .filter_map(|output| self.column_key(output, value_type))
            .collect();
        let mut found = Vec::with_capacity(keys.len());
        for key in &keys {
            found.push(cache.lookup(source, *key)?);
        }
        let missing: Vec<usize> = (0..keys.len())
            .filter(|output| found[*output].is_none())
            .collect();
        if !missing.is_empty() {
            let built = self.build(cache, file, source, &missing, &keys, value_type)?;
            for (output, column) in missing.iter().zip(built) {
                found[*output] = Some(column);
            }
        }
        found.into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| {
            CompError::Cache(CacheError::Invalid(
                "a column vanished while it was being built".into(),
            ))
        })
    }

    /// The outputs that are in the cache already, without computing any.
    pub fn cached(
        &self,
        cache: &EventCache,
        source: SourceId,
        value_type: ValueType,
    ) -> Result<Vec<Option<Column>>, CompError> {
        (0..self.output_names().len())
            .filter_map(|output| self.column_key(output, value_type))
            .map(|key| cache.lookup(source, key).map_err(CompError::from))
            .collect()
    }

    /// Computes the outputs `missing` in one pass over `file` and stores
    /// them as one pack.
    fn build<S: ReadAt>(
        &self,
        cache: &EventCache,
        file: &FcsFile<S>,
        source: SourceId,
        missing: &[usize],
        keys: &[ColumnKey],
        value_type: ValueType,
    ) -> Result<Vec<Column>, CompError> {
        let specs: Vec<(ColumnKey, ValueType)> =
            missing.iter().map(|output| (keys[*output], value_type)).collect();
        let events = file.event_count();
        let row_bytes = file.layout().event_bytes().max(1);
        let block_events = (BLOCK_BYTES / row_bytes).max(1);
        // Per event of a block: the raw row, one decoded value, one running
        // sum per output and one value on its way into the pack.
        let per_event = row_bytes as u64 + 8 + 8 * missing.len() as u64 + 8;
        let scratch = (block_events as u64).saturating_mul(per_event);
        let mut builder = cache.builder_with_scratch(source, events, &specs, scratch)?;

        let mut sums: Vec<Vec<f64>> = vec![Vec::new(); missing.len()];
        let mut narrow: Vec<f32> = Vec::new();
        let mut reader = file.events_in(0..events, block_events)?;
        while let Some(block) = reader.next_block()? {
            self.accumulate(
                missing,
                block.len(),
                |input, buffer| Ok(block.column(self.inputs()[input], buffer)?),
                &mut sums,
            )?;
            for (slot, sum) in sums.iter().enumerate() {
                match value_type {
                    ValueType::F32 => {
                        narrow.clear();
                        narrow.extend(sum.iter().map(|v| *v as f32));
                        builder.push_f32(slot, &narrow)?;
                    }
                    ValueType::F64 => builder.push_f64(slot, sum)?,
                }
            }
        }
        Ok(builder.finish()?)
    }
}
