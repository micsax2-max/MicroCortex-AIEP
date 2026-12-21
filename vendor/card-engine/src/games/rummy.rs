use crate::core::{CardId, CardKind, CardManager, ContainerId, EngineError, PlayerId, Visibility};
use crate::mechanics::{
    classify_rummi_meld, classify_standard_meld, deadwood_points, CardGame, GameAction,
    GameCategory, GameEvent, GameId, GameStatus,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RummyVariant {
    ClassicRummy,
    GinRummy,
    Canasta,
    Rummi,
}

/// Unified Rummy & Meld Engine covering Classic Rummy, Gin Rummy, Canasta, and Rummi (Mahjong/Rummy Hybrid).
#[derive(Debug, Clone)]
pub struct RummyGame {
    variant: RummyVariant,
    manager: CardManager,
    stock: ContainerId,
    discard: ContainerId,
    hands: Vec<ContainerId>,
    melds: Vec<ContainerId>,
    has_opened: Vec<bool>,
    scores: Vec<i64>,
    turn: usize,
    has_drawn: bool,
    turns_taken: usize,
    status: GameStatus,
}

impl RummyGame {
    pub fn new(variant: RummyVariant, num_players: usize, seed: u64) -> Self {
        let players = match variant {
            RummyVariant::GinRummy => 2,
            RummyVariant::Canasta => 4,
            _ => num_players.clamp(2, 4),
        };
        let mut manager = CardManager::new(seed);
        let stock = manager.add_pile("Stock", Visibility::Hidden, None);
        let discard = manager.add_pile("Discard", Visibility::TopOnly, None);

        match variant {
            RummyVariant::ClassicRummy | RummyVariant::GinRummy => {
                let _ = manager.spawn_standard_decks(stock, 1, 0);
            }
            RummyVariant::Canasta => {
                // Double deck + 4 jokers = 108 cards
                let _ = manager.spawn_standard_decks(stock, 2, 2);
            }
            RummyVariant::Rummi => {
                // 106 tiles (4 colors x 1-13 x 2 + 2 jokers)
                let _ = manager.spawn_rummi_tiles(stock);
            }
        }
        let _ = manager.shuffle_container(stock);

        let deal_count = match variant {
            RummyVariant::ClassicRummy => if players == 2 { 10 } else { 7 },
            RummyVariant::GinRummy => 10,
            RummyVariant::Canasta => 11,
            RummyVariant::Rummi => 14,
        };

        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            let h = manager.add_hand(format!("Player {} Hand", p), PlayerId(p), 30);
            let _ = manager.draw(stock, h, deal_count, Some(false));
            hands.push(h);
        }
        if variant != RummyVariant::Rummi {
            let _ = manager.draw(stock, discard, 1, Some(true));
        }

        Self {
            variant,
            manager,
            stock,
            discard,
            hands,
            melds: Vec::new(),
            has_opened: vec![false; players],
            scores: vec![0; players],
            turn: 0,
            has_drawn: false,
            turns_taken: 0,
            status: GameStatus::InProgress,
        }
    }

    fn card_kinds(&self, ids: &[CardId]) -> Vec<CardKind> {
        ids.iter()
            .filter_map(|&id| self.manager.card(id).map(|c| c.kind.clone()))
            .collect()
    }

    fn find_valid_meld_in_hand(&self, p: usize) -> Option<Vec<CardId>> {
        let hand = self.manager.cards_in(self.hands[p]);
        let n = hand.len();
        if n < 3 {
            return None;
        }
        // Scan 3-card combinations for a valid Set or Run
        for i in 0..n {
            for j in (i + 1)..n {
                for k in (j + 1)..n {
                    let cand = [hand[i], hand[j], hand[k]];
                    let kinds = self.card_kinds(&cand);
                    let valid = match self.variant {
                        RummyVariant::Rummi => {
                            classify_rummi_meld(&kinds).map_or(false, |(_, pts)| {
                                self.has_opened[p] || pts >= 30
                            })
                        }
                        RummyVariant::Canasta => classify_standard_meld(&kinds, true).is_some(),
                        _ => classify_standard_meld(&kinds, false).is_some(),
                    };
                    if valid {
                        return Some(cand.to_vec());
                    }
                }
            }
        }
        None
    }

    fn finish_with_winner(&mut self, winner: usize, reason: String) {
        for p in 0..self.hands.len() {
            if p != winner {
                let kinds = self.card_kinds(self.manager.cards_in(self.hands[p]));
                self.scores[winner] += deadwood_points(&kinds) as i64;
            }
        }
        self.status = GameStatus::Finished {
            winners: vec![PlayerId(winner)],
            scores: self.scores.clone(),
            reason,
        };
    }

    fn finish_stock_exhausted(&mut self) {
        let mut best_p = 0;
        let mut lowest = u32::MAX;
        for p in 0..self.hands.len() {
            let kinds = self.card_kinds(self.manager.cards_in(self.hands[p]));
            let dw = deadwood_points(&kinds);
            if dw < lowest {
                lowest = dw;
                best_p = p;
            }
        }
        self.finish_with_winner(best_p, format!("Stock exhausted; Player {} lowest deadwood ({})", best_p, lowest));
    }
}

