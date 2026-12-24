//! The data behind the plots of a page: its samples, their gates and the
//! counts of its layers.
//!
//! A page can show hundreds of samples, so [`Session::page_data`] reads them
//! and counts their layers on all processors before the page is put
//! together. What the last page drawn was made of is kept: moving a plot,
//! writing a text or changing a colour then draws the page again without
//! counting anything. It is let go when anything but a layout changes in the
//! workspace, and a file that changed on disk is read again.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::SystemTime;

use flowgo_layout::{ItemKind, LayoutRecord, PlotItem};

use crate::analysis::{Counted, Sampled};
use crate::error::AppError;
use crate::gating::TreeReply;
use crate::layout::plot_bins;
use crate::session::{Session, in_workspace, meant};

/// The most threads that count a page's layers.
const THREADS: usize = 8;
/// The memory one thread may take for each event of a sample: the columns
/// of its gates and plots, or the detectors an unmixed result is made of.
const EVENT_BYTES: u64 = 200;
/// The most memory the counts of the last page may keep.
const KEEP_BYTES: usize = 64 << 20;

/// What is counted for a layer: a population of a sample on a plot's axes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Request {
    pub(crate) sample: u64,
    pub(crate) population: Option<u64>,
    /// The parameters, by position in the sample.
    pub(crate) x: usize,
    pub(crate) y: Option<usize>,
    pub(crate) bins: u32,
}

impl Request {
    /// What a layer of `plot` that shows `population` of `sample` needs, or
    /// nothing when the sample lacks a parameter or the population.
    fn of(plot: &PlotItem, sample: &Sampled, population: Option<u64>) -> Option<Request> {
        if let Some(id) = population {
            sample
                .def
                .as_ref()?
                .populations()
                .find(|(other, _)| other.0 == id)?;
        }
        Some(Request {
            sample: sample.id,
            population,
            x: sample.position(&plot.x_param)?,
            y: match &plot.y_param {
                Some(name) => Some(sample.position(name)?),
                None => None,
            },
            bins: plot_bins(plot),
        })
    }
}

/// A file's size and time of change, to notice that it is another one now.
type Stamp = (u64, SystemTime);

/// One sample of a page.
#[derive(Clone)]
struct Entry {
    sample: Option<Arc<Sampled>>,
    /// The gating tree, once a plot has asked for its gates.
    tree: Option<Arc<TreeReply>>,
    stamp: Option<Stamp>,
}

/// The data of one page. What was not counted ahead is counted when it is
/// asked for.
#[derive(Default)]
pub(crate) struct PageData {
    entries: BTreeMap<u64, Entry>,
    counts: HashMap<Request, Arc<Counted>>,
}

/// The data of the last page drawn, and the state of the workspace it is
/// of: which opening, and how often its data had changed.
#[derive(Default)]
pub(crate) struct LastPage {
    of: Option<(u64, u64)>,
    data: PageData,
}

