//! One owner for the engine's memory.
//!
//! Every part of the engine that holds event data in memory first asks the
//! [`MemoryBudget`] for the bytes. The budget grants a request only when it
//! fits under the limit. When it does not fit, the budget drops the least
//! recently used entries of the registered [`Evict`] pools until it does, and
//! refuses the request when nothing more can be dropped. It never grants past
//! the limit.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

/// The default limit, 2 GiB.
pub const DEFAULT_LIMIT: u64 = 2 << 30;

/// Why the budget refused a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetError {
    /// The request is larger than the whole budget.
    LargerThanLimit {
        /// Bytes asked for.
        requested: u64,
        /// The budget's limit.
        limit: u64,
    },
    /// Everything that could be dropped was dropped, and the request still
    /// does not fit beside the memory that is in use.
    InUse {
        /// Bytes asked for.
        requested: u64,
        /// Bytes that were free when the request was refused.
        free: u64,
    },
}

impl fmt::Display for BudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            BudgetError::LargerThanLimit { requested, limit } => write!(
                f,
                "a request for {requested} bytes is larger than the memory budget of {limit} bytes"
            ),
            BudgetError::InUse { requested, free } => write!(
                f,
                "a request for {requested} bytes does not fit in the memory budget: {free} bytes are free \
                 and the rest is in use"
            ),
        }
    }
}

impl std::error::Error for BudgetError {}

/// A pool of memory the budget may shrink.
///
/// A pool holds entries that can be rebuilt, such as mapped column windows.
/// Each entry carries the stamp of its last use, taken from
/// [`MemoryBudget::tick`], so the budget can compare entries across pools and
/// drop the oldest first.
pub trait Evict: Send + Sync {
    /// The stamp of the oldest entry that can be dropped now, if there is one.
    /// Entries that are in use cannot be dropped.
    fn oldest(&self) -> Option<u64>;

    /// Drops the oldest entry that can be dropped and returns the bytes it
    /// gave back, or 0 when there was none.
    fn evict_oldest(&self) -> u64;
}

/// Counters of a [`MemoryBudget`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BudgetStats {
    /// The limit in bytes.
    pub limit: u64,
    /// Bytes granted and not yet returned.
    pub used: u64,
    /// The largest value `used` has reached since the last
    /// [`MemoryBudget::reset_peak`].
    pub peak: u64,
    /// Entries dropped to make room.
    pub evictions: u64,
    /// Bytes those entries gave back.
    pub evicted_bytes: u64,
    /// Requests refused.
    pub refusals: u64,
}

struct State {
    limit: u64,
    used: u64,
    peak: u64,
    evictions: u64,
    evicted_bytes: u64,
    refusals: u64,
    pools: Vec<Weak<dyn Evict>>,
}

struct Inner {
    state: Mutex<State>,
    /// Signalled each time bytes are returned.
    released: Condvar,
    clock: AtomicU64,
}

impl Inner {
    /// A panic while the lock is held cannot leave the counters half updated,
    /// because every update is a single assignment, so a poisoned lock is
    /// still safe to use.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A shared memory limit. Cloning gives another handle to the same budget.
#[derive(Clone)]
pub struct MemoryBudget {
    inner: Arc<Inner>,
}

impl fmt::Debug for MemoryBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryBudget")
            .field("stats", &self.stats())
            .finish()
    }
}

impl Default for MemoryBudget {
    /// A budget of [`DEFAULT_LIMIT`].
    fn default() -> Self {
        MemoryBudget::new(DEFAULT_LIMIT)
    }
}

