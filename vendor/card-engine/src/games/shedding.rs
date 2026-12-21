use crate::core::{
    CardId, CardKind, CardManager, ContainerId, EngineError, Phase10Value, PlayerId, Rank, Suit,
    Visibility,
};
use crate::mechanics::{
    satisfies_phase10_phase, CardGame, GameAction, GameCategory, GameEvent, GameId, GameStatus,
};

// ============================================================================
// 1. PRESIDENT (SCUM) & BIG TWO (Climbing / Shedding)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClimbingVariant {
    President,
    BigTwo,
}

#[derive(Debug, Clone)]
pub struct ClimbingGame {
    variant: ClimbingVariant,
    manager: CardManager,
    hands: Vec<ContainerId>,
    table: ContainerId,
    turn: usize,
    last_combo: Option<(usize, usize, u8)>, // (player, count, strength)
    passes_in_row: usize,
    finish_order: Vec<PlayerId>,
    status: GameStatus,
}

impl ClimbingGame {
    pub fn new(variant: ClimbingVariant, num_players: usize, seed: u64) -> Self {
        let players = match variant {
            ClimbingVariant::BigTwo => 4,
            ClimbingVariant::President => num_players.clamp(3, 6),
        };
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let table = manager.add_pile("Table", Visibility::TopOnly, None);
        let _ = manager.spawn_standard_decks(deck, 1, 0);
        let _ = manager.shuffle_container(deck);

        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            hands.push(manager.add_hand(format!("Player {}", p), PlayerId(p), 20));
        }
        let mut idx = 0;
        while !manager.cards_in(deck).is_empty() {
            let _ = manager.draw(deck, hands[idx % players], 1, Some(false));
            idx += 1;
        }