fn stamp(sample: &Sampled) -> Option<Stamp> {
    let meta = fs::metadata(&sample.record.path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// The layers of a plot that are drawn: a density plot shows its first only.
pub(crate) fn drawn_layers(plot: &PlotItem) -> usize {
    if plot.y_param.is_some() {
        plot.layers.len().min(1)
    } else {
        plot.layers.len()
    }
}

/// `work` done for every item on up to `threads` threads, with the results
/// in the order of the items. The threads work for the same workspace as
/// this one.
pub(crate) fn spread_out<T, R>(items: &[T], threads: usize, work: impl Fn(&T) -> R + Sync) -> Vec<R>
where
    T: Sync,
    R: Send,
{
    let threads = threads.min(items.len());
    if threads <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let meant = meant();
    let run = || {
        let mut done = Vec::new();
        while let Some((at, item)) = {
            let at = next.fetch_add(1, Ordering::Relaxed);
            items.get(at).map(|item| (at, item))
        } {
            done.push((at, work(item)));
        }
        done
    };
    let mut done: Vec<(usize, R)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| match meant {
                    Some(opening) => in_workspace(opening, run),
                    None => run(),
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    done.sort_unstable_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, result)| result).collect()
}

impl PageData {
    /// A sample, or nothing when it is not in the workspace.
    pub(crate) fn sample(&mut self, session: &Session, id: u64) -> Option<Arc<Sampled>> {
        self.entries
            .entry(id)
            .or_insert_with(|| Entry {
                sample: session.sampled(id).ok().map(Arc::new),
                tree: None,
                stamp: None,
            })
            .sample
            .clone()
    }

    /// A sample's gating tree with its counts.
    pub(crate) fn tree(&mut self, session: &Session, id: u64) -> Option<Arc<TreeReply>> {
        let sample = self.sample(session, id)?;
        let entry = self.entries.get_mut(&id)?;
        if entry.tree.is_none() {
            entry.tree = session.tree_of(&sample).ok().map(Arc::new);
        }
        entry.tree.clone()
    }

    /// The counts of a layer of `sample`.
    pub(crate) fn counted(
        &self,
        session: &Session,
        sample: &Sampled,
        request: &Request,
    ) -> Result<Arc<Counted>, AppError> {
        match self.counts.get(request) {
            Some(counted) => Ok(Arc::clone(counted)),
            None => session.count_layer(sample, request).map(Arc::new),
        }
    }

    fn bytes(&self) -> usize {
        self.counts
            .values()
            .map(|counted| counted.counts.counts.len() * size_of::<u64>())
            .sum()
    }
}

impl Session {
    fn count_layer(&self, sample: &Sampled, request: &Request) -> Result<Counted, AppError> {
        self.plot_counts(
            sample,
            request.x,
            request.y,
            request.population,
            Some(request.bins),
        )
    }

    /// How many threads may read samples of up to `events` events at once,
    /// so that together they stay inside the memory limit.
    pub(crate) fn reading_threads(&self, events: u64) -> usize {
        let fit = self.config.memory_limit / events.saturating_mul(EVENT_BYTES).max(1);
        thread::available_parallelism()
            .map_or(1, usize::from)
            .min(THREADS)
            .min(usize::try_from(fit).unwrap_or(THREADS))
            .max(1)
    }

    /// Reads the samples of a page and counts its layers, on up to `threads`
    /// threads. What `last` holds is not counted again.
    pub(crate) fn page_data(&self, layout: &LayoutRecord, last: PageData, threads: usize) -> PageData {
        let plots = || {
            layout.items.iter().filter_map(|item| match &item.kind {
                ItemKind::Plot(plot) => Some(plot),
                ItemKind::Text(_) => None,
            })
        };
        // The samples, and whether the page shows gates of each.
        let mut wanted: BTreeMap<u64, bool> = BTreeMap::new();
        for plot in plots() {
            for layer in &plot.layers[..drawn_layers(plot)] {
                *wanted.entry(layer.sample).or_default() |= plot.gates;
            }
        }
        let wanted: Vec<(u64, bool)> = wanted.into_iter().collect();
        let entries: Vec<(u64, (Entry, bool))> = spread_out(&wanted, threads, |&(id, gates)| {
            let kept = last.entries.get(&id).filter(|entry| {
                entry.stamp.is_some() && entry.sample.as_deref().and_then(stamp) == entry.stamp
            });
            let mut entry = kept.cloned().unwrap_or_else(|| {
                let sample = self.sampled(id).ok().map(Arc::new);
                Entry {
                    stamp: sample.as_deref().and_then(stamp),
                    sample,
                    tree: None,
                }
            });
            if gates && entry.tree.is_none() {
                entry.tree = entry
                    .sample
                    .as_ref()
                    .and_then(|sample| self.tree_of(sample).ok())
                    .map(Arc::new);
            }
            (id, (entry, kept.is_some()))
        });
        let fresh: BTreeSet<u64> = entries
            .iter()
            .filter(|(_, (_, kept))| !kept)
            .map(|(id, _)| *id)
            .collect();
        let entries: BTreeMap<u64, Entry> = entries.into_iter().map(|(id, (entry, _))| (id, entry)).collect();

        // In the order of the samples, so that the layers of one sample are
        // counted while its events are at hand.
        let mut requests: BTreeMap<u64, Vec<Request>> = BTreeMap::new();
        for plot in plots() {
            for layer in &plot.layers[..drawn_layers(plot)] {
                let Some(sample) = entries.get(&layer.sample).and_then(|e| e.sample.as_deref()) else {
                    continue;
                };
                if let Some(request) = Request::of(plot, sample, layer.population) {
                    let of_sample = requests.entry(layer.sample).or_default();
                    if !of_sample.contains(&request) {
                        of_sample.push(request);
                    }
                }
            }
        }
        let requests: Vec<Request> = requests.into_values().flatten().collect();
        let counts = spread_out(&requests, threads, |request| {
            if !fresh.contains(&request.sample)
                && let Some(counted) = last.counts.get(request)
            {
                return Some(Arc::clone(counted));
            }
            let sample = entries.get(&request.sample)?.sample.as_deref()?;
            // What cannot be counted is tried again when the page is put
            // together, which then says why.
            self.count_layer(sample, request).ok().map(Arc::new)
        });
        PageData {
            entries,
            counts: requests
                .into_iter()
                .zip(counts)
                .filter_map(|(request, counted)| Some((request, counted?)))
                .collect(),
        }
    }

    /// The most events among the samples a layout shows.
    pub(crate) fn most_events(&self, layout: &LayoutRecord) -> u64 {
        self.most_events_of(layout, &[])
    }

    /// The most events among `samples` and those a layout shows.
    pub(crate) fn most_events_of(&self, layout: &LayoutRecord, samples: &[u64]) -> u64 {
        let guard = self.lock();
        let Some(open) = guard.as_ref() else {
            return 0;
        };
        layout
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                ItemKind::Plot(plot) => Some(plot),
                ItemKind::Text(_) => None,
            })
            .flat_map(|plot| plot.layers.iter().map(|layer| layer.sample))
            .chain(samples.iter().copied())
            .filter_map(|id| open.samples.get(&id))
            .map(|sample| sample.events)
            .max()
            .unwrap_or(0)
    }

    /// The state of the workspace's data: it changes with every step but
    /// those on layouts.
    fn data_state(&self) -> Option<(u64, u64)> {
        self.lock().as_ref().map(|open| open.data_state())
    }

    /// Lends the data of the last page to `work`, which gives back the
    /// page's own, to be kept for the next.
    pub(crate) fn with_last_page<T>(&self, work: impl FnOnce(PageData) -> (PageData, T)) -> T {
        let now = self.data_state();
        let last = {
            let mut held = self.last_page.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *held)
        };
        let (data, result) = work(if last.of == now {
            last.data
        } else {
            PageData::default()
        });
        // Not kept when the workspace changed meanwhile: the page may be of
        // either state.
        if now.is_some() && now == self.data_state() && data.bytes() <= KEEP_BYTES {
            *self.last_page.lock().unwrap_or_else(PoisonError::into_inner) = LastPage { of: now, data };
        }
        result
    }
}

/// The last page of a session.
pub(crate) type LastPageSlot = Mutex<LastPage>;
