//! A keyed pool of values that can be rebuilt, charged to the memory budget
//! and dropped least recently used first.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::budget::{BudgetError, Evict, MemoryBudget, Reservation};

/// A value together with the budget bytes it occupies. The bytes go back to
/// the budget when the last handle to the value is dropped.
#[derive(Debug)]
pub struct Charged<V> {
    // Field order matters: the value is released before its bytes are
    // returned, so the budget never counts memory as free while it is held.
    value: V,
    reservation: Reservation,
}

impl<V> Charged<V> {
    /// Bytes charged to the budget for this value.
    pub fn bytes(&self) -> u64 {
        self.reservation.bytes()
    }
}

impl<V> Deref for Charged<V> {
    type Target = V;

    fn deref(&self) -> &V {
        &self.value
    }
}

struct Entry<V> {
    value: Arc<Charged<V>>,
    stamp: u64,
}

struct State<K, V> {
    entries: HashMap<K, Entry<V>>,
    /// Stamp of last use to key, oldest first.
    order: BTreeMap<u64, K>,
    hits: u64,
    misses: u64,
}

/// Counters of a [`Pool`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolStats {
    /// Values held now.
    pub entries: usize,
    /// Budget bytes those values occupy.
    pub bytes: u64,
    /// Lookups answered from the pool.
    pub hits: u64,
    /// Lookups that had to load the value.
    pub misses: u64,
}

/// Values kept for reuse under the memory budget.
///
/// A value stays in the pool after its users let go of it, so the next user
/// gets it without loading. When the budget needs room it drops the pool's
/// least recently used values. A value that someone still holds is never
/// dropped.
pub struct Pool<K, V> {
    budget: MemoryBudget,
    wait: Duration,
    state: Mutex<State<K, V>>,
}

impl<K, V> Pool<K, V>
where
    K: Hash + Eq + Clone + Send + Sync + 'static,
    V: Send + Sync + 'static,
{
    /// An empty pool that charges `budget` and that `budget` may shrink.
    ///
    /// A load waits up to `wait` for memory that other threads are using
    /// (see [`MemoryBudget::reserve_within`]).
    pub fn new(budget: &MemoryBudget, wait: Duration) -> Arc<Pool<K, V>> {
        let pool = Arc::new(Pool {
            budget: budget.clone(),
            wait,
            state: Mutex::new(State {
                entries: HashMap::new(),
                order: BTreeMap::new(),
                hits: 0,
                misses: 0,
            }),
        });
        let weak = Arc::downgrade(&pool);
        budget.register(weak);
        pool
    }

    /// The pool's maps stay consistent across a panic, because each change
    /// finishes before anything that can panic runs, so a poisoned lock is
    /// still safe to use.
    fn lock(&self) -> MutexGuard<'_, State<K, V>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The value for `key` if the pool holds it. Counts as a use.
    pub fn get(&self, key: &K) -> Option<Arc<Charged<V>>> {
        let mut s = self.lock();
        let found = Self::touch(&mut s, &self.budget, key);
        if found.is_some() {
            s.hits += 1;
        }
        found
    }

    fn touch(s: &mut State<K, V>, budget: &MemoryBudget, key: &K) -> Option<Arc<Charged<V>>> {
        let entry = s.entries.get_mut(key)?;
        s.order.remove(&entry.stamp);
        entry.stamp = budget.tick();
        s.order.insert(entry.stamp, key.clone());
        Some(Arc::clone(&entry.value))
    }

    /// The value for `key`, loading it with `load` when the pool does not
    /// hold it. `bytes` is what the loaded value will occupy; the budget must
    /// grant them before `load` runs.
    pub fn get_or_load<E>(
        &self,
        key: &K,
        bytes: u64,
        load: impl FnOnce() -> Result<V, E>,
    ) -> Result<Arc<Charged<V>>, E>
    where
        E: From<BudgetError>,
    {
        self.get_or_load_sized(key, bytes, || load().map(|value| (value, bytes)))
    }

    /// Like [`Pool::get_or_load`], for a value that takes more memory to
    /// make than to keep. `bytes` is what `load` needs while it runs, asked
    /// of the budget in one request. `load` returns the value together with
    /// the bytes it occupies from then on, and the rest goes back to the
    /// budget.
    pub fn get_or_load_sized<E>(
        &self,
        key: &K,
        bytes: u64,
        load: impl FnOnce() -> Result<(V, u64), E>,
    ) -> Result<Arc<Charged<V>>, E>
    where
        E: From<BudgetError>,
    {
        if let Some(found) = self.get(key) {
            return Ok(found);
        }
        // No lock is held here: the budget may call back into this pool to
        // drop older values.
        let mut reservation = self.budget.reserve_within(bytes, self.wait)?;
        let (value, kept) = load()?;
        reservation.shrink_to(kept.min(bytes));
        let loaded = Arc::new(Charged { value, reservation });
        let mut s = self.lock();
        s.misses += 1;
        if let Some(winner) = Self::touch(&mut s, &self.budget, key) {
            // Another thread loaded the same value first. Keep theirs.
            drop(s);
            return Ok(winner);
        }
        let stamp = self.budget.tick();
        s.order.insert(stamp, key.clone());
        s.entries.insert(
            key.clone(),
            Entry {
                value: Arc::clone(&loaded),
                stamp,
            },
        );
        Ok(loaded)
    }

    /// Takes every value whose key matches out of the pool and returns how
    /// many there were. A value that is still held elsewhere stays alive, and
    /// charged, until its last holder drops it.
    pub fn remove_where(&self, matches: impl Fn(&K) -> bool) -> usize {
        // Values are released while the lock is held, so no other thread can
        // see the pool without them while their bytes still count as used.
        let mut s = self.lock();
        let keys: Vec<K> = s.entries.keys().filter(|k| matches(k)).cloned().collect();
        let mut removed = 0;
        for key in &keys {
            if let Some(entry) = s.entries.remove(key) {
                s.order.remove(&entry.stamp);
                removed += 1;
            }
        }
        removed
    }

    /// Takes every value out of the pool.
    pub fn clear(&self) -> usize {
        self.remove_where(|_| true)
    }

    /// Counters.
    pub fn stats(&self) -> PoolStats {
        let s = self.lock();
        PoolStats {
            entries: s.entries.len(),
            bytes: s.entries.values().map(|e| e.value.bytes()).sum(),
            hits: s.hits,
            misses: s.misses,
        }
    }

    /// The oldest entry nobody else holds.
    fn oldest_free(s: &State<K, V>) -> Option<(u64, &K)> {
        s.order
            .iter()
            .find(|(_, key)| {
                s.entries
                    .get(*key)
                    .is_some_and(|e| Arc::strong_count(&e.value) == 1)
            })
            .map(|(stamp, key)| (*stamp, key))
    }
}

