//! The event cache: a folder of pack files, an index of them, and the rules
//! for building, finding and deleting them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use flowgo_fcs::{DataType, FcsFile, ReadAt};
use memmap2::MmapMut;

use crate::budget::{MemoryBudget, Reservation};
use crate::column::{Column, ColumnInner, WindowData, WindowKey};
use crate::error::CacheError;
use crate::format::{ColumnKey, ColumnMeta, PackDir, ValueType};
use crate::pool::{Pool, PoolStats};
use crate::source::SourceId;

/// The file that marks a folder as a FlowGo cache.
const MARKER: &str = "flowgo-cache.txt";
const MARKER_TEXT: &str = "FlowGo event cache, format 1.\n\
    Everything in this folder was copied from FCS files and is rebuilt when needed.\n\
    It is safe to delete the whole folder while FlowGo is closed.\n";
const PACK_EXTENSION: &str = "fgp";
const TEMP_EXTENSION: &str = "tmp";
/// A temporary file older than this was left by a build that died.
const STALE_TEMP: Duration = Duration::from_secs(3600);
/// A pack's modification time is refreshed when it is used and the time on
/// disk is older than this, so the next session knows which packs were used
/// recently.
const REFRESH_AFTER: Duration = Duration::from_secs(24 * 3600);
/// A pack up to this size is assembled in memory and written in one piece,
/// when the budget is large enough for that.
const ASSEMBLE_LIMIT: u64 = 64 << 20;
/// One build may hold at most this fraction of the memory budget, so several
/// threads can build at once.
const BUILD_SHARE: u64 = 8;
/// Largest and smallest write buffer per column when a pack is streamed.
const STREAM_BUFFER: u64 = 256 << 10;
const STREAM_BUFFER_MIN: u64 = 16 << 10;
/// Bytes of FCS events read per block while a pack is built.
const FILL_BLOCK: usize = 1 << 20;

/// Memory the index holds for one pack whose directory is loaded.
fn directory_bytes(columns: usize) -> u64 {
    (512 + columns * size_of::<ColumnMeta>()) as u64
}

/// How a column's values are brought into memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Access {
    /// Map windows of at least [`CacheConfig::map_min_bytes`] from the pack
    /// file: the system loads pages as they are touched and no copy is made.
    /// Smaller windows are read, because mapping has a fixed cost per window
    /// that many threads pay one at a time. Also falls back to reading for a
    /// window the system refuses to map.
    #[default]
    Mmap,
    /// Read each window into memory. Slower, but a drive that disappears
    /// gives an error. With `Mmap`, a read error on a mapped page stops the
    /// program, so use this for a cache on a removable or network drive.
    Read,
}

/// Settings of an [`EventCache`]. Start from [`CacheConfig::default`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CacheConfig {
    /// The most disk space the cache may use, in bytes. When a build would
    /// pass it, the least recently used packs are deleted first.
    /// Default 64 GiB.
    pub max_disk_bytes: u64,
    /// Events per window. Every column is cut at the same event numbers, so
    /// windows of different columns line up. Default 1,048,576, which is
    /// 4 MiB of 32-bit values.
    pub window_events: u64,
    /// How windows are brought into memory. Default [`Access::Mmap`].
    pub access: Access,
    /// With [`Access::Mmap`], the smallest window that is mapped instead of
    /// read. Default 1 MiB, so the columns of small files (a 10,000-event
    /// column is 40 KB) are read and the windows of large files are mapped.
    pub map_min_bytes: u64,
    /// Flush each pack to the drive before it becomes visible. A pack then
    /// never holds wrong values after a power cut, at the cost of one flush
    /// per pack. Default true.
    pub durable: bool,
    /// How long a thread waits for memory other threads are using before it
    /// gives up with [`CacheError::Budget`]. Default 10 seconds.
    pub budget_wait: Duration,
}

impl Default for CacheConfig {
    fn default() -> Self {
        CacheConfig {
            max_disk_bytes: 64 << 30,
            window_events: 1 << 20,
            access: Access::Mmap,
            map_min_bytes: 1 << 20,
            durable: true,
            budget_wait: Duration::from_secs(10),
        }
    }
}

/// Counters of an [`EventCache`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    /// Bytes of pack files on disk.
    pub disk_bytes: u64,
    /// Pack files on disk.
    pub packs: usize,
    /// Data sets with at least one pack.
    pub sources: usize,
    /// Columns asked for and found on disk.
    pub columns_reused: u64,
    /// Columns built.
    pub columns_built: u64,
    /// Bytes of packs built.
    pub bytes_built: u64,
    /// Packs deleted to stay under the size cap.
    pub packs_evicted: u64,
    /// Bytes those packs held.
    pub bytes_evicted: u64,
    /// Packs deleted because they failed their checks.
    pub packs_damaged: u64,
    /// Windows brought into memory by mapping.
    pub windows_mapped: u64,
    /// Windows brought into memory by reading.
    pub windows_read: u64,
    /// Windows read because mapping them failed. Counted in `windows_read`.
    pub map_fallbacks: u64,
    /// The pool of windows held in memory.
    pub windows: PoolStats,
}

