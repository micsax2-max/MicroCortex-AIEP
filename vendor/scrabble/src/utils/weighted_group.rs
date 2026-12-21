use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static RNG_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Lightweight zero-dependency XorShift64* PRNG for offline builds & Android NDK.
pub struct FastRng {
    state: u64,
}

impl FastRng {
    pub fn from_entropy() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        let ctr = RNG_COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
        let mut s = nanos ^ ctr.rotate_left(17) ^ 0xA076_1D64_78BD_642F;
        if s == 0 {
            s = 0xD1B5_4A32_D192_ED03;
        }
        FastRng { state: s }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = (self.next_u64() as usize) % (i + 1);
            slice.swap(i, j);
        }
    }
}

pub struct WeightedGroup {
    pub letters: Vec<char>,
    pub weight: u32,
}

/// ## WeightedGroup
/// ### Fields
/// - letters: Vec<char>
/// - weight: u32
impl WeightedGroup {
    pub fn new(letters: Vec<char>, weight: u32) -> Self {
        WeightedGroup { letters, weight }
    }
}

impl Clone for WeightedGroup {
    fn clone(&self) -> Self {
        Self {
            letters: self.letters.clone(),
            weight: self.weight,
        }
    }
}

pub struct WeightedGroups {
    pub frequency_groups: Vec<WeightedGroup>,
    pub score_groups: Vec<WeightedGroup>,
}

impl Clone for WeightedGroups {
    fn clone(&self) -> Self {
        Self {
            frequency_groups: self.frequency_groups.clone(),
            score_groups: self.score_groups.clone(),
        }
    }
}

impl Iterator for WeightedGroups {
    type Item = WeightedGroup;
    fn next(&mut self) -> Option<Self::Item> {
        self.frequency_groups.pop();
        self.score_groups.pop()
    }
}

/// ## WeightedGroups
/// Standard 100-tile English Scrabble letter frequencies and point values.
impl WeightedGroups {
    pub fn new() -> Self {
        let frequency_groups = vec![
            WeightedGroup::new(vec!['J', 'K', 'Q', 'X', 'Z'], 1),
            WeightedGroup::new(vec!['B', 'C', 'F', 'H', 'M', 'P', 'V', 'W', 'Y', '_'], 2),
            WeightedGroup::new(vec!['G'], 3),
            WeightedGroup::new(vec!['D', 'L', 'S', 'U'], 4),
            WeightedGroup::new(vec!['N', 'R', 'T'], 6),
            WeightedGroup::new(vec!['O'], 8),
            WeightedGroup::new(vec!['A', 'I'], 9),
            WeightedGroup::new(vec!['E'], 12),
        ];
        let score_groups = vec![
            WeightedGroup::new(vec!['_'], 0),
            WeightedGroup::new(vec!['A', 'E', 'I', 'L', 'N', 'O', 'R', 'S', 'T', 'U'], 1),
            WeightedGroup::new(vec!['D', 'G'], 2),
            WeightedGroup::new(vec!['B', 'C', 'M', 'P'], 3),
            WeightedGroup::new(vec!['F', 'H', 'V', 'W', 'Y'], 4),
            WeightedGroup::new(vec!['K'], 5),
            WeightedGroup::new(vec!['J', 'X'], 8),
            WeightedGroup::new(vec!['Q', 'Z'], 10),
        ];
        WeightedGroups {
            frequency_groups,
            score_groups,
        }
    }

    pub fn get_score(&self, letter: char) -> u32 {
        let upper = letter.to_ascii_uppercase();
        for group in &self.score_groups {
            if group.letters.contains(&upper) {
                return group.weight;
            }
        }
        0
    }
}
