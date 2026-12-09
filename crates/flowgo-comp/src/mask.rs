//! A selection of events.

/// Which events of a data set are selected, one bit per event.
///
/// This is how a population, such as the stained cells of a control, is
/// handed to the functions that build a matrix. Bit `i % 64` of word
/// `i / 64` stands for event `i`, so any other bit set can be turned into a
/// mask with [`EventMask::from_words`] without looking at single events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventMask {
    words: Vec<u64>,
    len: u64,
}

impl EventMask {
    /// A mask over `len` events that selects none.
    pub fn none(len: u64) -> EventMask {
        EventMask {
            words: vec![0; len.div_ceil(64) as usize],
            len,
        }
    }

    /// A mask over `len` events that selects all of them.
    pub fn all(len: u64) -> EventMask {
        let mut mask = EventMask {
            words: vec![u64::MAX; len.div_ceil(64) as usize],
            len,
        };
        mask.trim();
        mask
    }

    /// A mask over `len` events that selects the events `keep` says yes to.
    pub fn from_fn(len: u64, mut keep: impl FnMut(u64) -> bool) -> EventMask {
        let mut mask = EventMask::none(len);
        for event in 0..len {
            if keep(event) {
                mask.words[(event / 64) as usize] |= 1 << (event % 64);
            }
        }
        mask
    }

    /// A mask over `len` events from its words. `None` when the number of
    /// words does not fit `len`. Bits past the last event are cleared.
    pub fn from_words(words: Vec<u64>, len: u64) -> Option<EventMask> {
        if words.len() as u64 != len.div_ceil(64) {
            return None;
        }
        let mut mask = EventMask { words, len };
        mask.trim();
        Some(mask)
    }

    /// Clears the bits past the last event.
    fn trim(&mut self) {
        let used = self.len % 64;
        if used != 0 {
            if let Some(last) = self.words.last_mut() {
                *last &= (1u64 << used) - 1;
            }
        }
    }

    /// The mask's words. See the type's description for the bit order.
    pub fn words(&self) -> &[u64] {
        &self.words
    }

    /// The number of events the mask covers, selected or not.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// True when the mask covers no events at all.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The number of selected events.
    pub fn count(&self) -> u64 {
        self.words.iter().map(|w| u64::from(w.count_ones())).sum()
    }

    /// Whether `event` is selected. False past the end.
    pub fn contains(&self, event: u64) -> bool {
        event < self.len && self.words[(event / 64) as usize] >> (event % 64) & 1 == 1
    }

    /// Selects or deselects `event`. Does nothing past the end.
    pub fn set(&mut self, event: u64, selected: bool) {
        if event < self.len {
            let bit = 1u64 << (event % 64);
            let word = &mut self.words[(event / 64) as usize];
            if selected {
                *word |= bit;
            } else {
                *word &= !bit;
            }
        }
    }

    /// Keeps only the events that `other` selects as well. Events past the
    /// end of `other` are deselected.
    pub fn intersect(&mut self, other: &EventMask) {
        for (at, word) in self.words.iter_mut().enumerate() {
            *word &= other.words.get(at).copied().unwrap_or(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_count_and_answer() {
        assert_eq!(EventMask::all(130).count(), 130);
        assert_eq!(EventMask::none(130).count(), 0);
        assert!(EventMask::none(0).is_empty());
        let odd = EventMask::from_fn(130, |e| e % 2 == 1);
        assert_eq!(odd.count(), 65);
        assert!(odd.contains(129) && !odd.contains(128) && !odd.contains(131));
        assert_eq!(odd.len(), 130);
    }

    #[test]
    fn words_round_trip_and_stray_bits_are_cleared() {
        let mask = EventMask::from_words(vec![u64::MAX, u64::MAX], 70).unwrap();
        assert_eq!(mask.count(), 70);
        assert_eq!(mask, EventMask::all(70));
        assert_eq!(EventMask::from_words(mask.words().to_vec(), 70).unwrap(), mask);
        assert!(EventMask::from_words(vec![0], 70).is_none());
    }

    #[test]
    fn set_and_intersect() {
        let mut mask = EventMask::none(100);
        mask.set(3, true);
        mask.set(99, true);
        mask.set(100, true);
        assert_eq!(mask.count(), 2);
        mask.set(3, false);
        assert!(!mask.contains(3));
        let mut all = EventMask::all(100);
        all.intersect(&mask);
        assert_eq!(all, mask);
        all.intersect(&EventMask::all(10));
        assert_eq!(all.count(), 0);
    }
}