        // In Big Two, 3 of Diamonds leads
        let mut start_turn = 0;
        if variant == ClimbingVariant::BigTwo {
            for (p, &h) in hands.iter().enumerate() {
                if manager.cards_in(h).iter().any(|&id| {
                    manager.card(id).and_then(|c| c.kind.standard())
                        == Some((Suit::Diamonds, Rank::Three))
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
            table,
            turn: start_turn,
            last_combo: None,
            passes_in_row: 0,
            finish_order: Vec::new(),
            status: GameStatus::InProgress,
        }
    }

    /// Both President and Big Two rank 2 highest (3 lowest .. Ace .. 2 highest).
    fn card_strength(&self, cid: CardId) -> u8 {
        match self.manager.card(cid).and_then(|c| c.kind.standard()) {
            Some((suit, rank)) => {
                let base = match rank {
                    Rank::Two => 15,
                    other => other as u8,
                };
                if self.variant == ClimbingVariant::BigTwo {
                    let suit_ord = match suit {
                        Suit::Diamonds => 0,
                        Suit::Clubs => 1,
                        Suit::Hearts => 2,
                        Suit::Spades => 3,
                    };
                    base * 4 + suit_ord
                } else {
                    base
                }
            }
            None => 0,
        }
    }

    fn advance_turn(&mut self) {
        let n = self.hands.len();
        for offset in 1..=n {
            let next = (self.turn + offset) % n;
            if !self.manager.cards_in(self.hands[next]).is_empty() {
                self.turn = next;
                return;
            }
        }
    }
}

impl CardGame for ClimbingGame {
    fn id(&self) -> GameId {
        match self.variant {
            ClimbingVariant::President => GameId::President,
            ClimbingVariant::BigTwo => GameId::BigTwo,
        }
    }
    fn name(&self) -> &'static str {
        match self.variant {
            ClimbingVariant::President => "President (Scum)",
            ClimbingVariant::BigTwo => "Big Two",
        }
    }
    fn category(&self) -> GameCategory {
        GameCategory::SheddingClimbing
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
        let hand = self.manager.cards_in(self.hands[self.turn]);
        let min_strength = self.last_combo.map(|(_, _, s)| s).unwrap_or(0);
        let req_count = self.last_combo.map(|(_, c, _)| c).unwrap_or(1);

        if req_count == 1 {
            for &cid in hand {
                if self.card_strength(cid) > min_strength {
                    acts.push(GameAction::PlayCards(vec![cid]));
                }
            }
        }
        // Group same-rank sets (pairs, triples, quads)
        for rank in Rank::ALL {
            let same: Vec<CardId> = hand
                .iter()
                .copied()
                .filter(|&id| {
                    self.manager
                        .card(id)
                        .and_then(|c| c.kind.standard())
                        .map(|(_, r)| r == rank)
                        .unwrap_or(false)
                })
                .collect();
            if same.len() >= 2 {
                let s_val = same.iter().map(|&c| self.card_strength(c)).max().unwrap_or(0);
                if (self.last_combo.is_none() || req_count == 2) && s_val > min_strength {
                    acts.push(GameAction::PlayCards(same[..2].to_vec()));
                }
                if same.len() >= 3 && (self.last_combo.is_none() || req_count == 3) && s_val > min_strength {
                    acts.push(GameAction::PlayCards(same[..3].to_vec()));
                }
            }
        }
        if self.last_combo.is_some() {
            acts.push(GameAction::Pass);
        }
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let active_count = self
            .hands
            .iter()
            .filter(|&&h| !self.manager.cards_in(h).is_empty())
            .count();

        match action {
            GameAction::Pass => {
                self.passes_in_row += 1;
                if self.passes_in_row + 1 >= active_count {
                    // Pile clears!
                    self.last_combo = None;
                    self.passes_in_row = 0;
                }
                self.advance_turn();
            }
            GameAction::PlayCards(cards) => {
                if cards.is_empty() {
                    return Err(EngineError::InvalidAction("cannot play 0 cards".into()));
                }
                let strength = cards.iter().map(|&c| self.card_strength(c)).max().unwrap_or(0);
                self.manager.move_cards(&cards, self.table, Some(true))?;
                let actor = self.turn;
                self.passes_in_row = 0;

                // Playing a 2 in President clears the pile immediately
                let is_two = self
                    .manager
                    .card(cards[0])
                    .and_then(|c| c.kind.standard())
                    .map(|(_, r)| r == Rank::Two)
                    .unwrap_or(false);

                if self.manager.cards_in(self.hands[actor]).is_empty() {
                    self.finish_order.push(PlayerId(actor));
                    self.status = GameStatus::Finished {
                        winners: vec![self.finish_order[0]],
                        scores: self
                            .hands
                            .iter()
                            .map(|&h| -(self.manager.cards_in(h).len() as i64))
                            .collect(),
                        reason: format!("Player {} is President / Big Two Winner!", actor),
                    };
                    return Ok(vec![GameEvent::new("win", format!("Player {} shed all cards!", actor))]);
                }

                if self.variant == ClimbingVariant::President && is_two {
                    self.last_combo = None;
                } else {
                    self.last_combo = Some((actor, cards.len(), strength));
                    self.advance_turn();
                }
            }
            _ => return Err(EngineError::InvalidAction("unsupported climbing action".into())),
        }
        Ok(vec![GameEvent::new("climb", "Table updated")])
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "{} | Last Combo: {:?} | Turn: P{}",
            self.name(),
            self.last_combo,
            self.turn
        )
    }
}

// ============================================================================
// 2. DURAK (Russian Attack/Defend Shedding Game, 36-card deck)
// ============================================================================

#[derive(Debug, Clone)]
pub struct DurakGame {
    manager: CardManager,
    deck: ContainerId,
    discard: ContainerId,
    table: ContainerId,
    hands: Vec<ContainerId>,
    trump: Suit,
    attacker: usize,
    defender: usize,
    bouts: Vec<(CardId, Option<CardId>)>,
    rounds: usize,
    status: GameStatus,
}

