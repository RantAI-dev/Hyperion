//! SplitMix64 and seed sampling. `rand` is not a dependency of core, and a scan must be
//! reproducible from its config, so the generator carries its own small PRNG.

/// SplitMix64, as described by Steele, Lea and Flood. Fast, deterministic and good enough for
/// choosing corpus indices; it is not used for anything security-sensitive.
pub(crate) struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub(crate) const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `0..bound`. The modulo bias is irrelevant for a corpus of a few dozen seeds.
    pub(crate) fn below(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        let bound = u64::try_from(bound).unwrap_or(u64::MAX);
        usize::try_from(self.next_u64() % bound).unwrap_or(0)
    }
}

/// A PRNG seed that depends on the scan seed, the plugin and the language, so two plugins with the
/// same corpus size do not sample the same indices.
pub(crate) fn stream_seed(seed: u64, plugin: &str, language: &str) -> u64 {
    // FNV-1a over plugin + NUL + language.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in plugin.bytes().chain([0_u8]).chain(language.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    SplitMix64::new(seed ^ hash).next_u64()
}

/// `take` distinct indices below `count`, drawn with a partial Fisher-Yates shuffle and returned in
/// ascending order so the generated suite does not depend on draw order. When the corpus is
/// smaller than `take`, every index is returned.
pub(crate) fn sample(count: usize, take: u32, rng: &mut SplitMix64) -> Vec<usize> {
    let take = usize::try_from(take).unwrap_or(usize::MAX).min(count);
    if take == 0 {
        return Vec::new();
    }
    if take >= count {
        return (0..count).collect();
    }
    let mut indices: Vec<usize> = (0..count).collect();
    for slot in 0..take {
        let remaining = count - slot;
        let pick = slot + rng.below(remaining);
        indices.swap(slot, pick);
    }
    indices.truncate(take);
    indices.sort_unstable();
    indices
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;

    #[test]
    fn is_deterministic_and_seed_dependent() {
        let mut a = SplitMix64::new(42);
        let mut b = SplitMix64::new(42);
        let mut c = SplitMix64::new(43);
        assert_eq!(a.next_u64(), b.next_u64());
        assert_ne!(a.next_u64(), c.next_u64());
    }

    #[test]
    fn sample_is_sorted_distinct_and_bounded() {
        let mut rng = SplitMix64::new(7);
        let picked = sample(10, 4, &mut rng);
        assert_eq!(picked.len(), 4);
        assert!(picked.windows(2).all(|w| w[0] < w[1]));
        assert!(picked.iter().all(|&i| i < 10));
    }

    #[test]
    fn sample_takes_the_whole_corpus_when_asked_for_more() {
        let mut rng = SplitMix64::new(7);
        assert_eq!(sample(3, 50, &mut rng), vec![0, 1, 2]);
        assert_eq!(sample(3, 0, &mut rng), Vec::<usize>::new());
    }
}
