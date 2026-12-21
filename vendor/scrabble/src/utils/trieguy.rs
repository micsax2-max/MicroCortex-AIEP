use std::sync::OnceLock;

static RAW_DICTIONARY: &str = include_str!("../data/dictionary.txt");
static GLOBAL_WORDS: OnceLock<Vec<&'static str>> = OnceLock::new();

/// Fast, zero-copy embedded Scrabble dictionary (267,750 words).
/// Backed by a sorted slice of static string references for O(log N) exact lookup
/// and O(log N) prefix checks with minimal RAM footprint on Android.
pub struct Dictionary {
    words: &'static [&'static str],
}

impl Dictionary {
    pub fn global() -> Self {
        let vec = GLOBAL_WORDS.get_or_init(|| {
            let mut words: Vec<&'static str> = RAW_DICTIONARY
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect();
            // Ensure sorted for binary search (file is already sorted, sort_unstable is near-instant)
            if !words.windows(2).all(|w| w[0] <= w[1]) {
                words.sort_unstable();
            }
            words
        });
        Dictionary {
            words: vec.as_slice(),
        }
    }

    #[inline]
    pub fn contains(&self, word: &str) -> bool {
        self.words.binary_search(&word).is_ok()
    }

    #[inline]
    pub fn has_prefix(&self, prefix: &str) -> bool {
        if prefix.is_empty() {
            return true;
        }
        let idx = self.words.partition_point(|&w| w < prefix);
        idx < self.words.len() && self.words[idx].starts_with(prefix)
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }
}

/// Backwards-compatible wrapper used by the original CLI solver.
pub(crate) struct TrieTree {
    dict: Dictionary,
}

impl TrieTree {
    pub fn new() -> Self {
        TrieTree {
            dict: Dictionary::global(),
        }
    }

    pub fn search(&mut self, word: &str) -> bool {
        self.dict.contains(word)
    }
}