#[derive(Default)]
pub(crate) struct Counters {
    columns_reused: AtomicU64,
    columns_built: AtomicU64,
    bytes_built: AtomicU64,
    packs_evicted: AtomicU64,
    bytes_evicted: AtomicU64,
    packs_damaged: AtomicU64,
    pub(crate) windows_mapped: AtomicU64,
    pub(crate) windows_read: AtomicU64,
    pub(crate) map_fallbacks: AtomicU64,
}

struct Pack {
    source: SourceId,
    path: PathBuf,
    bytes: u64,
    /// Order of last use within this session.
    stamp: u64,
    /// Live `Column` handles. A pinned pack is never deleted.
    pins: usize,
    /// The header and directory, read the first time the data set is asked
    /// for, with the budget bytes they occupy.
    dir: Option<(Arc<PackDir>, Reservation)>,
    /// Modification time on disk when it is old enough to need a refresh.
    stale_since: Option<SystemTime>,
}

#[derive(Default)]
struct Index {
    packs: HashMap<u64, Pack>,
    by_source: HashMap<SourceId, Vec<u64>>,
    /// Stamp to pack, least recently used first.
    lru: BTreeMap<u64, u64>,
    disk_bytes: u64,
    /// Bytes promised to builds that have not finished.
    reserved_bytes: u64,
    /// Data sets with a build in progress.
    building: HashSet<SourceId>,
    next_stamp: u64,
    next_uid: u64,
}

impl Index {
    fn add(
        &mut self,
        source: SourceId,
        path: PathBuf,
        bytes: u64,
        dir: Option<(Arc<PackDir>, Reservation)>,
        stale_since: Option<SystemTime>,
    ) -> u64 {
        let uid = self.next_uid;
        self.next_uid += 1;
        let stamp = self.next_stamp;
        self.next_stamp += 1;
        self.lru.insert(stamp, uid);
        self.by_source.entry(source).or_default().push(uid);
        self.disk_bytes += bytes;
        self.packs.insert(
            uid,
            Pack {
                source,
                path,
                bytes,
                stamp,
                pins: 0,
                dir,
                stale_since,
            },
        );
        uid
    }

    fn remove(&mut self, uid: u64) -> Option<Pack> {
        let pack = self.packs.remove(&uid)?;
        self.lru.remove(&pack.stamp);
        self.disk_bytes = self.disk_bytes.saturating_sub(pack.bytes);
        if let Some(uids) = self.by_source.get_mut(&pack.source) {
            uids.retain(|u| *u != uid);
            if uids.is_empty() {
                self.by_source.remove(&pack.source);
            }
        }
        Some(pack)
    }
}

pub(crate) struct Shared {
    root: PathBuf,
    pub(crate) config: CacheConfig,
    pub(crate) budget: MemoryBudget,
    pub(crate) windows: Arc<Pool<WindowKey, WindowData>>,
    index: Mutex<Index>,
    /// Signalled when a build ends.
    built: Condvar,
    pub(crate) counters: Counters,
}

impl Shared {
    /// The index is only changed by code that cannot panic part way, so a
    /// poisoned lock is still safe to use.
    fn lock(&self) -> MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn unpin(&self, uid: u64) {
        if let Some(pack) = self.lock().packs.get_mut(&uid) {
            pack.pins = pack.pins.saturating_sub(1);
        }
    }

    fn source_dir(&self, source: SourceId) -> PathBuf {
        let hex = source.to_hex();
        self.root.join(&hex[..2]).join(hex)
    }

    /// Deletes a pack file and forgets it. Returns its size.
    fn delete(&self, index: &mut Index, uid: u64) -> u64 {
        let Some(pack) = index.remove(uid) else {
            return 0;
        };
        // No `Column` refers to the pack, so its windows are only held by the
        // pool. They must be unmapped before the file goes.
        self.windows.remove_where(|key| key.pack == uid);
        // A file that cannot be deleted now is found again, and counted, the
        // next time the cache is opened.
        let _ = fs::remove_file(&pack.path);
        pack.bytes
    }