impl DurakGame {
    pub fn new(num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(2, 6);
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let discard = manager.add_pile("Bito (Discard)", Visibility::Hidden, None);
        let table = manager.add_board_zone("Table", 6, None);
        let _ = manager.spawn_stripped_deck(deck, Rank::Six, 1); // 36 cards
        let _ = manager.shuffle_container(deck);

        let trump = manager
            .cards_in(deck)
            .first()
            .and_then(|&id| manager.card(id))
            .and_then(|c| c.kind.standard())
            .map(|(s, _)| s)
            .unwrap_or(Suit::Spades);

        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            let h = manager.add_hand(format!("Player {}", p), PlayerId(p), 36);
            let _ = manager.draw(deck, h, 6, Some(false));
            hands.push(h);
        }

        Self {
            manager,
            deck,
            discard,
            table,
            hands,
            trump,
            attacker: 0,
            defender: 1 % players,
            bouts: Vec::new(),
            rounds: 0,
            status: GameStatus::InProgress,
        }
    }

    fn can_beat(&self, attack_card: CardId, defend_card: CardId) -> bool {
        let (asuit, arank) = match self.manager.card(attack_card).and_then(|c| c.kind.standard()) {
            Some(x) => x,
            None => return false,
        };
        let (dsuit, drank) = match self.manager.card(defend_card).and_then(|c| c.kind.standard()) {
            Some(x) => x,
            None => return false,
        };
        if dsuit == asuit {
            drank > arank
        } else {
            dsuit == self.trump && asuit != self.trump
        }
    }

    fn undefended_index(&self) -> Option<usize> {
        self.bouts.iter().position(|&(_, def)| def.is_none())
    }

    fn refill_hands(&mut self) {
        let n = self.hands.len();
        for offset in 0..n {
            let p = (self.attacker + offset) % n;
            let cur = self.manager.cards_in(self.hands[p]).len();
            if cur < 6 {
                let _ = self.manager.draw(self.deck, self.hands[p], 6 - cur, Some(false));
            }
        }
    }

    fn check_winner(&mut self) {
        if !self.manager.cards_in(self.deck).is_empty() && self.rounds < 80 {
            return;
        }
        let empty: Vec<PlayerId> = (0..self.hands.len())
            .filter(|&p| self.manager.cards_in(self.hands[p]).is_empty())
            .map(PlayerId)
            .collect();
        if !empty.is_empty() || self.rounds >= 80 {
            let winners = if !empty.is_empty() {
                empty
            } else {
                let best = (0..self.hands.len())
                    .min_by_key(|&p| self.manager.cards_in(self.hands[p]).len())
                    .unwrap_or(0);
                vec![PlayerId(best)]
            };
            self.status = GameStatus::Finished {
                winners,
                scores: self
                    .hands
                    .iter()
                    .map(|&h| -(self.manager.cards_in(h).len() as i64))
                    .collect(),
                reason: "Durak game complete".into(),
            };
        }
    }
}

