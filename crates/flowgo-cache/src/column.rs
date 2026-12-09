//! Reading a cached column through windows charged to the memory budget.

use std::fs::File;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use flowgo_fcs::ReadAt;
use memmap2::Mmap;

use crate::error::CacheError;
use crate::format::{ColumnKey, ValueType};
use crate::map::map_read_only;
use crate::pool::Charged;
use crate::store::{Access, Shared};

/// Windows are charged in whole pages, as the system holds them.
const PAGE: u64 = 4096;

/// Memory the cache itself holds for each window in the pool.
const WINDOW_OVERHEAD: u64 = 256;

/// The bytes of memory a window of `bytes` bytes at `offset` in its file
/// occupies: every page it touches, including the pages it shares with its
/// neighbours at both ends.
fn charge(offset: u64, bytes: u64) -> Option<u64> {
    let first_page = offset / PAGE;
    let last_page = offset.checked_add(bytes.checked_sub(1)?)? / PAGE;
    (last_page - first_page + 1).checked_mul(PAGE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WindowKey {
    /// The pack, by its number in the cache's index.
    pub pack: u64,
    /// Offset in the pack file of the window's first value.
    pub offset: u64,
}

/// The bytes of one window.
pub(crate) enum WindowData {
    Mapped(Mmap),
    /// Read into memory. Stored as 64-bit words so the bytes are aligned for
    /// either value type.
    Heap {
        words: Vec<u64>,
        len: usize,
    },
}

impl WindowData {
    fn as_bytes(&self) -> &[u8] {
        match self {
            WindowData::Mapped(map) => map,
            WindowData::Heap { words, len } => &bytemuck::cast_slice::<u64, u8>(words)[..*len],
        }
    }
}

pub(crate) struct ColumnInner {
    pub shared: Arc<Shared>,
    pub pack: u64,
    pub path: PathBuf,
    pub key: ColumnKey,
    pub value_type: ValueType,
    /// Offset in the pack file of the column's first value.
    pub offset: u64,
    pub events: u64,
}

impl Drop for ColumnInner {
    fn drop(&mut self) {
        self.shared.unpin(self.pack);
    }
}

impl ColumnInner {
    fn load(&self, offset: u64, bytes: usize) -> Result<WindowData, CacheError> {
        let fail = |e| CacheError::io(&self.path, e);
        let file = File::open(&self.path).map_err(fail)?;
        // Mapping past the end of a file is an error only when the pages are
        // touched, so the length is checked here.
        let file_len = file.metadata().map_err(fail)?.len();
        if offset.checked_add(bytes as u64).is_none_or(|end| end > file_len) {
            return Err(CacheError::corrupt(
                &self.path,
                "the file is shorter than its header says",
            ));
        }
        let read = |file: &File| -> Result<WindowData, CacheError> {
            let mut words = Vec::<u64>::new();
            words
                .try_reserve_exact(bytes.div_ceil(8))
                .map_err(|_| CacheError::Invalid("out of memory reading a window".into()))?;
            words.resize(bytes.div_ceil(8), 0);
            ReadAt::read_exact_at(
                file,
                offset,
                &mut bytemuck::cast_slice_mut::<u64, u8>(&mut words)[..bytes],
            )
            .map_err(fail)?;
            Ok(WindowData::Heap { words, len: bytes })
        };
        let config = &self.shared.config;
        let counters = &self.shared.counters;
        let mapped = if config.access == Access::Mmap && bytes as u64 >= config.map_min_bytes {
            map_read_only(&file, offset, bytes)
                .inspect_err(|_| {
                    counters.map_fallbacks.fetch_add(1, Ordering::Relaxed);
                })
                .ok()
        } else {
            None
        };
        let data = match mapped {
            Some(map) => {
                counters.windows_mapped.fetch_add(1, Ordering::Relaxed);
                WindowData::Mapped(map)
            }
            None => {
                counters.windows_read.fetch_add(1, Ordering::Relaxed);
                read(&file)?
            }
        };
        // `Window::values` views the bytes as values without a check of its
        // own, so the check is made once here.
        let viewable = match self.value_type {
            ValueType::F32 => bytemuck::try_cast_slice::<u8, f32>(data.as_bytes()).is_ok(),
            ValueType::F64 => bytemuck::try_cast_slice::<u8, f64>(data.as_bytes()).is_ok(),
        };
        if !viewable {
            return Err(CacheError::corrupt(&self.path, "a column is not aligned"));
        }
        Ok(data)
    }
}

/// One cached column of one data set.
///
/// A column is a handle: it holds no values. Values are read a window at a
/// time with [`Column::window`]. Every column is cut into windows at the same
/// event numbers ([`CacheConfig::window_events`](crate::CacheConfig)), so
/// window `i` of two columns of one data set covers the same events.
///
/// While a `Column` or one of its [`Window`]s is alive, its pack file is not
/// deleted. Cloning is cheap.
#[derive(Clone)]
pub struct Column {
    inner: Arc<ColumnInner>,
}

impl std::fmt::Debug for Column {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Column")
            .field("key", &self.inner.key)
            .field("value_type", &self.inner.value_type)
            .field("events", &self.inner.events)
            .finish()
    }
}

impl Column {
    pub(crate) fn new(inner: ColumnInner) -> Column {
        Column {
            inner: Arc::new(inner),
        }
    }

    /// Which column of the data set this is.
    pub fn key(&self) -> ColumnKey {
        self.inner.key
    }

    /// The type the values are stored as.
    pub fn value_type(&self) -> ValueType {
        self.inner.value_type
    }

    /// Number of events.
    pub fn len(&self) -> u64 {
        self.inner.events
    }

    /// True when the data set has no events.
    pub fn is_empty(&self) -> bool {
        self.inner.events == 0
    }

    /// Events per window. The last window can hold fewer.
    pub fn window_events(&self) -> u64 {
        self.inner.shared.config.window_events
    }

    /// Number of windows.
    pub fn window_count(&self) -> u64 {
        self.inner.events.div_ceil(self.window_events())
    }

    /// Brings window `index` into memory, or returns it at once when it is
    /// already there.
    ///
    /// The window's bytes are charged to the memory budget until the window
    /// is dropped and the budget needs the room for something else. Hold a
    /// window only while its values are being read.
    pub fn window(&self, index: u64) -> Result<Window, CacheError> {
        let inner = &*self.inner;
        let grid = self.window_events();
        let first = index
            .checked_mul(grid)
            .filter(|first| *first < inner.events)
            .ok_or_else(|| CacheError::Invalid(format!("window {index} of {}", self.window_count())))?;
        let len = (inner.events - first).min(grid);
        let width = inner.value_type.width() as u64;
        let too_big = || CacheError::Invalid("a window does not fit in memory".into());
        let bytes = len
            .checked_mul(width)
            .and_then(|b| usize::try_from(b).ok())
            .ok_or_else(too_big)?;
        let offset = inner.offset + first * width;
        let key = WindowKey {
            pack: inner.pack,
            offset,
        };
        let charge = charge(offset, bytes as u64)
            .and_then(|pages| pages.checked_add(WINDOW_OVERHEAD))
            .ok_or_else(too_big)?;
        let data = inner
            .shared
            .windows
            .get_or_load(&key, charge, || inner.load(offset, bytes))?;
        Ok(Window {
            data,
            _column: self.clone(),
            value_type: inner.value_type,
            first,
        })
    }

    /// All windows in order. Each is brought into memory when the iterator
    /// reaches it.
    pub fn windows(&self) -> impl Iterator<Item = Result<Window, CacheError>> + '_ {
        (0..self.window_count()).map(|index| self.window(index))
    }

    /// Copies the values of the events in `range` to the end of `out`, as
    /// `f64`.
    pub fn read_into(&self, range: Range<u64>, out: &mut Vec<f64>) -> Result<(), CacheError> {
        if range.start > range.end || range.end > self.len() {
            return Err(CacheError::Invalid(format!(
                "events {}..{} of {}",
                range.start,
                range.end,
                self.len()
            )));
        }
        let grid = self.window_events();
        let mut next = range.start;
        while next < range.end {
            let window = self.window(next / grid)?;
            let from = (next - window.first_event()) as usize;
            let to = ((range.end - window.first_event()) as usize).min(window.len());
            match window.values() {
                Values::F32(values) => out.extend(values[from..to].iter().map(|v| f64::from(*v))),
                Values::F64(values) => out.extend_from_slice(&values[from..to]),
            }
            next = window.first_event() + to as u64;
        }
        Ok(())
    }
}

