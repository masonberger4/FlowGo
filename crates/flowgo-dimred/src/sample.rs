//! Downsampling of events before a run.

use crate::rng::SplitMix64;

/// Picks `target` of `n` events at random, each set of that size equally
/// likely, and returns their indices in increasing order.
///
/// Uses selection sampling (Knuth, TAOCP vol. 2, Algorithm S): one pass, no
/// memory beyond the result, so picking 50,000 of 10 million events costs
/// 200 KB. When `target >= n`, every event is returned. The same `seed`
/// gives the same events on every machine.
pub fn downsample(n: usize, target: usize, seed: u64) -> Vec<u32> {
    let n = n.min(u32::MAX as usize);
    if target >= n {
        return (0..n as u32).collect();
    }
    let mut rng = SplitMix64::new(seed);
    let mut out = Vec::with_capacity(target);
    let mut needed = target;
    for i in 0..n {
        if needed == 0 {
            break;
        }
        let remaining = (n - i) as u64;
        if rng.below(remaining) < needed as u64 {
            out.push(i as u32);
            needed -= 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_exactly_target_sorted_and_repeatable() {
        let a = downsample(100_000, 5_000, 7);
        assert_eq!(a.len(), 5_000);
        assert!(a.windows(2).all(|w| w[0] < w[1]));
        assert!(a.iter().all(|&i| i < 100_000));
        assert_eq!(a, downsample(100_000, 5_000, 7));
        assert_ne!(a, downsample(100_000, 5_000, 8));
    }

    #[test]
    fn keeps_everything_when_target_is_large() {
        assert_eq!(downsample(5, 9, 1), vec![0, 1, 2, 3, 4]);
        assert!(downsample(5, 0, 1).is_empty());
    }

    #[test]
    fn is_roughly_uniform() {
        // Each of 10 events is picked about half the time over many seeds.
        let mut hits = [0u32; 10];
        for seed in 0..4_000 {
            for i in downsample(10, 5, seed) {
                hits[i as usize] += 1;
            }
        }
        for h in hits {
            assert!((1_800..=2_200).contains(&h), "{hits:?}");
        }
    }
}
