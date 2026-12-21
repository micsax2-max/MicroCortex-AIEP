use crate::core::{CardColor, PlayerId, Rank, Suit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrickRuleSet {
    StandardAceHigh,
    Euchre,
    Belote,
    Skat,
    Pinochle,
}

/// Returns the effective suit of a card (in Euchre, the Left Bower belongs to the trump suit).
pub fn effective_suit(suit: Suit, rank: Rank, trump: Option<Suit>, rules: TrickRuleSet) -> Suit {
    if rules == TrickRuleSet::Euchre && rank == Rank::Jack {
        if let Some(t) = trump {
            if suit != t && suit.color() == t.color() {
                return t;
            }
        }
    }
    suit
}

/// Computes comparable trick-winning strength for a card given the led suit and optional trump.
pub fn trick_card_strength(
    suit: Suit,
    rank: Rank,
    led_suit: Suit,
    trump: Option<Suit>,
    rules: TrickRuleSet,
) -> u16 {
    let eff = effective_suit(suit, rank, trump, rules);
    let is_trump = trump == Some(eff);

    match rules {
        TrickRuleSet::StandardAceHigh => {
            if is_trump {
                200 + rank.value_ace_high() as u16
            } else if eff == led_suit {
                100 + rank.value_ace_high() as u16
            } else {
                0
            }
        }
        TrickRuleSet::Euchre => {
            if is_trump {
                let bonus = if rank == Rank::Jack && suit == trump.unwrap() {
                    30 // Right Bower
                } else if rank == Rank::Jack && suit.color() == trump.unwrap().color() {
                    29 // Left Bower
                } else {
                    rank.value_ace_high() as u16
                };
                200 + bonus
            } else if eff == led_suit {
                100 + rank.value_ace_high() as u16
            } else {
                0
            }
        }
        TrickRuleSet::Belote => {
            if is_trump {
                let ord = match rank {
                    Rank::Jack => 20,
                    Rank::Nine => 19,
                    Rank::Ace => 18,
                    Rank::Ten => 17,
                    Rank::King => 16,
                    Rank::Queen => 15,
                    Rank::Eight => 14,
                    _ => 13,
                };
                200 + ord
            } else if eff == led_suit {
                let ord = match rank {
                    Rank::Ace => 18,
                    Rank::Ten => 17,
                    Rank::King => 16,
                    Rank::Queen => 15,
                    Rank::Jack => 14,
                    other => other as u16,
                };
                100 + ord
            } else {
                0
            }
        }
        TrickRuleSet::Skat => {
            // In Skat, all 4 Jacks are top trumps (Clubs > Spades > Hearts > Diamonds)
            if rank == Rank::Jack {
                let j_ord = match suit {
                    Suit::Clubs => 40,
                    Suit::Spades => 39,
                    Suit::Hearts => 38,
                    Suit::Diamonds => 37,
                };
                return 200 + j_ord;
            }
            if is_trump {
                let ord = match rank {
                    Rank::Ace => 18,
                    Rank::Ten => 17,
                    Rank::King => 16,
                    Rank::Queen => 15,
                    other => other as u16,
                };
                200 + ord
            } else if eff == led_suit {
                let ord = match rank {
                    Rank::Ace => 18,
                    Rank::Ten => 17,
                    Rank::King => 16,
                    Rank::Queen => 15,
                    other => other as u16,
                };
                100 + ord
            } else {
                0
            }
        }
        TrickRuleSet::Pinochle => {
            // A > 10 > K > Q > J > 9
            let ord = match rank {
                Rank::Ace => 18,
                Rank::Ten => 17,
                Rank::King => 16,
                Rank::Queen => 15,
                Rank::Jack => 14,
                Rank::Nine => 13,
                other => other as u16,
            };
            if is_trump {
                200 + ord
            } else if eff == led_suit {
                100 + ord
            } else {
                0
            }
        }
    }
}

/// Resolves the winner of a completed trick: `(PlayerId, Suit, Rank)`.
pub fn resolve_trick_winner(
    plays: &[(PlayerId, Suit, Rank)],
    trump: Option<Suit>,
    rules: TrickRuleSet,
) -> Option<PlayerId> {
    let first = plays.first()?;
    let led_suit = effective_suit(first.1, first.2, trump, rules);

    let mut best_player = first.0;
    let mut best_score = trick_card_strength(first.1, first.2, led_suit, trump, rules);

    for &(pid, suit, rank) in &plays[1..] {
        let score = trick_card_strength(suit, rank, led_suit, trump, rules);
        if score > best_score {
            best_score = score;
            best_player = pid;
        }
    }
    Some(best_player)
}

/// Card point values for Belote, Skat, and Pinochle.
pub fn european_card_points(rank: Rank, is_trump: bool, rules: TrickRuleSet) -> u32 {
    match rules {
        TrickRuleSet::Belote => match (rank, is_trump) {
            (Rank::Jack, true) => 20,
            (Rank::Nine, true) => 14,
            (Rank::Ace, _) => 11,
            (Rank::Ten, _) => 10,
            (Rank::King, _) => 4,
            (Rank::Queen, _) => 3,
            (Rank::Jack, false) => 2,
            _ => 0,
        },
        TrickRuleSet::Skat => match rank {
            Rank::Ace => 11,
            Rank::Ten => 10,
            Rank::King => 4,
            Rank::Queen => 3,
            Rank::Jack => 2,
            _ => 0,
        },
        TrickRuleSet::Pinochle => match rank {
            Rank::Ace | Rank::Ten | Rank::King => 1,
            _ => 0,
        },
        _ => 0,
    }
}

pub fn partner_of(player: PlayerId, num_players: usize) -> Option<PlayerId> {
    if num_players == 4 {
        Some(PlayerId((player.0 + 2) % 4))
    } else {
        None
    }
}

pub fn opposite_color(c: CardColor) -> CardColor {
    match c {
        CardColor::Red => CardColor::Black,
        CardColor::Black => CardColor::Red,
    }
}
