use crate::core::{Rank, Suit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HandCategory {
    HighCard = 0,
    OnePair = 1,
    TwoPair = 2,
    ThreeOfAKind = 3,
    Straight = 4,
    Flush = 5,
    FullHouse = 6,
    FourOfAKind = 7,
    StraightFlush = 8,
    RoyalFlush = 9,
}

/// Fully ordered poker hand score: higher compares greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PokerHandRank {
    pub category: HandCategory,
    /// Descending tie-breaker ranks (e.g., quads rank + kicker, or 5 high cards).
    pub tiebreakers: [u8; 5],
}

/// Evaluates an exact 5-card poker hand.
pub fn evaluate_5(cards: &[(Suit, Rank); 5]) -> PokerHandRank {
    let mut vals: [u8; 5] = cards.map(|(_, r)| r.value_ace_high());
    vals.sort_unstable_by(|a, b| b.cmp(a));

    let is_flush = cards.iter().all(|(s, _)| *s == cards[0].0);

    // Check straight (including wheel A-5-4-3-2)
    let straight_high = if vals[0] == vals[1] + 1
        && vals[1] == vals[2] + 1
        && vals[2] == vals[3] + 1
        && vals[3] == vals[4] + 1
    {
        Some(vals[0])
    } else if vals == [14, 5, 4, 3, 2] {
        Some(5)
    } else {
        None
    };

    if is_flush {
        if let Some(high) = straight_high {
            let cat = if high == 14 {
                HandCategory::RoyalFlush
            } else {
                HandCategory::StraightFlush
            };
            return PokerHandRank {
                category: cat,
                tiebreakers: [high, 0, 0, 0, 0],
            };
        }
    }

    // Frequency counts
    let mut counts = [0u8; 15];
    for &v in &vals {
        counts[v as usize] += 1;
    }
    let mut groups: Vec<(u8, u8)> = Vec::new(); // (count, rank)
    for r in (2..=14u8).rev() {
        if counts[r as usize] > 0 {
            groups.push((counts[r as usize], r));
        }
    }
    groups.sort_unstable_by(|a, b| b.cmp(a));

    let mut tb = [0u8; 5];
    for (i, &(_, r)) in groups.iter().take(5).enumerate() {
        tb[i] = r;
    }

    match groups[0].0 {
        4 => PokerHandRank {
            category: HandCategory::FourOfAKind,
            tiebreakers: tb,
        },
        3 if groups.len() >= 2 && groups[1].0 == 2 => PokerHandRank {
            category: HandCategory::FullHouse,
            tiebreakers: tb,
        },
        _ if is_flush => PokerHandRank {
            category: HandCategory::Flush,
            tiebreakers: vals,
        },
        _ if straight_high.is_some() => PokerHandRank {
            category: HandCategory::Straight,
            tiebreakers: [straight_high.unwrap(), 0, 0, 0, 0],
        },
        3 => PokerHandRank {
            category: HandCategory::ThreeOfAKind,
            tiebreakers: tb,
        },
        2 if groups.len() >= 2 && groups[1].0 == 2 => PokerHandRank {
            category: HandCategory::TwoPair,
            tiebreakers: tb,
        },
        2 => PokerHandRank {
            category: HandCategory::OnePair,
            tiebreakers: tb,
        },
        _ => PokerHandRank {
            category: HandCategory::HighCard,
            tiebreakers: vals,
        },
    }
}

/// Evaluates the best 5-card hand from any slice of 5..=7+ cards (Hold'em, 7-Card Stud).
pub fn evaluate_best(cards: &[(Suit, Rank)]) -> Option<PokerHandRank> {
    let n = cards.len();
    if n < 5 {
        return None;
    }
    let mut best: Option<PokerHandRank> = None;
    for a in 0..n {
        for b in (a + 1)..n {
            for c in (b + 1)..n {
                for d in (c + 1)..n {
                    for e in (d + 1)..n {
                        let hand = [cards[a], cards[b], cards[c], cards[d], cards[e]];
                        let rank = evaluate_5(&hand);
                        if best.map_or(true, |cur| rank > cur) {
                            best = Some(rank);
                        }
                    }
                }
            }
        }
    }
    best
}

/// Evaluates Omaha: must use EXACTLY 2 hole cards and EXACTLY 3 board cards.
pub fn evaluate_omaha(hole: &[(Suit, Rank)], board: &[(Suit, Rank)]) -> Option<PokerHandRank> {
    if hole.len() < 2 || board.len() < 3 {
        return None;
    }
    let mut best: Option<PokerHandRank> = None;
    for h1 in 0..hole.len() {
        for h2 in (h1 + 1)..hole.len() {
            for b1 in 0..board.len() {
                for b2 in (b1 + 1)..board.len() {
                    for b3 in (b2 + 1)..board.len() {
                        let hand = [hole[h1], hole[h2], board[b1], board[b2], board[b3]];
                        let rank = evaluate_5(&hand);
                        if best.map_or(true, |cur| rank > cur) {
                            best = Some(rank);
                        }
                    }
                }
            }
        }
    }
    best
}