impl MemoryBudget {
    /// A budget of `limit` bytes.
    pub fn new(limit: u64) -> MemoryBudget {
        MemoryBudget {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    limit,
                    used: 0,
                    peak: 0,
                    evictions: 0,
                    evicted_bytes: 0,
                    refusals: 0,
                    pools: Vec::new(),
                }),
                released: Condvar::new(),
                clock: AtomicU64::new(1),
            }),
        }
    }

    /// The limit in bytes.
    pub fn limit(&self) -> u64 {
        self.inner.lock().limit
    }

    /// Bytes granted and not yet returned.
    pub fn used(&self) -> u64 {
        self.inner.lock().used
    }

    /// All counters at once.
    pub fn stats(&self) -> BudgetStats {
        let s = self.inner.lock();
        BudgetStats {
            limit: s.limit,
            used: s.used,
            peak: s.peak,
            evictions: s.evictions,
            evicted_bytes: s.evicted_bytes,
            refusals: s.refusals,
        }
    }

    /// Restarts the peak from the bytes in use now.
    pub fn reset_peak(&self) {
        let mut s = self.inner.lock();
        s.peak = s.used;
    }

    /// A stamp that is larger than every stamp handed out before. Pools mark
    /// an entry with one each time it is used.
    pub fn tick(&self) -> u64 {
        self.inner.clock.fetch_add(1, Ordering::Relaxed)
    }

    /// Adds a pool the budget may shrink. The budget keeps a weak reference,
    /// so dropping the pool is enough to take it out again.
    pub fn register(&self, pool: Weak<dyn Evict>) {
        self.inner.lock().pools.push(pool);
    }

    /// Asks for `bytes`. The grant lasts until the returned [`Reservation`] is
    /// dropped.
    ///
    /// When the bytes do not fit, the oldest entries of the registered pools
    /// are dropped until they do. The call fails at once when the request is
    /// larger than the limit, or when everything left is in use.
    pub fn try_reserve(&self, bytes: u64) -> Result<Reservation, BudgetError> {
        self.attempt(bytes)
            .inspect_err(|_| self.inner.lock().refusals += 1)
    }

    /// Like [`MemoryBudget::try_reserve`], but when everything left is in use
    /// it waits up to `wait` for other threads to finish with their memory.
    ///
    /// Worker threads that each need a little memory at a time should use
    /// this, so that a busy moment slows them down instead of failing them. A
    /// thread that waits for memory it holds itself gets the error after
    /// `wait`.
    pub fn reserve_within(&self, bytes: u64, wait: Duration) -> Result<Reservation, BudgetError> {
        let deadline = Instant::now().checked_add(wait);
        loop {
            let error = match self.attempt(bytes) {
                Ok(reservation) => return Ok(reservation),
                Err(error @ BudgetError::LargerThanLimit { .. }) => error,
                Err(error) => {
                    let left =
                        deadline.map_or(Duration::MAX, |d| d.saturating_duration_since(Instant::now()));
                    if !left.is_zero() {
                        // An entry can also become droppable without any bytes
                        // being returned, which nothing signals, so the wait is
                        // short and the request is simply tried again.
                        let s = self.inner.lock();
                        let nap = left.min(Duration::from_millis(2));
                        drop(
                            self.inner
                                .released
                                .wait_timeout(s, nap)
                                .unwrap_or_else(PoisonError::into_inner),
                        );
                        continue;
                    }
                    error
                }
            };
            self.inner.lock().refusals += 1;
            return Err(error);
        }
    }

    fn attempt(&self, bytes: u64) -> Result<Reservation, BudgetError> {
        // A pool can lose its last droppable entry to another thread between
        // two looks. A few rounds that free nothing in a row mean the pools
        // have nothing left to give.
        let mut empty_rounds = 0;
        loop {
            let pools = {
                let mut s = self.inner.lock();
                let free = s.limit.saturating_sub(s.used);
                if bytes <= free {
                    s.used += bytes;
                    s.peak = s.peak.max(s.used);
                    return Ok(Reservation {
                        inner: Arc::clone(&self.inner),
                        bytes,
                    });
                }
                if bytes > s.limit {
                    return Err(BudgetError::LargerThanLimit {
                        requested: bytes,
                        limit: s.limit,
                    });
                }
                if empty_rounds >= 3 {
                    return Err(BudgetError::InUse {
                        requested: bytes,
                        free,
                    });
                }
                s.pools.retain(|p| p.strong_count() > 0);
                s.pools.iter().filter_map(Weak::upgrade).collect::<Vec<_>>()
            };
            // The lock is released here: dropping an entry returns its bytes
            // through `Reservation::drop`, which takes the lock again.
            if self.evict_one(&pools) {
                empty_rounds = 0;
            } else {
                empty_rounds += 1;
            }
        }
    }

    /// Changes the limit. When the new limit is below the bytes in use,
    /// entries are dropped until the use fits or nothing more can be dropped.
    /// Returns true when the use fits under the new limit.
    pub fn set_limit(&self, limit: u64) -> bool {
        self.inner.lock().limit = limit;
        let mut empty_rounds = 0;
        loop {
            let pools = {
                let mut s = self.inner.lock();
                if s.used <= s.limit {
                    return true;
                }
                if empty_rounds >= 3 {
                    return false;
                }
                s.pools.retain(|p| p.strong_count() > 0);
                s.pools.iter().filter_map(Weak::upgrade).collect::<Vec<_>>()
            };
            if self.evict_one(&pools) {
                empty_rounds = 0;
            } else {
                empty_rounds += 1;
            }
        }
    }

    /// Drops the oldest droppable entry across `pools`. Returns false when
    /// nothing was freed.
    fn evict_one(&self, pools: &[Arc<dyn Evict>]) -> bool {
        let oldest = pools
            .iter()
            .filter_map(|p| p.oldest().map(|stamp| (stamp, p)))
            .min_by_key(|(stamp, _)| *stamp);
        let Some((_, pool)) = oldest else {
            return false;
        };
        let freed = pool.evict_oldest();
        if freed == 0 {
            return false;
        }
        let mut s = self.inner.lock();
        s.evictions += 1;
        s.evicted_bytes += freed;
        true
    }
}