impl CardGame for RummyGame {
    fn id(&self) -> GameId {
        match self.variant {
            RummyVariant::ClassicRummy => GameId::ClassicRummy,
            RummyVariant::GinRummy => GameId::GinRummy,
            RummyVariant::Canasta => GameId::Canasta,
            RummyVariant::Rummi => GameId::Rummi,
        }
    }

    fn name(&self) -> &'static str {
        match self.variant {
            RummyVariant::ClassicRummy => "Classic Rummy",
            RummyVariant::GinRummy => "Gin Rummy",
            RummyVariant::Canasta => "Canasta",
            RummyVariant::Rummi => "Rummi (Mahjong/Rummy Hybrid)",
        }
    }

    fn category(&self) -> GameCategory {
        GameCategory::RummyMeld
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
        let mut acts = Vec::new();
        if self.variant == RummyVariant::Rummi {
            if let Some(meld) = self.find_valid_meld_in_hand(self.turn) {
                acts.push(GameAction::Meld(meld));
            }
            if !self.manager.cards_in(self.stock).is_empty() {
                acts.push(GameAction::DrawCard);
            } else {
                acts.push(GameAction::EndTurn);
            }
            return acts;
        }

        if !self.has_drawn {
            if !self.manager.cards_in(self.stock).is_empty() {
                acts.push(GameAction::DrawCard);
            }
            if !self.manager.cards_in(self.discard).is_empty() {
                acts.push(GameAction::DrawFromDiscard);
            }
        } else {
            if self.variant != RummyVariant::GinRummy {
                if let Some(meld) = self.find_valid_meld_in_hand(self.turn) {
                    acts.push(GameAction::Meld(meld));
                }
            }
            let hand = self.manager.cards_in(self.hands[self.turn]);
            if self.variant == RummyVariant::GinRummy {
                let kinds = self.card_kinds(hand);
                let dw = deadwood_points(&kinds);
                if dw <= 10 && !hand.is_empty() {
                    acts.push(if dw == 0 {
                        GameAction::GoGin(hand[0])
                    } else {
                        GameAction::Knock(hand[0])
                    });
                }
            }
            for &cid in hand {
                acts.push(GameAction::Discard(cid));
            }
        }
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let p = self.turn;
        let mut events = Vec::new();

        match action {
            GameAction::DrawCard => {
                let drawn = self.manager.draw(self.stock, self.hands[p], 1, Some(false))?;
                if drawn.is_empty() {
                    self.finish_stock_exhausted();
                    return Ok(vec![GameEvent::new("stock_empty", "Stock exhausted")]);
                }
                events.push(GameEvent::new("draw", format!("Player {} draws from stock", p)));
                if self.variant == RummyVariant::Rummi {
                    self.turn = (self.turn + 1) % self.hands.len();
                    self.turns_taken += 1;
                    if self.manager.cards_in(self.stock).is_empty() {
                        self.finish_stock_exhausted();
                    }
                } else {
                    self.has_drawn = true;
                }
            }
            GameAction::DrawFromDiscard => {
                if self.variant == RummyVariant::Canasta {
                    // Take entire discard pile in Canasta
                    let all: Vec<CardId> = self.manager.cards_in(self.discard).to_vec();
                    self.manager.move_cards(&all, self.hands[p], Some(false))?;
                } else {
                    let _ = self.manager.draw(self.discard, self.hands[p], 1, Some(false))?;
                }
                self.has_drawn = true;
                events.push(GameEvent::new("draw_discard", format!("Player {} draws discard", p)));
            }
            GameAction::Meld(cards) => {
                let kinds = self.card_kinds(&cards);
                let ok = match self.variant {
                    RummyVariant::Rummi => classify_rummi_meld(&kinds).is_some(),
                    RummyVariant::Canasta => classify_standard_meld(&kinds, true).is_some(),
                    _ => classify_standard_meld(&kinds, false).is_some(),
                };
                if !ok {
                    return Err(EngineError::InvalidAction("cards do not form a valid meld".into()));
                }
                let zone = self
                    .manager
                    .add_board_zone(format!("Meld {}", self.melds.len() + 1), cards.len(), Some(PlayerId(p)));
                self.manager.move_cards(&cards, zone, Some(true))?;
                self.melds.push(zone);
                self.has_opened[p] = true;
                if self.variant == RummyVariant::Canasta && cards.len() >= 7 {
                    self.scores[p] += 500; // Canasta bonus
                }
                events.push(GameEvent::new("meld", format!("Player {} melds {} cards", p, cards.len())));
                if self.manager.cards_in(self.hands[p]).is_empty() {
                    self.finish_with_winner(p, format!("Player {} melded out!", p));
                } else if self.variant == RummyVariant::Rummi {
                    self.turn = (self.turn + 1) % self.hands.len();
                }
            }
            GameAction::Discard(cid) => {
                self.manager.move_card(cid, self.discard, Some(true))?;
                self.has_drawn = false;
                self.turns_taken += 1;
                events.push(GameEvent::new("discard", format!("Player {} discards", p)));
                if self.manager.cards_in(self.hands[p]).is_empty() {
                    self.finish_with_winner(p, format!("Player {} went out!", p));
                } else if self.manager.cards_in(self.stock).is_empty() || self.turns_taken >= 80 {
                    self.finish_stock_exhausted();
                } else {
                    self.turn = (self.turn + 1) % self.hands.len();
                }
            }
            GameAction::Knock(cid) | GameAction::GoGin(cid) => {
                self.manager.move_card(cid, self.discard, Some(true))?;
                let p_dw = deadwood_points(&self.card_kinds(self.manager.cards_in(self.hands[p])));
                let opp = (p + 1) % self.hands.len();
                let opp_dw = deadwood_points(&self.card_kinds(self.manager.cards_in(self.hands[opp])));
                if p_dw == 0 {
                    self.scores[p] += opp_dw as i64 + 25;
                    self.finish_with_winner(p, format!("Player {} declares GIN (+25 bonus)", p));
                } else if p_dw < opp_dw {
                    self.scores[p] += (opp_dw - p_dw) as i64;
                    self.finish_with_winner(p, format!("Player {} knocks ({} vs {})", p, p_dw, opp_dw));
                } else {
                    // Undercut!
                    self.scores[opp] += (p_dw - opp_dw) as i64 + 25;
                    self.finish_with_winner(opp, format!("Player {} UNDERCUTS knocker!", opp));
                }
                events.push(GameEvent::new("knock", "Gin Rummy round concluded"));
            }
            GameAction::EndTurn => {
                self.turn = (self.turn + 1) % self.hands.len();
                self.turns_taken += 1;
                if self.turns_taken >= 60 {
                    self.finish_stock_exhausted();
                }
            }
            _ => return Err(EngineError::InvalidAction("unsupported rummy action".into())),
        }
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }

    fn summary(&self) -> String {
        format!(
            "{} | Stock: {} | Melds: {} | Turn: P{}",
            self.name(),
            self.manager.cards_in(self.stock).len(),
            self.melds.len(),
            self.turn
        )
    }
}