/// A run of consecutive values of one column, in memory.
pub struct Window {
    // Field order matters: the values are let go before the column, which
    // keeps the pack file from being deleted.
    data: Arc<Charged<WindowData>>,
    _column: Column,
    value_type: ValueType,
    first: u64,
}

impl Window {
    /// Index within the data set of the window's first event.
    pub fn first_event(&self) -> u64 {
        self.first
    }

    /// Number of values.
    pub fn len(&self) -> usize {
        self.data.as_bytes().len() / self.value_type.width()
    }

    /// True when the window holds no values. A window made by
    /// [`Column::window`] never does.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The values, exactly as they were decoded from the FCS file.
    pub fn values(&self) -> Values<'_> {
        // The cast cannot fail: `ColumnInner::load` made the same cast on the
        // same bytes before the window was handed out.
        match self.value_type {
            ValueType::F32 => Values::F32(bytemuck::cast_slice(self.data.as_bytes())),
            ValueType::F64 => Values::F64(bytemuck::cast_slice(self.data.as_bytes())),
        }
    }
}

impl std::fmt::Debug for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Window")
            .field("first_event", &self.first)
            .field("len", &self.len())
            .field("value_type", &self.value_type)
            .finish()
    }
}

/// The values of a [`Window`], in the type they are stored as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Values<'a> {
    /// 32-bit floats.
    F32(&'a [f32]),
    /// 64-bit floats.
    F64(&'a [f64]),
}

impl<'a> Values<'a> {
    /// Number of values.
    pub fn len(&self) -> usize {
        match self {
            Values::F32(values) => values.len(),
            Values::F64(values) => values.len(),
        }
    }

    /// True when there are no values.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// One value as `f64`, which holds every stored value exactly.
    pub fn get(&self, index: usize) -> Option<f64> {
        match self {
            Values::F32(values) => values.get(index).map(|v| f64::from(*v)),
            Values::F64(values) => values.get(index).copied(),
        }
    }

    /// Every value as `f64`. For a tight loop, match on the variant instead
    /// and work on the slice.
    pub fn iter(&self) -> impl Iterator<Item = f64> + 'a {
        let (narrow, wide): (&'a [f32], &'a [f64]) = match *self {
            Values::F32(values) => (values, &[]),
            Values::F64(values) => (&[], values),
        };
        narrow.iter().map(|v| f64::from(*v)).chain(wide.iter().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_charged_for_every_page_it_touches() {
        assert_eq!(charge(0, 1), Some(4096));
        assert_eq!(charge(0, 4096), Some(4096));
        assert_eq!(charge(0, 4097), Some(8192));
        // 4000 bytes that straddle a page boundary hold two pages.
        assert_eq!(charge(4000, 4000), Some(8192));
        assert_eq!(charge(4096, 4000), Some(4096));
        assert_eq!(charge(8191, 2), Some(8192));
        assert_eq!(charge(0, 0), None);
        assert_eq!(charge(u64::MAX, 2), None);
    }
}