/// Bytes granted by a [`MemoryBudget`]. Dropping it gives them back.
pub struct Reservation {
    inner: Arc<Inner>,
    bytes: u64,
}

impl Reservation {
    /// The bytes this reservation holds.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Gives back part of the reservation, keeping `bytes`. A value at or
    /// above the current size changes nothing.
    pub fn shrink_to(&mut self, bytes: u64) {
        if bytes < self.bytes {
            let mut s = self.inner.lock();
            s.used = s.used.saturating_sub(self.bytes - bytes);
            self.bytes = bytes;
            drop(s);
            self.inner.released.notify_all();
        }
    }
}

impl fmt::Debug for Reservation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reservation").field("bytes", &self.bytes).finish()
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut s = self.inner.lock();
        s.used = s.used.saturating_sub(self.bytes);
        drop(s);
        self.inner.released.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_up_to_the_limit_and_takes_bytes_back() {
        let budget = MemoryBudget::new(100);
        let a = budget.try_reserve(60).unwrap();
        let b = budget.try_reserve(40).unwrap();
        assert_eq!(budget.used(), 100);
        assert_eq!(
            budget.try_reserve(1).unwrap_err(),
            BudgetError::InUse {
                requested: 1,
                free: 0
            }
        );
        drop(a);
        assert_eq!(budget.used(), 40);
        let c = budget.try_reserve(60).unwrap();
        drop((b, c));
        let stats = budget.stats();
        assert_eq!((stats.used, stats.peak, stats.refusals), (0, 100, 1));
    }

    #[test]
    fn refuses_a_request_larger_than_the_limit() {
        let budget = MemoryBudget::new(10);
        assert_eq!(
            budget.try_reserve(11).unwrap_err(),
            BudgetError::LargerThanLimit {
                requested: 11,
                limit: 10
            }
        );
        assert!(budget.try_reserve(0).is_ok());
    }

    #[test]
    fn shrinking_gives_bytes_back_and_growing_is_ignored() {
        let budget = MemoryBudget::new(10);
        let mut r = budget.try_reserve(8).unwrap();
        r.shrink_to(3);
        assert_eq!((r.bytes(), budget.used()), (3, 3));
        r.shrink_to(9);
        assert_eq!((r.bytes(), budget.used()), (3, 3));
    }

    #[test]
    fn the_peak_restarts_from_current_use() {
        let budget = MemoryBudget::new(10);
        let a = budget.try_reserve(7).unwrap();
        drop(a);
        let _b = budget.try_reserve(2).unwrap();
        assert_eq!(budget.stats().peak, 7);
        budget.reset_peak();
        assert_eq!(budget.stats().peak, 2);
    }

    #[test]
    fn waits_for_another_thread_to_give_bytes_back() {
        let budget = MemoryBudget::new(10);
        let held = budget.try_reserve(10).unwrap();
        assert!(budget.reserve_within(5, Duration::ZERO).is_err());
        assert!(budget.reserve_within(5, Duration::from_millis(20)).is_err());
        assert!(
            budget.reserve_within(11, Duration::from_secs(60)).is_err(),
            "too large fails without waiting"
        );
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(30));
                drop(held);
            });
            let granted = budget.reserve_within(5, Duration::from_secs(30)).unwrap();
            assert_eq!(granted.bytes(), 5);
        });
        assert_eq!(budget.stats().refusals, 3);
    }

    #[test]
    fn ticks_only_go_up() {
        let budget = MemoryBudget::new(1);
        let a = budget.tick();
        let b = budget.tick();
        assert!(b > a);
    }
}