impl CardGame for DurakGame {
    fn id(&self) -> GameId {
        GameId::Durak
    }
    fn name(&self) -> &'static str {
        "Durak"
    }
    fn category(&self) -> GameCategory {
        GameCategory::SheddingClimbing
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        if !matches!(self.status, GameStatus::InProgress) {
            return None;
        }
        if self.undefended_index().is_some() {
            Some(PlayerId(self.defender))
        } else {
            Some(PlayerId(self.attacker))
        }
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        if let Some(idx) = self.undefended_index() {
            let atk_card = self.bouts[idx].0;
            let mut acts: Vec<GameAction> = self
                .manager
                .cards_in(self.hands[self.defender])
                .iter()
                .copied()
                .filter(|&c| self.can_beat(atk_card, c))
                .map(|c| GameAction::Defend {
                    attack_index: idx,
                    card: c,
                })
                .collect();
            acts.push(GameAction::TakeTable);
            acts
        } else {
            let mut acts = Vec::new();
            let atk_hand = self.manager.cards_in(self.hands[self.attacker]);
            if self.bouts.is_empty() {
                for &c in atk_hand {
                    acts.push(GameAction::Attack(c));
                }
            } else {
                // Throw in matching rank only (up to 6 bouts)
                if self.bouts.len() < 6 && !self.manager.cards_in(self.hands[self.defender]).is_empty() {
                    let table_ranks: Vec<Rank> = self
                        .bouts
                        .iter()
                        .flat_map(|&(a, d)| std::iter::once(a).chain(d))
                        .filter_map(|id| self.manager.card(id).and_then(|c| c.kind.standard()).map(|(_, r)| r))
                        .collect();
                    for &c in atk_hand {
                        if let Some((_, r)) = self.manager.card(c).and_then(|card| card.kind.standard()) {
                            if table_ranks.contains(&r) {
                                acts.push(GameAction::Attack(c));
                            }
                        }
                    }
                }
                acts.push(GameAction::Pass); // Bito (end bout)
            }
            acts
        }
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        self.rounds += 1;
        let n = self.hands.len();
        match action {
            GameAction::Attack(cid) => {
                self.manager.move_card(cid, self.table, Some(true))?;
                self.bouts.push((cid, None));
            }
            GameAction::Defend { attack_index, card } => {
                let atk_card = self.bouts[attack_index].0;
                if !self.can_beat(atk_card, card) {
                    return Err(EngineError::InvalidAction("defense card does not beat attack".into()));
                }
                self.manager.move_card(card, self.table, Some(true))?;
                self.bouts[attack_index].1 = Some(card);
            }
            GameAction::TakeTable => {
                let all: Vec<CardId> = self.manager.cards_in(self.table).to_vec();
                self.manager.move_cards(&all, self.hands[self.defender], Some(false))?;
                self.bouts.clear();
                self.refill_hands();
                self.attacker = (self.defender + 1) % n;
                self.defender = (self.attacker + 1) % n;
            }
            GameAction::Pass => {
                // Bito: defender successfully defended
                let all: Vec<CardId> = self.manager.cards_in(self.table).to_vec();
                self.manager.move_cards(&all, self.discard, Some(false))?;
                self.bouts.clear();
                self.refill_hands();
                self.attacker = self.defender;
                self.defender = (self.attacker + 1) % n;
            }
            _ => return Err(EngineError::InvalidAction("unsupported Durak action".into())),
        }
        self.check_winner();
        Ok(vec![GameEvent::new("durak", "Bout updated")])
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Durak | Trump: {} | Deck: {} | Attacker: P{} vs Defender: P{}",
            self.trump,
            self.manager.cards_in(self.deck).len(),
            self.attacker,
            self.defender
        )
    }
}

// ============================================================================
// 3. PHASE 10 (108-card deck, 10 official objective phases)
// ============================================================================

#[derive(Debug, Clone)]
pub struct Phase10Game {
    manager: CardManager,
    stock: ContainerId,
    discard: ContainerId,
    hands: Vec<ContainerId>,
    phase_zones: Vec<ContainerId>,
    current_phase: Vec<u8>,
    completed_phase_this_round: Vec<bool>,
    skipped: Vec<bool>,
    turn: usize,
    has_drawn: bool,
    turns_taken: usize,
    status: GameStatus,
}

impl Phase10Game {
    pub fn new(num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(2, 6);
        let mut manager = CardManager::new(seed);
        let stock = manager.add_pile("Stock", Visibility::Hidden, None);
        let discard = manager.add_pile("Discard", Visibility::TopOnly, None);
        let _ = manager.spawn_phase10_deck(stock);
        let _ = manager.shuffle_container(stock);

        let mut hands = Vec::with_capacity(players);
        let mut phase_zones = Vec::with_capacity(players);
        for p in 0..players {
            let h = manager.add_hand(format!("Player {}", p), PlayerId(p), 20);
            let _ = manager.draw(stock, h, 10, Some(false));
            hands.push(h);
            phase_zones.push(manager.add_board_zone(format!("P{} Phase", p), 10, Some(PlayerId(p))));
        }
        let _ = manager.draw(stock, discard, 1, Some(true));

        Self {
            manager,
            stock,
            discard,
            hands,
            phase_zones,
            current_phase: vec![1; players],
            completed_phase_this_round: vec![false; players],
            skipped: vec![false; players],
            turn: 0,
            has_drawn: false,
            turns_taken: 0,
            status: GameStatus::InProgress,
        }
    }