impl<K, V> Evict for Pool<K, V>
where
    K: Hash + Eq + Clone + Send + Sync + 'static,
    V: Send + Sync + 'static,
{
    fn oldest(&self) -> Option<u64> {
        let s = self.lock();
        Self::oldest_free(&s).map(|(stamp, _)| stamp)
    }

    fn evict_oldest(&self) -> u64 {
        let mut s = self.lock();
        let Some((stamp, key)) = Self::oldest_free(&s).map(|(stamp, key)| (stamp, key.clone())) else {
            return 0;
        };
        s.order.remove(&stamp);
        // New handles are only made under the lock, so the pool's handle is
        // the last one and dropping it releases the value. That happens before
        // the lock is let go, so no thread sees the entry gone while its bytes
        // still count as used.
        s.entries.remove(&key).map_or(0, |entry| entry.value.bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::BudgetError;

    fn load(pool: &Pool<u32, Vec<u8>>, key: u32, bytes: u64) -> Result<Arc<Charged<Vec<u8>>>, BudgetError> {
        pool.get_or_load(&key, bytes, || Ok(vec![key as u8; bytes as usize]))
    }

    #[test]
    fn keeps_values_and_counts_hits() {
        let budget = MemoryBudget::new(100);
        let pool = Pool::new(&budget, Duration::ZERO);
        let a = load(&pool, 1, 10).unwrap();
        let again = load(&pool, 1, 10).unwrap();
        assert!(Arc::ptr_eq(&a, &again));
        assert_eq!(budget.used(), 10);
        let stats = pool.stats();
        assert_eq!(
            (stats.entries, stats.bytes, stats.hits, stats.misses),
            (1, 10, 1, 1)
        );
    }

    #[test]
    fn drops_the_least_recently_used_value_first() {
        let budget = MemoryBudget::new(30);
        let pool = Pool::new(&budget, Duration::ZERO);
        for key in 1..=3 {
            load(&pool, key, 10).unwrap();
        }
        // Use 1 again, so 2 is now the oldest.
        assert!(pool.get(&1).is_some());
        load(&pool, 4, 10).unwrap();
        assert!(pool.get(&2).is_none());
        assert!(pool.get(&1).is_some() && pool.get(&3).is_some() && pool.get(&4).is_some());
        assert_eq!(budget.used(), 30);
        assert_eq!(budget.stats().evictions, 1);
    }

    #[test]
    fn never_drops_a_value_in_use() {
        let budget = MemoryBudget::new(20);
        let pool = Pool::new(&budget, Duration::ZERO);
        let held = load(&pool, 1, 10).unwrap();
        load(&pool, 2, 10).unwrap();
        // 1 is older but held, so 2 goes.
        load(&pool, 3, 10).unwrap();
        assert!(pool.get(&2).is_none());
        assert_eq!(held[0], 1);
        // With both remaining values held, nothing can make room.
        let also_held = pool.get(&3).unwrap();
        assert_eq!(
            load(&pool, 4, 10).unwrap_err(),
            BudgetError::InUse {
                requested: 10,
                free: 0
            }
        );
        drop((held, also_held));
        load(&pool, 4, 10).unwrap();
        assert!(budget.stats().peak <= 20);
    }

    #[test]
    fn a_removed_value_stays_charged_while_held() {
        let budget = MemoryBudget::new(20);
        let pool = Pool::new(&budget, Duration::ZERO);
        let held = load(&pool, 1, 10).unwrap();
        load(&pool, 2, 10).unwrap();
        assert_eq!(pool.remove_where(|k| *k == 1), 1);
        assert_eq!(pool.clear(), 1);
        assert_eq!(budget.used(), 10);
        drop(held);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn a_failed_load_gives_its_bytes_back() {
        #[derive(Debug, PartialEq)]
        enum E {
            Budget,
            Load,
        }
        impl From<BudgetError> for E {
            fn from(_: BudgetError) -> E {
                E::Budget
            }
        }
        let budget = MemoryBudget::new(20);
        let pool: Arc<Pool<u32, Vec<u8>>> = Pool::new(&budget, Duration::ZERO);
        assert_eq!(pool.get_or_load(&1, 10, || Err(E::Load)).unwrap_err(), E::Load);
        assert_eq!(budget.used(), 0);
        assert_eq!(
            pool.get_or_load::<E>(&1, 21, || Ok(Vec::new())).unwrap_err(),
            E::Budget
        );
    }

    #[test]
    fn the_budget_drops_the_oldest_value_across_pools() {
        let budget = MemoryBudget::new(30);
        let first: Arc<Pool<u32, Vec<u8>>> = Pool::new(&budget, Duration::ZERO);
        let second: Arc<Pool<u32, Vec<u8>>> = Pool::new(&budget, Duration::ZERO);
        load(&first, 1, 10).unwrap();
        load(&second, 2, 10).unwrap();
        load(&first, 3, 10).unwrap();
        load(&second, 4, 10).unwrap();
        assert!(first.get(&1).is_none(), "the oldest value was in the first pool");
        load(&first, 5, 10).unwrap();
        assert!(second.get(&2).is_none(), "then the oldest was in the second pool");
        assert_eq!(budget.used(), 30);
    }

    #[test]
    fn lowering_the_limit_shrinks_the_pool() {
        let budget = MemoryBudget::new(40);
        let pool = Pool::new(&budget, Duration::ZERO);
        for key in 1..=4 {
            load(&pool, key, 10).unwrap();
        }
        assert!(budget.set_limit(15));
        assert_eq!(pool.stats().entries, 1);
        let held = pool.get(&4).unwrap();
        assert!(!budget.set_limit(5), "a held value cannot be dropped");
        drop(held);
        assert!(budget.set_limit(5));
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn many_threads_stay_inside_the_limit() {
        let budget = MemoryBudget::new(64);
        // Two threads that load the same value at once hold it twice for a
        // moment, so eight values are not always enough for eight threads: a
        // pool that did not wait would rightly refuse one now and then.
        let pool: Arc<Pool<u32, Vec<u8>>> = Pool::new(&budget, Duration::from_secs(30));
        std::thread::scope(|scope| {
            for t in 0..8u32 {
                let pool = &pool;
                scope.spawn(move || {
                    for i in 0..500u32 {
                        let key = (i * 7 + t) % 40;
                        let value = pool
                            .get_or_load::<BudgetError>(&key, 8, || Ok(vec![key as u8; 8]))
                            .unwrap();
                        assert_eq!(value[0], key as u8);
                    }
                });
            }
        });
        let stats = budget.stats();
        assert!(stats.peak <= 64, "peak {}", stats.peak);
        assert_eq!(stats.used, pool.stats().bytes);
    }
}
