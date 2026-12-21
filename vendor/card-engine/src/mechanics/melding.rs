use std::collections::BTreeMap;

use crate::core::{CardKind, Phase10Color, Phase10Value, Rank, Suit, TileColor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeldKind {
    Set,
    Run,
}

/// Validates whether a slice of standard/joker cards forms a valid Set (3+ same rank)
/// or Run (3+ consecutive same suit), optionally allowing wilds (Jokers or 2s in Canasta).
pub fn classify_standard_meld(cards: &[CardKind], twos_are_wild: bool) -> Option<MeldKind> {
    if cards.len() < 3 {
        return None;
    }
    let mut naturals: Vec<(Suit, Rank)> = Vec::new();
    let mut wilds = 0usize;

    for c in cards {
        match *c {
            CardKind::Joker { .. } => wilds += 1,
            CardKind::Standard { suit, rank } => {
                if twos_are_wild && rank == Rank::Two {
                    wilds += 1;
                } else {
                    naturals.push((suit, rank));
                }
            }
            _ => return None,
        }
    }

    if naturals.is_empty() {
        return None;
    }

    // Check Set: all natural cards share the same rank
    let first_rank = naturals[0].1;
    if naturals.iter().all(|&(_, r)| r == first_rank) {
        if twos_are_wild {
            // Canasta: at least 2 naturals and at most 3 wilds
            if naturals.len() >= 2 && wilds <= 3 {
                return Some(MeldKind::Set);
            }
        } else if cards.len() <= 4 {
            // Classic / Gin Rummy: distinct suits for naturals
            let mut suits: Vec<Suit> = naturals.iter().map(|&(s, _)| s).collect();
            suits.sort();
            suits.dedup();
            if suits.len() == naturals.len() {
                return Some(MeldKind::Set);
            }
        }
    }

    // Check Run: all naturals share suit and gaps can be filled by wilds
    let first_suit = naturals[0].0;
    if naturals.iter().all(|&(s, _)| s == first_suit) {
        let mut vals: Vec<u8> = naturals.iter().map(|&(_, r)| r.value_ace_low()).collect();
        vals.sort_unstable();
        vals.dedup();
        if vals.len() == naturals.len() {
            let span = (vals[vals.len() - 1] - vals[0]) as usize + 1;
            let gaps = span - vals.len();
            if gaps <= wilds && span <= 13 {
                return Some(MeldKind::Run);
            }
        }
    }

    None
}

/// Validates a Rummi / Mahjong-Rummy tile group (3-4 same number different colors) or run (3+ same color consecutive).
pub fn classify_rummi_meld(cards: &[CardKind]) -> Option<(MeldKind, u32)> {
    if cards.len() < 3 {
        return None;
    }
    let mut naturals: Vec<(TileColor, u8)> = Vec::new();
    let mut jokers = 0usize;
    for c in cards {
        match *c {
            CardKind::RummiTile {
                color: TileColor::Joker,
                ..
            } => jokers += 1,
            CardKind::RummiTile { color, number } => naturals.push((color, number)),
            _ => return None,
        }
    }
    if naturals.is_empty() {
        return None;
    }

    // Set of 3 or 4 same number, distinct colors
    let num = naturals[0].1;
    if cards.len() <= 4 && naturals.iter().all(|&(_, n)| n == num) {
        let mut colors: Vec<TileColor> = naturals.iter().map(|&(c, _)| c).collect();
        colors.sort();
        colors.dedup();
        if colors.len() == naturals.len() {
            let points = num as u32 * cards.len() as u32;
            return Some((MeldKind::Set, points));
        }
    }

    // Run of 3+ same color consecutive
    let col = naturals[0].0;
    if naturals.iter().all(|&(c, _)| c == col) {
        let mut nums: Vec<u8> = naturals.iter().map(|&(_, n)| n).collect();
        nums.sort_unstable();
        nums.dedup();
        if nums.len() == naturals.len() {
            let span = (nums[nums.len() - 1] - nums[0]) as usize + 1;
            if span - nums.len() <= jokers {
                let start = nums[0] as u32;
                let len = cards.len() as u32;
                let points = (0..len).map(|i| (start + i).min(13)).sum();
                return Some((MeldKind::Run, points));
            }
        }
    }
    None
}

/// Computes deadwood point value for Gin Rummy / Classic Rummy.
pub fn deadwood_points(cards: &[CardKind]) -> u32 {
    cards
        .iter()
        .map(|c| match *c {
            CardKind::Standard { rank, .. } => match rank {
                Rank::Ace => 1,
                Rank::Jack | Rank::Queen | Rank::King | Rank::Ten => 10,
                other => other as u32,
            },
            CardKind::Joker { .. } => 25,
            _ => 0,
        })
        .sum()
}

/// Official Phase 10 phase requirements (Phases 1 through 10).
pub fn satisfies_phase10_phase(phase: u8, cards: &[CardKind]) -> bool {
    let mut nums: Vec<u8> = Vec::new();
    let mut colors: Vec<Phase10Color> = Vec::new();
    let mut wilds = 0usize;

    for c in cards {
        match *c {
            CardKind::Phase10 {
                value: Phase10Value::Wild,
                ..
            } => wilds += 1,
            CardKind::Phase10 {
                color,
                value: Phase10Value::Number(n),
            } => {
                nums.push(n);
                colors.push(color);
            }
            _ => return false,
        }
    }

    let mut freq: BTreeMap<u8, usize> = BTreeMap::new();
    for &n in &nums {
        *freq.entry(n).or_insert(0) += 1;
    }

    let can_make_sets = |targets: &[usize]| -> bool {
        let mut counts: Vec<usize> = freq.values().copied().collect();
        counts.sort_unstable_by(|a, b| b.cmp(a));
        let mut w = wilds;
        for &need in targets {
            let have = if !counts.is_empty() {
                counts.remove(0)
            } else {
                0
            };
            if have < need {
                let deficit = need - have;
                if deficit > w {
                    return false;
                }
                w -= deficit;
            }
        }
        true
    };

    let can_make_run = |run_len: usize| -> bool {
        let mut unique = nums.clone();
        unique.sort_unstable();
        unique.dedup();
        for start in 1..=(13 - run_len as u8) {
            let end = start + run_len as u8 - 1;
            let matched = unique.iter().filter(|&&n| n >= start && n <= end).count();
            if matched + wilds >= run_len {
                return true;
            }
        }
        false
    };

    match phase {
        1 => can_make_sets(&[3, 3]),             // 2 sets of 3
        2 => can_make_sets(&[3]) && can_make_run(4), // 1 set of 3 + 1 run of 4
        3 => can_make_sets(&[4]) && can_make_run(4), // 1 set of 4 + 1 run of 4
        4 => can_make_run(7),                    // 1 run of 7
        5 => can_make_run(8),                    // 1 run of 8
        6 => can_make_run(9),                    // 1 run of 9
        7 => can_make_sets(&[4, 4]),             // 2 sets of 4
        8 => {
            // 7 cards of one color
            let mut cf: BTreeMap<Phase10Color, usize> = BTreeMap::new();
            for &c in &colors {
                *cf.entry(c).or_insert(0) += 1;
            }
            cf.values().copied().max().unwrap_or(0) + wilds >= 7
        }
        9 => can_make_sets(&[5, 2]),             // 1 set of 5 + 1 set of 2
        10 => can_make_sets(&[5, 3]),            // 1 set of 5 + 1 set of 3
        _ => false,
    }
}