    fn hand_satisfies_phase(&self, p: usize) -> bool {
        let kinds: Vec<CardKind> = self
            .manager
            .cards_in(self.hands[p])
            .iter()
            .filter_map(|&id| self.manager.card(id).map(|c| c.kind.clone()))
            .collect();
        satisfies_phase10_phase(self.current_phase[p], &kinds)
    }

    fn advance_turn(&mut self) {
        let n = self.hands.len();
        self.turn = (self.turn + 1) % n;
        if self.skipped[self.turn] {
            self.skipped[self.turn] = false;
            self.turn = (self.turn + 1) % n;
        }
    }
}

impl CardGame for Phase10Game {
    fn id(&self) -> GameId {
        GameId::Phase10
    }
    fn name(&self) -> &'static str {
        "Phase 10"
    }
    fn category(&self) -> GameCategory {
        GameCategory::SheddingClimbing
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
        if !self.has_drawn {
            if !self.manager.cards_in(self.stock).is_empty() {
                acts.push(GameAction::DrawCard);
            }
            if !self.manager.cards_in(self.discard).is_empty() {
                acts.push(GameAction::DrawFromDiscard);
            }
        } else {
            if !self.completed_phase_this_round[self.turn] && self.hand_satisfies_phase(self.turn) {
                let hand = self.manager.cards_in(self.hands[self.turn]);
                let take = hand.len().min(6);
                acts.push(GameAction::Meld(hand[..take].to_vec()));
            }
            for &cid in self.manager.cards_in(self.hands[self.turn]) {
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
        match action {
            GameAction::DrawCard => {
                let _ = self.manager.draw(self.stock, self.hands[p], 1, Some(false))?;
                self.has_drawn = true;
            }
            GameAction::DrawFromDiscard => {
                let _ = self.manager.draw(self.discard, self.hands[p], 1, Some(false))?;
                self.has_drawn = true;
            }
            GameAction::Meld(cards) => {
                self.manager.move_cards(&cards, self.phase_zones[p], Some(true))?;
                self.completed_phase_this_round[p] = true;
                self.current_phase[p] = (self.current_phase[p] + 1).min(11);
            }
            GameAction::Discard(cid) => {
                let is_skip = matches!(
                    self.manager.card(cid).map(|c| &c.kind),
                    Some(CardKind::Phase10 {
                        value: Phase10Value::Skip,
                        ..
                    })
                );
                self.manager.move_card(cid, self.discard, Some(true))?;
                if is_skip {
                    let next = (p + 1) % self.hands.len();
                    self.skipped[next] = true;
                }
                self.has_drawn = false;
                self.turns_taken += 1;

                if self.manager.cards_in(self.hands[p]).is_empty()
                    || self.current_phase[p] > 10
                    || self.manager.cards_in(self.stock).is_empty()
                    || self.turns_taken >= 80
                {
                    let max_phase = *self.current_phase.iter().max().unwrap_or(&1);
                    let winners = self
                        .current_phase
                        .iter()
                        .enumerate()
                        .filter(|&(_, &ph)| ph == max_phase)
                        .map(|(i, _)| PlayerId(i))
                        .collect();
                    self.status = GameStatus::Finished {
                        winners,
                        scores: self.current_phase.iter().map(|&ph| ph as i64).collect(),
                        reason: format!("Phase 10 round complete (highest phase {})", max_phase),
                    };
                } else {
                    self.advance_turn();
                }
            }
            _ => return Err(EngineError::InvalidAction("unsupported Phase 10 action".into())),
        }
        Ok(vec![GameEvent::new("phase10", "Turn updated")])
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Phase 10 | Phases: {:?} | Stock: {} | Turn: P{}",
            self.current_phase,
            self.manager.cards_in(self.stock).len(),
            self.turn
        )
    }
}
