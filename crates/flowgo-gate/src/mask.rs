//! Which events belong to a population: one bit per event.

/// The members of a population, one bit per event of the sample.
///
/// A population of a million-event sample takes 125 KB, whatever its gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventMask {
    len: usize,
    words: Vec<u64>,
}

impl EventMask {
    /// A mask for `len` events with no members.
    pub fn new(len: usize) -> EventMask {
        EventMask {
            len,
            words: vec![0; len.div_ceil(64)],
        }
    }

    /// A mask for `len` events in which every event is a member.
    pub fn full(len: usize) -> EventMask {
        let mut mask = EventMask {
            len,
            words: vec![u64::MAX; len.div_ceil(64)],
        };
        mask.clear_tail();
        mask
    }

    /// Events the mask covers, members or not.
    pub fn len(&self) -> usize {
        self.len
    }

    /// True when the mask covers no events at all.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of members.
    pub fn count(&self) -> u64 {
        self.words.iter().map(|w| u64::from(w.count_ones())).sum()
    }

    /// Whether event `index` is a member. An index past the end is not.
    pub fn contains(&self, index: usize) -> bool {
        index < self.len && self.words[index / 64] >> (index % 64) & 1 == 1
    }

    /// Makes event `index` a member. An index past the end is ignored.
    pub fn insert(&mut self, index: usize) {
        if index < self.len {
            self.words[index / 64] |= 1 << (index % 64);
        }
    }

    /// The members' event indices, ascending.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(w, word)| {
            let mut rest = *word;
            std::iter::from_fn(move || {
                if rest == 0 {
                    return None;
                }
                let bit = rest.trailing_zeros() as usize;
                rest &= rest - 1;
                Some(w * 64 + bit)
            })
        })
    }

    /// The raw bits, 64 events per word, lowest bit first. Bits past
    /// [`len`](Self::len) are zero.
    pub fn words(&self) -> &[u64] {
        &self.words
    }

    pub(crate) fn words_mut(&mut self) -> &mut [u64] {
        &mut self.words
    }

    fn clear_tail(&mut self) {
        let used = self.len % 64;
        if used != 0 {
            if let Some(last) = self.words.last_mut() {
                *last &= (1 << used) - 1;
            }
        }
    }
}

/// The word that has a bit for each of the `events` events that start at
/// word `word` of a mask over `len` events: all ones, except past the end.
#[inline]
pub(crate) fn full_word(word: usize, len: usize) -> u64 {
    let first = word * 64;
    if first >= len {
        0
    } else if len - first >= 64 {
        u64::MAX
    } else {
        (1 << (len - first)) - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_mask_has_no_bits_past_its_length() {
        for len in [0, 1, 63, 64, 65, 130] {
            let mask = EventMask::full(len);
            assert_eq!(mask.count(), len as u64);
            assert_eq!(mask.iter().count(), len);
            assert!(!mask.contains(len));
            for (w, word) in mask.words().iter().enumerate() {
                assert_eq!(*word, full_word(w, len));
            }
        }
        assert_eq!(full_word(5, 130), 0);
    }

    #[test]
    fn insert_and_iterate() {
        let mut mask = EventMask::new(200);
        assert!(!mask.is_empty());
        for i in [0, 63, 64, 199, 500] {
            mask.insert(i);
        }
        assert_eq!(mask.iter().collect::<Vec<_>>(), [0, 63, 64, 199]);
        assert_eq!(mask.count(), 4);
        assert!(mask.contains(64) && !mask.contains(65) && !mask.contains(500));
        assert_eq!(mask.len(), 200);
    }
}
