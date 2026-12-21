use crate::core::{CardId, CardManager, ContainerId, EngineError, PlayerId, Rank, Suit, Visibility};
use crate::mechanics::{
    effective_suit, european_card_points, resolve_trick_winner, CardGame, GameAction, GameCategory,
    GameEvent, GameId, GameStatus, TrickRuleSet,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrickVariant {
    Spades,
    Hearts,
    Euchre,
    Belote,
    Skat,
    Pinochle,
    Whist,
}

/// Complete Trick-Taking Engine covering Spades, Hearts, Euchre, Belote, Skat, Pinochle, and Whist.
#[derive(Debug, Clone)]
pub struct TrickTakingGame {
    variant: TrickVariant,
    manager: CardManager,
    hands: Vec<ContainerId>,
    trick_zone: ContainerId,
    _kitty: ContainerId,
    trump: Option<Suit>,
    bidding_phase: bool,
    bids: Vec<Option<u8>>,
    turn: usize,
    current_trick: Vec<(PlayerId, CardId, Suit, Rank)>,
    tricks_won: Vec<u8>,
    points: Vec<i64>,
    hearts_or_spades_broken: bool,
    total_tricks_in_hand: u8,
    status: GameStatus,
}

impl TrickTakingGame {
    pub fn new(variant: TrickVariant, seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let trick_zone = manager.add_board_zone("Current Trick", 4, None);
        let kitty = manager.add_pile("Kitty / Skat", Visibility::TopOnly, None);

        let (num_players, cards_each, rules_trump, needs_bidding) = match variant {
            TrickVariant::Spades => {
                let _ = manager.spawn_standard_decks(deck, 1, 0);
                (4, 13, Some(Suit::Spades), true)
            }
            TrickVariant::Hearts => {
                let _ = manager.spawn_standard_decks(deck, 1, 0);
                (4, 13, None, false)
            }
            TrickVariant::Euchre => {
                let _ = manager.spawn_stripped_deck(deck, Rank::Nine, 1); // 24 cards
                (4, 5, None, true)
            }
            TrickVariant::Belote => {
                let _ = manager.spawn_stripped_deck(deck, Rank::Seven, 1); // 32 cards
                (4, 8, None, true)
            }
            TrickVariant::Skat => {
                let _ = manager.spawn_stripped_deck(deck, Rank::Seven, 1); // 32 cards: 10 each + 2 skat
                (3, 10, Some(Suit::Clubs), true)
            }
            TrickVariant::Pinochle => {
                let _ = manager.spawn_stripped_deck(deck, Rank::Nine, 2); // 48 cards
                (4, 12, None, true)
            }
            TrickVariant::Whist => {
                let _ = manager.spawn_standard_decks(deck, 1, 0);
                (4, 13, None, false)
            }
        };

        let _ = manager.shuffle_container(deck);

        let mut hands = Vec::with_capacity(num_players);
        for p in 0..num_players {
            let h = manager.add_hand(format!("Player {} Hand", p), PlayerId(p), cards_each);
            let _ = manager.draw(deck, h, cards_each, Some(false));
            hands.push(h);
        }

        // Remaining cards go to kitty (Euchre 4, Skat 2)
        let rem = manager.cards_in(deck).len();
        if rem > 0 {
            let _ = manager.draw(deck, kitty, rem, Some(true));
        }

        // Determine initial trump for Whist (last dealt card) or Euchre/Belote turned-up card
        let mut trump = rules_trump;
        if variant == TrickVariant::Whist {
            if let Some(&last_card) = manager.cards_in(hands[3]).last() {
                trump = manager.card(last_card).and_then(|c| c.kind.standard()).map(|(s, _)| s);
            }
        } else if matches!(variant, TrickVariant::Euchre | TrickVariant::Belote | TrickVariant::Pinochle) {
            trump = manager
                .cards_in(kitty)
                .last()
                .and_then(|&id| manager.card(id))
                .and_then(|c| c.kind.standard())
                .map(|(s, _)| s)
                .or(Some(Suit::Spades));
        }

        // In Hearts, whoever holds 2 of Clubs leads
        let mut start_turn = 0;
        if variant == TrickVariant::Hearts {
            for (p, &hid) in hands.iter().enumerate() {
                if manager.cards_in(hid).iter().any(|&id| {
                    manager.card(id).and_then(|c| c.kind.standard())
                        == Some((Suit::Clubs, Rank::Two))
                }) {
                    start_turn = p;
                    break;
                }
            }
        }

        Self {
            variant,
            manager,
            hands,
            trick_zone,
            _kitty: kitty,
            trump,
            bidding_phase: needs_bidding,
            bids: vec![None; num_players],
            turn: start_turn,
            current_trick: Vec::new(),
            tricks_won: vec![0; num_players],
            points: vec![0; num_players],
            hearts_or_spades_broken: false,
            total_tricks_in_hand: cards_each as u8,
            status: GameStatus::InProgress,
        }
    }

    fn ruleset(&self) -> TrickRuleSet {
        match self.variant {
            TrickVariant::Euchre => TrickRuleSet::Euchre,
            TrickVariant::Belote => TrickRuleSet::Belote,
            TrickVariant::Skat => TrickRuleSet::Skat,
            TrickVariant::Pinochle => TrickRuleSet::Pinochle,
            _ => TrickRuleSet::StandardAceHigh,
        }
    }

    fn legal_cards_for(&self, p: usize) -> Vec<CardId> {
        let hand = self.manager.cards_in(self.hands[p]);
        let rules = self.ruleset();

        if let Some(&(_, _, first_s, first_r)) = self.current_trick.first() {
            let led = effective_suit(first_s, first_r, self.trump, rules);
            let follow: Vec<CardId> = hand
                .iter()
                .copied()
                .filter(|&id| {
                    self.manager
                        .card(id)
                        .and_then(|c| c.kind.standard())
                        .map(|(s, r)| effective_suit(s, r, self.trump, rules) == led)
                        .unwrap_or(false)
                })
                .collect();
            if !follow.is_empty() {
                return follow;
            }
            return hand.to_vec();
        }

        // Leading a trick
        if self.variant == TrickVariant::Hearts {
            if self.tricks_won.iter().sum::<u8>() == 0 {
                if let Some(&two_clubs) = hand.iter().find(|&&id| {
                    self.manager.card(id).and_then(|c| c.kind.standard())
                        == Some((Suit::Clubs, Rank::Two))
                }) {
                    return vec![two_clubs];
                }
            }
            if !self.hearts_or_spades_broken {
                let non_hearts: Vec<CardId> = hand
                    .iter()
                    .copied()
                    .filter(|&id| {
                        self.manager
                            .card(id)
                            .and_then(|c| c.kind.standard())
                            .map(|(s, _)| s != Suit::Hearts)
                            .unwrap_or(true)
                    })
                    .collect();
                if !non_hearts.is_empty() {
                    return non_hearts;
                }
            }
        } else if self.variant == TrickVariant::Spades && !self.hearts_or_spades_broken {
            let non_spades: Vec<CardId> = hand
                .iter()
                .copied()
                .filter(|&id| {
                    self.manager
                        .card(id)
                        .and_then(|c| c.kind.standard())
                        .map(|(s, _)| s != Suit::Spades)
                        .unwrap_or(true)
                })
                .collect();
            if !non_spades.is_empty() {
                return non_spades;
            }
        }
        hand.to_vec()
    }

    fn score_completed_hand(&mut self) {
        let n = self.hands.len();
        match self.variant {
            TrickVariant::Hearts => {
                // Shoot the Moon check: 26 penalty points -> 0 for shooter, +26 to others
                if let Some(shooter) = self.points.iter().position(|&pt| pt == 26) {
                    for p in 0..n {
                        self.points[p] = if p == shooter { 0 } else { 26 };
                    }
                }
                let min_pts = *self.points.iter().min().unwrap_or(&0);
                let winners: Vec<PlayerId> = (0..n)
                    .filter(|&p| self.points[p] == min_pts)
                    .map(PlayerId)
                    .collect();
                self.status = GameStatus::Finished {
                    winners,
                    scores: self.points.clone(),
                    reason: format!("Hearts complete (lowest penalty {} wins)", min_pts),
                };
            }
            TrickVariant::Spades => {
                let mut team_scores = vec![0i64; 2];
                for team in 0..2 {
                    let bid = self.bids[team].unwrap_or(2) + self.bids[team + 2].unwrap_or(2);
                    let taken = self.tricks_won[team] + self.tricks_won[team + 2];
                    team_scores[team] = if taken >= bid {
                        bid as i64 * 10 + (taken - bid) as i64
                    } else {
                        -(bid as i64 * 10)
                    };
                }
                let win_team = if team_scores[0] >= team_scores[1] { 0 } else { 1 };
                self.status = GameStatus::Finished {
                    winners: vec![PlayerId(win_team), PlayerId(win_team + 2)],
                    scores: team_scores,
                    reason: "Spades hand scored".into(),
                };
            }
            TrickVariant::Euchre | TrickVariant::Whist => {
                let t0 = (self.tricks_won[0] + self.tricks_won[2]) as i64;
                let t1 = (self.tricks_won[1] + self.tricks_won[3]) as i64;
                let win_team = if t0 >= t1 { 0 } else { 1 };
                self.status = GameStatus::Finished {
                    winners: vec![PlayerId(win_team), PlayerId(win_team + 2)],
                    scores: vec![t0, t1],
                    reason: format!("{:?} hand complete ({} - {})", self.variant, t0, t1),
                };
            }
            TrickVariant::Belote | TrickVariant::Pinochle => {
                let t0 = self.points[0] + self.points[2];
                let t1 = self.points[1] + self.points[3];
                let win_team = if t0 >= t1 { 0 } else { 1 };
                self.status = GameStatus::Finished {
                    winners: vec![PlayerId(win_team), PlayerId(win_team + 2)],
                    scores: vec![t0, t1],
                    reason: format!("{:?} hand complete ({} - {} pts)", self.variant, t0, t1),
                };
            }
            TrickVariant::Skat => {
                let max_pts = *self.points.iter().max().unwrap_or(&0);
                let winners = (0..n)
                    .filter(|&p| self.points[p] == max_pts)
                    .map(PlayerId)
                    .collect();
                self.status = GameStatus::Finished {
                    winners,
                    scores: self.points.clone(),
                    reason: format!("Skat hand complete (high score {})", max_pts),
                };
            }
        }
    }
}

impl CardGame for TrickTakingGame {
    fn id(&self) -> GameId {
        match self.variant {
            TrickVariant::Spades => GameId::Spades,
            TrickVariant::Hearts => GameId::Hearts,
            TrickVariant::Euchre => GameId::Euchre,
            TrickVariant::Belote => GameId::Belote,
            TrickVariant::Skat => GameId::Skat,
            TrickVariant::Pinochle => GameId::Pinochle,
            TrickVariant::Whist => GameId::Whist,
        }
    }

    fn name(&self) -> &'static str {
        match self.variant {
            TrickVariant::Spades => "Spades",
            TrickVariant::Hearts => "Hearts",
            TrickVariant::Euchre => "Euchre",
            TrickVariant::Belote => "Belote",
            TrickVariant::Skat => "Skat",
            TrickVariant::Pinochle => "Pinochle",
            TrickVariant::Whist => "Whist",
        }
    }

    fn category(&self) -> GameCategory {
        GameCategory::TrickTaking
    }

    fn status(&self) -> GameStatus {
        self.status.clone()
    }

    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(self.turn))
    }

    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        if self.bidding_phase {
            match self.variant {
                TrickVariant::Euchre => {
                    vec![GameAction::OrderUpTrump(true), GameAction::OrderUpTrump(false)]
                }
                _ => vec![
                    GameAction::Bid {
                        amount: 3,
                        trump: self.trump,
                    },
                    GameAction::Bid {
                        amount: 0,
                        trump: self.trump,
                    },
                ],
            }
        } else {
            self.legal_cards_for(self.turn)
                .into_iter()
                .map(GameAction::PlayCard)
                .collect()
        }
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let n = self.hands.len();
        let mut events = Vec::new();

        if self.bidding_phase {
            match action {
                GameAction::OrderUpTrump(order) => {
                    self.bids[self.turn] = Some(if order { 1 } else { 0 });
                    if order || self.bids.iter().all(|b| b.is_some()) {
                        self.bidding_phase = false;
                        self.turn = 0;
                        events.push(GameEvent::new(
                            "trump",
                            format!("Euchre trump locked: {:?}", self.trump),
                        ));
                    } else {
                        self.turn = (self.turn + 1) % n;
                    }
                }
                GameAction::Bid { amount, trump } => {
                    self.bids[self.turn] = Some(amount);
                    if let Some(t) = trump {
                        self.trump = Some(t);
                    }
                    if self.bids.iter().all(|b| b.is_some()) {
                        self.bidding_phase = false;
                        self.turn = 0;
                        events.push(GameEvent::new("bidding_done", "Trick play begins"));
                    } else {
                        self.turn = (self.turn + 1) % n;
                    }
                }
                _ => return Err(EngineError::InvalidAction("expected Bid or OrderUpTrump".into())),
            }
            return Ok(events);
        }

        let card_id = match action {
            GameAction::PlayCard(cid) => cid,
            _ => return Err(EngineError::InvalidAction("expected PlayCard".into())),
        };
        if !self.legal_cards_for(self.turn).contains(&card_id) {
            return Err(EngineError::InvalidAction("illegal card for current trick".into()));
        }
        let (suit, rank) = self
            .manager
            .card(card_id)
            .and_then(|c| c.kind.standard())
            .ok_or(EngineError::CardNotFound(card_id))?;

        if (self.variant == TrickVariant::Hearts && suit == Suit::Hearts)
            || (self.variant == TrickVariant::Spades && suit == Suit::Spades)
        {
            self.hearts_or_spades_broken = true;
        }

        self.manager.move_card(card_id, self.trick_zone, Some(true))?;
        self.current_trick
            .push((PlayerId(self.turn), card_id, suit, rank));

        if self.current_trick.len() == n {
            let plays: Vec<(PlayerId, Suit, Rank)> = self
                .current_trick
                .iter()
                .map(|&(p, _, s, r)| (p, s, r))
                .collect();
            let rules = self.ruleset();
            let winner = resolve_trick_winner(&plays, self.trump, rules).unwrap();
            self.tricks_won[winner.0] += 1;

            // Accumulate per-trick points
            match self.variant {
                TrickVariant::Hearts => {
                    let mut penalty = 0i64;
                    for &(_, s, r) in &plays {
                        if s == Suit::Hearts {
                            penalty += 1;
                        } else if s == Suit::Spades && r == Rank::Queen {
                            penalty += 13;
                        }
                    }
                    self.points[winner.0] += penalty;
                }
                TrickVariant::Belote | TrickVariant::Skat | TrickVariant::Pinochle => {
                    let pts: i64 = plays
                        .iter()
                        .map(|&(_, s, r)| {
                            let is_t = self.trump == Some(s);
                            european_card_points(r, is_t, rules) as i64
                        })
                        .sum();
                    self.points[winner.0] += pts;
                }
                _ => {}
            }

            self.current_trick.clear();
            self.turn = winner.0;
            events.push(GameEvent::new(
                "trick",
                format!("Player {} wins trick", winner.0),
            ));

            let total_played: u8 = self.tricks_won.iter().sum();
            if total_played >= self.total_tricks_in_hand {
                self.score_completed_hand();
            }
        } else {
            self.turn = (self.turn + 1) % n;
        }
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }

    fn summary(&self) -> String {
        format!(
            "{} | Trump: {:?} | Tricks: {:?} | Points: {:?}",
            self.name(),
            self.trump,
            self.tricks_won,
            self.points
        )
    }
}