    /// Reads the directories of the data set's packs that are not loaded yet,
    /// and deletes packs that fail their checks or were built for a data set
    /// with another event count.
    fn load(&self, index: &mut Index, source: SourceId, events: Option<u64>) -> Result<(), CacheError> {
        let uids = index.by_source.get(&source).cloned().unwrap_or_default();
        for uid in uids {
            let Some(pack) = index.packs.get_mut(&uid) else {
                continue;
            };
            if pack.dir.is_none() {
                let read = PackDir::read(&pack.path).ok().filter(|dir| dir.source == source);
                if let Some(dir) = read {
                    // The directory stays in memory, so it is charged. Not
                    // waiting: this runs with the index locked.
                    let memory = self.budget.try_reserve(directory_bytes(dir.columns.len()))?;
                    pack.dir = Some((Arc::new(dir), memory));
                }
            }
            // A pack whose directory could not be read has no handles, so it
            // can always be deleted.
            let usable = pack
                .dir
                .as_ref()
                .is_some_and(|(dir, _)| pack.pins > 0 || events.is_none_or(|n| n == dir.events));
            if !usable {
                self.counters.packs_damaged.fetch_add(1, Ordering::Relaxed);
                self.delete(index, uid);
            }
        }
        Ok(())
    }

    /// The pack holding `key` for the data set, with the column's place in it.
    fn find(
        &self,
        index: &Index,
        source: SourceId,
        key: ColumnKey,
        events: Option<u64>,
    ) -> Option<(u64, ColumnMeta, u64)> {
        index.by_source.get(&source)?.iter().find_map(|uid| {
            let (dir, _) = index.packs.get(uid)?.dir.as_ref()?;
            if events.is_some_and(|n| n != dir.events) {
                return None;
            }
            dir.find(key).map(|meta| (*uid, *meta, dir.events))
        })
    }

    /// Makes a handle to a column, which pins its pack and marks it used.
    fn handle(
        self: &Arc<Self>,
        index: &mut Index,
        uid: u64,
        meta: ColumnMeta,
        events: u64,
    ) -> Option<Column> {
        let stamp = index.next_stamp;
        index.next_stamp += 1;
        let pack = index.packs.get_mut(&uid)?;
        index.lru.remove(&pack.stamp);
        pack.stamp = stamp;
        index.lru.insert(stamp, uid);
        pack.pins += 1;
        if pack.stale_since.take().is_some() {
            // Only the time changes. The file's bytes are never written again.
            let _ = OpenOptions::new()
                .write(true)
                .open(&pack.path)
                .and_then(|file| file.set_modified(SystemTime::now()));
        }
        Some(Column::new(ColumnInner {
            shared: Arc::clone(self),
            pack: uid,
            path: pack.path.clone(),
            key: meta.key,
            value_type: meta.value_type,
            offset: meta.offset,
            events,
        }))
    }

    /// Frees disk space until `needed` more bytes fit under the cap, then
    /// promises them to the caller.
    fn make_room(&self, index: &mut Index, needed: u64) -> Result<(), CacheError> {
        let cap = self.config.max_disk_bytes;
        let too_small = CacheError::CapTooSmall { needed, cap };
        if needed > cap {
            return Err(too_small);
        }
        while index.disk_bytes + index.reserved_bytes > cap - needed {
            let oldest_free = index
                .lru
                .values()
                .copied()
                .find(|uid| index.packs.get(uid).is_some_and(|p| p.pins == 0));
            let Some(uid) = oldest_free else {
                return Err(too_small);
            };
            let bytes = self.delete(index, uid);
            self.counters.packs_evicted.fetch_add(1, Ordering::Relaxed);
            self.counters.bytes_evicted.fetch_add(bytes, Ordering::Relaxed);
        }
        index.reserved_bytes += needed;
        Ok(())
    }
}

/// Clears a data set's "build in progress" mark, also when the build fails.
struct BuildClaim<'a> {
    shared: &'a Shared,
    source: SourceId,
}

impl Drop for BuildClaim<'_> {
    fn drop(&mut self) {
        self.shared.lock().building.remove(&self.source);
        self.shared.built.notify_all();
    }
}

/// A columnar copy of event data on disk, read through the memory budget.
///
/// The cache is a folder on a drive the user chooses. For each FCS data set
/// it holds only the parameters that were asked for, each as one run of
/// little-endian values in a *pack* file, so reading two parameters of a
/// 120-parameter file touches two columns and nothing else.
///
/// * **Built on first use.** [`EventCache::columns`] returns the columns that
///   exist and builds the missing ones in a single pass over the FCS file.
/// * **Exact.** A column is stored as `f32` when that holds every value of
///   the parameter exactly, and as `f64` otherwise.
/// * **Bounded in memory.** Values are read through [`Column::window`], which
///   charges the [`MemoryBudget`] and lets it drop windows nobody is using.
/// * **Bounded on disk.** The cache stays under [`CacheConfig::max_disk_bytes`]
///   by deleting the packs that were used longest ago.
/// * **Rebuildable.** Every pack can be deleted at any time it is not in use.
///   A pack that fails its checks is deleted and built again.
///
/// Cloning gives another handle to the same cache. All methods can be called
/// from several threads.
#[derive(Clone)]
pub struct EventCache {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for EventCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventCache")
            .field("root", &self.shared.root)
            .field("stats", &self.stats())
            .finish()
    }
}

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn extension_is(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e == extension)
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .map(|iter| iter.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default()
}

fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

struct Found {
    source: SourceId,
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
}

/// Lists the packs under `root`, removes temporary files left by builds that
/// died, and removes empty folders.
fn scan(root: &Path) -> Vec<Found> {
    let now = SystemTime::now();
    let mut found = Vec::new();
    for shard in entries(root) {
        if !is_hex(file_name(&shard), 2) || !shard.is_dir() {
            continue;
        }
        for folder in entries(&shard) {
            let Some(source) = SourceId::from_hex(file_name(&folder)) else {
                continue;
            };
            let mut kept = 0;
            for path in entries(&folder) {
                kept += 1;
                let Ok(meta) = fs::metadata(&path) else {
                    continue;
                };
                let modified = meta.modified().unwrap_or(now);
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if extension_is(&path, PACK_EXTENSION) && is_hex(stem, 16) && meta.is_file() {
                    found.push(Found {
                        source,
                        path,
                        bytes: meta.len(),
                        modified,
                    });
                } else if extension_is(&path, TEMP_EXTENSION)
                    && now.duration_since(modified).is_ok_and(|age| age > STALE_TEMP)
                    && fs::remove_file(&path).is_ok()
                {
                    kept -= 1;
                }
            }
            if kept == 0 {
                let _ = fs::remove_dir(&folder);
            }
        }
        let _ = fs::remove_dir(&shard);
    }
    found
}

impl EventCache {
    /// Opens the cache in `dir`, creating the folder when it does not exist.
    ///
    /// The folder must be empty or an existing FlowGo cache. Opening lists
    /// the pack files but does not read them.
    pub fn open(
        dir: impl AsRef<Path>,
        config: CacheConfig,
        budget: &MemoryBudget,
    ) -> Result<EventCache, CacheError> {
        let root = dir.as_ref().to_path_buf();
        let fail = |e| CacheError::io(&root, e);
        fs::create_dir_all(&root).map_err(fail)?;
        let marker = root.join(MARKER);
        if !marker.is_file() {
            if fs::read_dir(&root).map_err(fail)?.next().is_some() {
                return Err(CacheError::NotACache(root));
            }
            fs::write(&marker, MARKER_TEXT).map_err(|e| CacheError::io(&marker, e))?;
        }
        if config.window_events == 0 {
            return Err(CacheError::Invalid(
                "a window must hold at least one event".into(),
            ));
        }

        let mut found = scan(&root);
        found.sort_by_key(|f| f.modified);
        let now = SystemTime::now();
        let mut index = Index::default();
        for f in found {
            let old = now
                .duration_since(f.modified)
                .is_ok_and(|age| age > REFRESH_AFTER);
            index.add(f.source, f.path, f.bytes, None, old.then_some(f.modified));
        }

        let shared = Arc::new(Shared {
            windows: Pool::new(budget, config.budget_wait),
            root,
            config,
            budget: budget.clone(),
            index: Mutex::new(index),
            built: Condvar::new(),
            counters: Counters::default(),
        });
        {
            // A cap that was lowered since the last session takes effect now.
            let mut index = shared.lock();
            let _ = shared.make_room(&mut index, 0);
        }
        Ok(EventCache { shared })
    }

    /// The folder the cache lives in.
    pub fn root(&self) -> &Path {
        &self.shared.root
    }

    /// The memory budget windows are charged to.
    pub fn budget(&self) -> &MemoryBudget {
        &self.shared.budget
    }

    /// The settings the cache was opened with.
    pub fn config(&self) -> &CacheConfig {
        &self.shared.config
    }

    /// Counters.
    pub fn stats(&self) -> CacheStats {
        let c = &self.shared.counters;
        let index = self.shared.lock();
        CacheStats {
            disk_bytes: index.disk_bytes,
            packs: index.packs.len(),
            sources: index.by_source.len(),
            columns_reused: c.columns_reused.load(Ordering::Relaxed),
            columns_built: c.columns_built.load(Ordering::Relaxed),
            bytes_built: c.bytes_built.load(Ordering::Relaxed),
            packs_evicted: c.packs_evicted.load(Ordering::Relaxed),
            bytes_evicted: c.bytes_evicted.load(Ordering::Relaxed),
            packs_damaged: c.packs_damaged.load(Ordering::Relaxed),
            windows_mapped: c.windows_mapped.load(Ordering::Relaxed),
            windows_read: c.windows_read.load(Ordering::Relaxed),
            map_fallbacks: c.map_fallbacks.load(Ordering::Relaxed),
            windows: self.shared.windows.stats(),
        }
    }

