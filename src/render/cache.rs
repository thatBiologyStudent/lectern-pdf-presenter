//! A least-recently-used cache with a size limit in bytes (plan.md §3).
//!
//! Used twice: rendered pages in CPU memory (`RenderedPage`, the render thread's output)
//! and uploaded textures per window. Both are keyed by the render request (document,
//! page, pixel size); the page *region* joins the key with split notes (step 34).

use std::collections::HashMap;
use std::hash::Hash;

/// Least-recently-used cache limited by the total size of its entries.
pub struct Lru<K, V> {
    /// Value, its size in bytes, and when it was last used.
    entries: HashMap<K, (V, usize, u64)>,
    /// Use counter; larger = used more recently.
    clock: u64,
    bytes: usize,
    budget: usize,
}

impl<K: Eq + Hash + Clone, V> Lru<K, V> {
    /// An empty cache holding at most `budget` bytes (see [`Lru::trim`] for the exception).
    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
            bytes: 0,
            budget,
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Looks up `key` and marks it as just used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        let now = self.tick();
        let entry = self.entries.get_mut(key)?;
        entry.2 = now;
        Some(&entry.0)
    }

    /// Looks up `key` without marking it as used.
    #[cfg(test)]
    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|e| &e.0)
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Adds or replaces an entry of `bytes` bytes as the most recently used one. Doesn't
    /// evict anything; call [`Lru::trim`] afterwards.
    pub fn insert(&mut self, key: K, value: V, bytes: usize) {
        let now = self.tick();
        if let Some((_, old, _)) = self.entries.insert(key, (value, bytes, now)) {
            self.bytes -= old;
        }
        self.bytes += bytes;
    }

    /// Evicts least recently used entries until the cache fits its budget, skipping
    /// entries for which `keep` says yes (pages that are shown or wanted soon). Those may
    /// keep the cache over budget. Returns how many entries were evicted.
    pub fn trim(&mut self, keep: impl Fn(&K) -> bool) -> usize {
        if self.bytes <= self.budget {
            return 0;
        }
        let mut candidates: Vec<(u64, K)> = self
            .entries
            .iter()
            .filter(|(k, _)| !keep(k))
            .map(|(k, e)| (e.2, k.clone()))
            .collect();
        candidates.sort_unstable_by_key(|(used, _)| *used);
        let mut evicted = 0;
        for (_, key) in candidates {
            if self.bytes <= self.budget {
                break;
            }
            if let Some((_, size, _)) = self.entries.remove(&key) {
                self.bytes -= size;
                evicted += 1;
            }
        }
        evicted
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Total size of the entries in bytes.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    /// All entries, in no particular order (doesn't mark them as used).
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().map(|(k, e)| (k, &e.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_first() {
        let mut lru = Lru::new(30);
        lru.insert("a", 1, 10);
        lru.insert("b", 2, 10);
        lru.insert("c", 3, 10);
        assert_eq!(lru.trim(|_| false), 0, "exactly at budget");
        // Using "a" makes "b" the oldest.
        assert_eq!(lru.get(&"a"), Some(&1));
        lru.insert("d", 4, 10);
        assert_eq!(lru.bytes(), 40);
        assert_eq!(lru.trim(|_| false), 1);
        assert!(!lru.contains(&"b"));
        assert!(lru.contains(&"a") && lru.contains(&"c") && lru.contains(&"d"));
        assert_eq!(lru.bytes(), 30);
        // peek doesn't count as use: "c" is still the oldest.
        assert_eq!(lru.peek(&"c"), Some(&3));
        lru.insert("e", 5, 10);
        lru.trim(|_| false);
        assert!(!lru.contains(&"c"));
        assert_eq!(lru.len(), 3);
    }

    #[test]
    fn replacing_updates_size_and_age() {
        let mut lru = Lru::new(25);
        lru.insert("a", 1, 10);
        lru.insert("b", 2, 10);
        lru.insert("a", 9, 15);
        assert_eq!(lru.len(), 2);
        assert_eq!(lru.bytes(), 25);
        assert_eq!(lru.peek(&"a"), Some(&9));
        lru.insert("c", 3, 5);
        // "b" is the oldest now (a was replaced after it).
        lru.trim(|_| false);
        assert!(!lru.contains(&"b"));
        assert_eq!(lru.bytes(), 20);
    }

    #[test]
    fn kept_entries_survive_even_over_budget() {
        let mut lru = Lru::new(10);
        lru.insert(1, (), 10);
        lru.insert(2, (), 10);
        lru.insert(3, (), 10);
        // 1 and 2 are wanted: only 3 may go, and the cache stays over budget.
        assert_eq!(lru.trim(|k| *k <= 2), 1);
        assert_eq!(lru.len(), 2);
        assert_eq!(lru.bytes(), 20);
        // Once nothing is kept, it shrinks to the budget.
        assert_eq!(lru.trim(|_| false), 1);
        assert_eq!(lru.bytes(), 10);
        assert!(lru.contains(&2), "the newer one stays");
        lru.clear();
        assert_eq!((lru.len(), lru.bytes()), (0, 0));
    }

    #[test]
    fn a_single_entry_larger_than_the_budget_goes() {
        let mut lru = Lru::new(5);
        lru.insert("big", (), 8);
        assert_eq!(lru.trim(|_| false), 1);
        assert_eq!(lru.len(), 0);
    }
}