    /// The type a parameter of `file` is stored as: `f32` when that is exact
    /// for every value the parameter can hold, otherwise `f64`.
    pub fn value_type<S: ReadAt>(file: &FcsFile<S>, param: usize) -> Option<ValueType> {
        let parameter = file.parameters().get(param)?;
        Some(match parameter.data_type {
            DataType::Float => ValueType::F32,
            DataType::Integer => match file.layout().integer_max(param) {
                Some(max) if max <= 1 << 24 => ValueType::F32,
                _ => ValueType::F64,
            },
            DataType::Double | DataType::Ascii => ValueType::F64,
        })
    }

    /// One parameter of a data set. See [`EventCache::columns`].
    pub fn column<S: ReadAt>(
        &self,
        file: &FcsFile<S>,
        source: SourceId,
        param: usize,
    ) -> Result<Column, CacheError> {
        self.columns(file, source, &[param])?
            .pop()
            .ok_or_else(|| CacheError::Invalid("no column".into()))
    }

    /// The columns for the parameters `params` of `file`, in that order.
    ///
    /// `source` must be [`SourceId::of`] the same file. Columns that are on
    /// disk are returned as they are. The missing ones are built together in
    /// one pass over the file, so ask for every parameter an operation needs
    /// in one call. When another thread is already building for this data
    /// set, the call waits for it and then looks again.
    pub fn columns<S: ReadAt>(
        &self,
        file: &FcsFile<S>,
        source: SourceId,
        params: &[usize],
    ) -> Result<Vec<Column>, CacheError> {
        let shared = &self.shared;
        let events = file.event_count();
        let mut keys = Vec::with_capacity(params.len());
        for &param in params {
            let key = u32::try_from(param)
                .ok()
                .filter(|_| param < file.parameters().len())
                .map(ColumnKey::Parameter)
                .ok_or_else(|| {
                    CacheError::Invalid(format!("parameter index {param} of {}", file.parameters().len()))
                })?;
            keys.push((param, key));
        }

        let mut found: Vec<Option<Column>> = keys.iter().map(|_| None).collect();
        let missing: Vec<(usize, ColumnKey)> = {
            let mut index = shared.lock();
            loop {
                shared.load(&mut index, source, Some(events))?;
                for (slot, (_, key)) in found.iter_mut().zip(&keys) {
                    if slot.is_none() {
                        if let Some((uid, meta, events)) = shared.find(&index, source, *key, Some(events)) {
                            *slot = shared.handle(&mut index, uid, meta, events);
                            shared.counters.columns_reused.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                let mut missing: Vec<_> = keys
                    .iter()
                    .zip(&found)
                    .filter(|(_, slot)| slot.is_none())
                    .map(|(key, _)| *key)
                    .collect();
                if missing.is_empty() || index.building.insert(source) {
                    missing.sort_unstable_by_key(|(param, _)| *param);
                    missing.dedup();
                    break missing;
                }
                // Another thread is building for this data set. Wait for it,
                // then look again: it may have built what is missing here.
                index = shared.built.wait(index).unwrap_or_else(PoisonError::into_inner);
            }
        };
        if !missing.is_empty() {
            let claim = BuildClaim { shared, source };
            let built = self.build_parameters(file, source, &missing)?;
            drop(claim);
            for (slot, (_, key)) in found.iter_mut().zip(&keys) {
                if slot.is_none() {
                    *slot = missing
                        .iter()
                        .position(|(_, k)| k == key)
                        .and_then(|at| built.get(at).cloned());
                }
            }
        }
        found
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| CacheError::Invalid("a column vanished while it was being built".into()))
    }

    /// Copies the parameters `missing` of `file` into a new pack.
    fn build_parameters<S: ReadAt>(
        &self,
        file: &FcsFile<S>,
        source: SourceId,
        missing: &[(usize, ColumnKey)],
    ) -> Result<Vec<Column>, CacheError> {
        let mut specs = Vec::with_capacity(missing.len());
        for &(param, key) in missing {
            let value_type = Self::value_type(file, param)
                .ok_or_else(|| CacheError::Invalid(format!("parameter index {param}")))?;
            specs.push((key, value_type));
        }
        // The reader holds one block of events, and one column of that block
        // is decoded at a time. That memory is reserved together with the
        // builder's own, in one request: a thread that held part of what it
        // needs while waiting for the rest could block other builds forever.
        let row_bytes = file.layout().event_bytes().max(1);
        let block_events = (FILL_BLOCK / row_bytes).max(1);
        let fill_bytes = (block_events as u64).saturating_mul(row_bytes as u64 + 8);
        let mut builder = self.start_pack(source, file.event_count(), &specs, fill_bytes)?;
        let mut narrow = Vec::<f32>::new();
        let mut wide = Vec::<f64>::new();
        let mut reader = file.events_in(0..file.event_count(), block_events)?;
        while let Some(block) = reader.next_block()? {
            for (slot, (&(param, _), &(_, value_type))) in missing.iter().zip(&specs).enumerate() {
                match value_type {
                    ValueType::F32 => {
                        narrow.clear();
                        block.column(param, &mut narrow)?;
                        builder.push_f32(slot, &narrow)?;
                    }
                    ValueType::F64 => {
                        wide.clear();
                        block.column(param, &mut wide)?;
                        builder.push_f64(slot, &wide)?;
                    }
                }
            }
        }
        builder.finish()
    }

    /// The column stored for `key`, if the cache has it. Nothing is built.
    pub fn lookup(&self, source: SourceId, key: ColumnKey) -> Result<Option<Column>, CacheError> {
        let shared = &self.shared;
        let mut index = shared.lock();
        shared.load(&mut index, source, None)?;
        let Some((uid, meta, events)) = shared.find(&index, source, key, None) else {
            return Ok(None);
        };
        let column = shared.handle(&mut index, uid, meta, events);
        shared.counters.columns_reused.fetch_add(1, Ordering::Relaxed);
        Ok(column)
    }

    /// Starts a pack of `events` values per column for the data set
    /// `source`. Push every column's values with [`PackBuilder::push_f32`] or
    /// [`PackBuilder::push_f64`], then call [`PackBuilder::finish`].
    ///
    /// This is how derived columns, such as unmixed parameters, enter the
    /// cache. Parameters of an FCS file are built by [`EventCache::columns`].
    pub fn builder(
        &self,
        source: SourceId,
        events: u64,
        columns: &[(ColumnKey, ValueType)],
    ) -> Result<PackBuilder, CacheError> {
        self.start_pack(source, events, columns, 0)
    }

    /// Starts a pack like [`EventCache::builder`], and takes `scratch` more
    /// bytes from the memory budget for the buffers the caller computes the
    /// values in.
    ///
    /// The bytes are asked for together with the builder's own, in a single
    /// request, because a thread that held part of its memory while waiting
    /// for the rest could block other builds. They go back to the budget
    /// when the builder is finished or dropped.
    pub fn builder_with_scratch(
        &self,
        source: SourceId,
        events: u64,
        columns: &[(ColumnKey, ValueType)],
        scratch: u64,
    ) -> Result<PackBuilder, CacheError> {
        self.start_pack(source, events, columns, scratch)
    }

    /// Starts a pack, reserving `extra` bytes of memory for the caller along
    /// with the builder's own.
    fn start_pack(
        &self,
        source: SourceId,
        events: u64,
        columns: &[(ColumnKey, ValueType)],
        extra: u64,
    ) -> Result<PackBuilder, CacheError> {
        let shared = &self.shared;
        let mut seen = HashSet::new();
        if columns.is_empty() || !columns.iter().all(|(key, _)| seen.insert(*key)) {
            return Err(CacheError::Invalid(
                "a pack needs at least one column and no column twice".into(),
            ));
        }
        let dir = PackDir::plan(source, events, columns)
            .ok_or_else(|| CacheError::Invalid("the pack would be too large".into()))?;

        // Memory first, in a single request. A pack of ordinary size is
        // assembled whole and written in one piece. A larger one, or any pack
        // when the budget is small, is streamed through one buffer per column.
        // The memory comes straight from the system and goes straight back,
        // so nothing lingers in the allocator after the build.
        let budget = &shared.budget;
        let share = (budget.limit() / BUILD_SHARE).saturating_sub(extra);
        let whole = dir.file_len <= ASSEMBLE_LIMIT.min(share);
        let cap = (share / columns.len() as u64).clamp(STREAM_BUFFER_MIN, STREAM_BUFFER);
        let bytes = if whole {
            dir.file_len
        } else {
            cap.saturating_mul(columns.len() as u64)
        };
        let memory = budget.reserve_within(
            bytes
                .saturating_add(extra)
                .saturating_add(directory_bytes(columns.len())),
            shared.config.budget_wait,
        )?;
        let arena = usize::try_from(bytes)
            .ok()
            .and_then(|len| MmapMut::map_anon(len.max(1)).ok())
            .ok_or_else(|| CacheError::Invalid("the system has no memory for a build".into()))?;
        let sink = if whole {
            Sink::Whole(arena)
        } else {
            Sink::Stream {
                arena,
                cap: cap as usize,
                filled: vec![0; columns.len()],
                flushed: vec![0; columns.len()],
            }
        };

        // Then disk space under the cap.
        shared.make_room(&mut shared.lock(), dir.file_len)?;
        let mut builder = PackBuilder {
            shared: Arc::clone(shared),
            pushed: vec![0; columns.len()],
            dir,
            sink,
            file: None,
            temp: PathBuf::new(),
            path: PathBuf::new(),
            done: false,
            memory: Some(memory),
        };

        // Then the file, under a temporary name.
        let folder = shared.source_dir(source);
        fs::create_dir_all(&folder).map_err(|e| CacheError::io(&folder, e))?;
        let random = std::collections::hash_map::RandomState::new();
        for attempt in 0u64.. {
            let mut hasher = random.build_hasher();
            hasher.write_u64(attempt);
            let name = format!("{:016x}", hasher.finish());
            let path = folder.join(&name).with_extension(PACK_EXTENSION);
            let temp = folder.join(&name).with_extension(TEMP_EXTENSION);
            match OpenOptions::new().write(true).create_new(true).open(&temp) {
                Ok(_) if path.exists() => {
                    let _ = fs::remove_file(&temp);
                }
                Ok(file) => {
                    builder.file = Some(file);
                    builder.temp = temp;
                    builder.path = path;
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 16 => {}
                // The folder was empty and `clear` removed it in between.
                Err(e) if e.kind() == io::ErrorKind::NotFound && attempt < 16 => {
                    fs::create_dir_all(&folder).map_err(|e| CacheError::io(&folder, e))?;
                }
                Err(e) => return Err(CacheError::io(&temp, e)),
            }
        }
        Ok(builder)
    }

    /// Deletes every pack of one data set that is not in use, so the next
    /// request builds its columns again. Returns the bytes freed.
    pub fn remove_source(&self, source: SourceId) -> u64 {
        let shared = &self.shared;
        let mut index = shared.lock();
        let uids = index.by_source.get(&source).cloned().unwrap_or_default();
        let mut bytes = 0;
        for uid in uids {
            if index.packs.get(&uid).is_some_and(|pack| pack.pins == 0) {
                bytes += shared.delete(&mut index, uid);
            }
        }
        bytes
    }

    /// Deletes every pack that is not in use. Returns the bytes freed.
    pub fn clear(&self) -> u64 {
        let shared = &self.shared;
        let mut index = shared.lock();
        let free: Vec<u64> = index
            .packs
            .iter()
            .filter(|(_, pack)| pack.pins == 0)
            .map(|(uid, _)| *uid)
            .collect();
        let bytes = free.into_iter().map(|uid| shared.delete(&mut index, uid)).sum();
        // Empty folders go too. A build that is creating its folder at this
        // moment makes it again.
        scan(&shared.root);
        bytes
    }
}

enum Sink {
    /// The whole file, assembled in memory.
    Whole(MmapMut),
    /// One write buffer of `cap` bytes per column, side by side in `arena`,
    /// each flushed to its column's place in the file when it is full.
    Stream {
        arena: MmapMut,
        cap: usize,
        /// Bytes waiting in each column's buffer.
        filled: Vec<usize>,
        /// Bytes of each column already written to the file.
        flushed: Vec<u64>,
    },
    /// The pack is written and the buffers are gone.
    Finished,
}

/// Writes a pack. Made by [`EventCache::builder`].
///
/// The pack appears in the cache only when [`PackBuilder::finish`] succeeds.
/// Dropping the builder before that leaves nothing behind.
pub struct PackBuilder {
    shared: Arc<Shared>,
    dir: PackDir,
    /// Values pushed per column.
    pushed: Vec<u64>,
    sink: Sink,
    file: Option<File>,
    temp: PathBuf,
    path: PathBuf,
    /// True once the pack is in the cache and `Drop` has nothing to take back.
    done: bool,
    /// The builder's memory. Part of it stays with the pack's directory.
    memory: Option<Reservation>,
}

/// Renames a finished pack into place. On Windows a virus scanner or the
/// search indexer can hold a new file open for a moment, which makes the
/// rename fail with "access denied", so that error is retried briefly.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && attempt < 5 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(20 * attempt));
            }
            result => return result,
        }
    }
}

fn write_at(mut file: &File, offset: u64, bytes: &[u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(bytes)
}

impl PackBuilder {
    /// Appends values to column `column` (its position in the list given to
    /// [`EventCache::builder`]). The column must be of type `f32`.
    pub fn push_f32(&mut self, column: usize, values: &[f32]) -> Result<(), CacheError> {
        self.push(column, ValueType::F32, values.len(), bytemuck::cast_slice(values))
    }

    /// Appends values to column `column`. The column must be of type `f64`.
    pub fn push_f64(&mut self, column: usize, values: &[f64]) -> Result<(), CacheError> {
        self.push(column, ValueType::F64, values.len(), bytemuck::cast_slice(values))
    }

    fn push(
        &mut self,
        column: usize,
        value_type: ValueType,
        count: usize,
        mut bytes: &[u8],
    ) -> Result<(), CacheError> {
        let meta = self
            .dir
            .columns
            .get(column)
            .copied()
            .filter(|meta| meta.value_type == value_type)
            .ok_or_else(|| CacheError::Invalid(format!("column {column} is not a {value_type:?} column")))?;
        let pushed = self.pushed[column];
        if count as u64 > self.dir.events - pushed {
            return Err(CacheError::Invalid(format!(
                "column {column} was given more than its {} values",
                self.dir.events
            )));
        }
        let start = meta.offset + pushed * value_type.width() as u64;
        match &mut self.sink {
            Sink::Whole(image) => {
                let start = start as usize;
                image[start..start + bytes.len()].copy_from_slice(bytes);
            }
            Sink::Stream {
                arena,
                cap,
                filled,
                flushed,
            } => {
                let cap = *cap;
                let buffer = &mut arena[column * cap..(column + 1) * cap];
                while !bytes.is_empty() {
                    let at = filled[column];
                    let take = bytes.len().min(cap - at);
                    buffer[at..at + take].copy_from_slice(&bytes[..take]);
                    bytes = &bytes[take..];
                    filled[column] = at + take;
                    if filled[column] == cap {
                        let file = self
                            .file
                            .as_ref()
                            .ok_or_else(|| CacheError::Invalid("no file".into()))?;
                        write_at(file, meta.offset + flushed[column], buffer)
                            .map_err(|e| CacheError::io(&self.temp, e))?;
                        flushed[column] += cap as u64;
                        filled[column] = 0;
                    }
                }
            }
            Sink::Finished => return Err(CacheError::Invalid("the pack is finished".into())),
        }
        self.pushed[column] = pushed + count as u64;
        Ok(())
    }

    /// Completes the pack and adds it to the cache. Every column must have
    /// received exactly its number of values. Returns the columns in the
    /// order they were given to [`EventCache::builder`].
    pub fn finish(mut self) -> Result<Vec<Column>, CacheError> {
        if let Some(short) = self.pushed.iter().position(|n| *n != self.dir.events) {
            return Err(CacheError::Invalid(format!(
                "column {short} has {} of {} values",
                self.pushed[short], self.dir.events
            )));
        }
        let file = self
            .file
            .take()
            .ok_or_else(|| CacheError::Invalid("no file".into()))?;
        let header = self.dir.to_bytes();
        let written = match &mut self.sink {
            Sink::Whole(image) => {
                image[..header.len()].copy_from_slice(&header);
                write_at(&file, 0, image)
            }
            Sink::Stream {
                arena,
                cap,
                filled,
                flushed,
            } => (|| {
                for (column, meta) in self.dir.columns.iter().enumerate() {
                    let waiting = &arena[column * *cap..column * *cap + filled[column]];
                    write_at(&file, meta.offset + flushed[column], waiting)?;
                }
                write_at(&file, 0, &header)?;
                // Covers padding after the directory when every column is empty.
                file.set_len(self.dir.file_len)
            })(),
            Sink::Finished => Ok(()),
        };
        written
            .and_then(|()| {
                if self.shared.config.durable {
                    file.sync_data()
                } else {
                    Ok(())
                }
            })
            .map_err(|e| CacheError::io(&self.temp, e))?;
        drop(file);
        let mut memory = self
            .memory
            .take()
            .ok_or_else(|| CacheError::Invalid("no memory".into()))?;
        rename(&self.temp, &self.path).map_err(|e| CacheError::io(&self.path, e))?;

        // From here on nothing can fail, and `Drop` has nothing to take back.
        self.done = true;
        let shared = Arc::clone(&self.shared);
        let dir = Arc::new(self.dir.clone());
        // The buffers go back to the system, and of the builder's memory only
        // what the pack's directory occupies is kept.
        self.sink = Sink::Finished;
        memory.shrink_to(directory_bytes(dir.columns.len()));
        let mut index = shared.lock();
        index.reserved_bytes = index.reserved_bytes.saturating_sub(dir.file_len);
        let uid = index.add(
            dir.source,
            self.path.clone(),
            dir.file_len,
            Some((Arc::clone(&dir), memory)),
            None,
        );
        shared
            .counters
            .columns_built
            .fetch_add(dir.columns.len() as u64, Ordering::Relaxed);
        shared
            .counters
            .bytes_built
            .fetch_add(dir.file_len, Ordering::Relaxed);
        dir.columns
            .iter()
            .map(|meta| shared.handle(&mut index, uid, *meta, dir.events))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| CacheError::Invalid("a pack vanished from the index".into()))
    }
}

impl Drop for PackBuilder {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        {
            let mut index = self.shared.lock();
            index.reserved_bytes = index.reserved_bytes.saturating_sub(self.dir.file_len);
        }
        if self.file.take().is_some() || !self.temp.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}
