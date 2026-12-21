use crate::core::{
    CardId, CardKind, CardManager, ContainerId, EngineError, ExplodingKittenKind, PlayerId, Rank,
    Suit, UnoColor, UnoValue, Visibility,
};
use crate::mechanics::{CardGame, GameAction, GameCategory, GameEvent, GameId, GameStatus};

// ============================================================================
// 1. UNO
// ============================================================================

#[derive(Debug, Clone)]
pub struct UnoGame {
    manager: CardManager,
    draw_pile: ContainerId,
    discard: ContainerId,
    hands: Vec<ContainerId>,
    active_color: UnoColor,
    direction: i32,
    turn: usize,
    pending_wild_color: bool,
    status: GameStatus,
}

impl UnoGame {
    pub fn new(num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(2, 8);
        let mut manager = CardManager::new(seed);
        let draw_pile = manager.add_pile("Draw Pile", Visibility::Hidden, None);
        let discard = manager.add_pile("Discard", Visibility::TopOnly, None);
        let _ = manager.spawn_uno_deck(draw_pile);
        let _ = manager.shuffle_container(draw_pile);

        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            let h = manager.add_hand(format!("Player {}", p), PlayerId(p), 40);
            let _ = manager.draw(draw_pile, h, 7, Some(false));
            hands.push(h);
        }
        let _ = manager.draw(draw_pile, discard, 1, Some(true));
        let active_color = manager
            .cards_in(discard)
            .last()
            .and_then(|&id| manager.card(id))
            .and_then(|c| match c.kind {
                CardKind::Uno { color, .. } if color != UnoColor::Wild => Some(color),
                _ => None,
            })
            .unwrap_or(UnoColor::Red);

        Self {
            manager,
            draw_pile,
            discard,
            hands,
            active_color,
            direction: 1,
            turn: 0,
            pending_wild_color: false,
            status: GameStatus::InProgress,
        }
    }

    fn top_value(&self) -> Option<UnoValue> {
        self.manager
            .cards_in(self.discard)
            .last()
            .and_then(|&id| self.manager.card(id))
            .and_then(|c| match c.kind {
                CardKind::Uno { value, .. } => Some(value),
                _ => None,
            })
    }

    fn can_play(&self, cid: CardId) -> bool {
        let top_val = self.top_value();
        match self.manager.card(cid).map(|c| &c.kind) {
            Some(CardKind::Uno { color, value }) => {
                *color == UnoColor::Wild
                    || *color == self.active_color
                    || Some(*value) == top_val
            }
            _ => false,
        }
    }

    fn next_player_index(&self, steps: i32) -> usize {
        let n = self.hands.len() as i32;
        ((self.turn as i32 + self.direction * steps).rem_euclid(n)) as usize
    }

    fn refill_draw_if_empty(&mut self) {
        if self.manager.cards_in(self.draw_pile).is_empty() {
            let disc = self.manager.cards_in(self.discard).to_vec();
            if disc.len() > 1 {
                let to_recycle = disc[..disc.len() - 1].to_vec();
                let _ = self.manager.move_cards(&to_recycle, self.draw_pile, Some(false));
                let _ = self.manager.shuffle_container(self.draw_pile);
            }
        }
    }
}

impl CardGame for UnoGame {
    fn id(&self) -> GameId {
        GameId::Uno
    }
    fn name(&self) -> &'static str {
        "Uno"
    }
    fn category(&self) -> GameCategory {
        GameCategory::CasualFamilyParty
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
        if self.pending_wild_color {
            return vec![
                GameAction::ChooseUnoColor(UnoColor::Red),
                GameAction::ChooseUnoColor(UnoColor::Yellow),
                GameAction::ChooseUnoColor(UnoColor::Green),
                GameAction::ChooseUnoColor(UnoColor::Blue),
            ];
        }
        let mut acts: Vec<GameAction> = self
            .manager
            .cards_in(self.hands[self.turn])
            .iter()
            .copied()
            .filter(|&cid| self.can_play(cid))
            .map(GameAction::PlayCard)
            .collect();
        acts.push(GameAction::DrawCard);
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let mut events = Vec::new();
        if self.pending_wild_color {
            if let GameAction::ChooseUnoColor(col) = action {
                self.active_color = col;
                self.pending_wild_color = false;
                self.turn = self.next_player_index(1);
                return Ok(vec![GameEvent::new("color", format!("Wild color set to {:?}", col))]);
            }
            return Err(EngineError::InvalidAction("must choose Uno color".into()));
        }

        match action {
            GameAction::DrawCard => {
                self.refill_draw_if_empty();
                let _ = self.manager.draw(self.draw_pile, self.hands[self.turn], 1, Some(false))?;
                self.turn = self.next_player_index(1);
                events.push(GameEvent::new("draw", "Player drew 1 card"));
            }
            GameAction::PlayCard(cid) => {
                if !self.can_play(cid) {
                    return Err(EngineError::InvalidAction("card does not match color or value".into()));
                }
                let (color, value) = match self.manager.card(cid).map(|c| &c.kind) {
                    Some(CardKind::Uno { color, value }) => (*color, *value),
                    _ => return Err(EngineError::CardNotFound(cid)),
                };
                self.manager.move_card(cid, self.discard, Some(true))?;
                if self.manager.cards_in(self.hands[self.turn]).is_empty() {
                    self.status = GameStatus::Finished {
                        winners: vec![PlayerId(self.turn)],
                        scores: self
                            .hands
                            .iter()
                            .map(|&h| -(self.manager.cards_in(h).len() as i64))
                            .collect(),
                        reason: format!("Player {} emptied their hand (UNO!)", self.turn),
                    };
                    return Ok(vec![GameEvent::new("win", "UNO winner!")]);
                }

                if color != UnoColor::Wild {
                    self.active_color = color;
                }
                match value {
                    UnoValue::Reverse => {
                        if self.hands.len() == 2 {
                            self.turn = self.next_player_index(2);
                        } else {
                            self.direction = -self.direction;
                            self.turn = self.next_player_index(1);
                        }
                    }
                    UnoValue::Skip => self.turn = self.next_player_index(2),
                    UnoValue::DrawTwo => {
                        let victim = self.next_player_index(1);
                        self.refill_draw_if_empty();
                        let _ = self.manager.draw(self.draw_pile, self.hands[victim], 2, Some(false));
                        self.turn = self.next_player_index(2);
                    }
                    UnoValue::Wild => self.pending_wild_color = true,
                    UnoValue::WildDrawFour => {
                        let victim = self.next_player_index(1);
                        self.refill_draw_if_empty();
                        let _ = self.manager.draw(self.draw_pile, self.hands[victim], 4, Some(false));
                        self.pending_wild_color = true;
                    }
                    UnoValue::Number(_) => self.turn = self.next_player_index(1),
                }
                events.push(GameEvent::new("play", format!("Played {:?} {:?}", color, value)));
            }
            _ => return Err(EngineError::InvalidAction("unsupported uno action".into())),
        }
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!("Uno | Color: {:?} | Turn: P{}", self.active_color, self.turn)
    }
}

// ============================================================================
// 2. CRAZY EIGHTS
// ============================================================================

#[derive(Debug, Clone)]
pub struct CrazyEightsGame {
    manager: CardManager,
    stock: ContainerId,
    discard: ContainerId,
    hands: Vec<ContainerId>,
    active_suit: Suit,
    turn: usize,
    pending_suit: bool,
    status: GameStatus,
}

impl CrazyEightsGame {
    pub fn new(num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(2, 6);
        let mut manager = CardManager::new(seed);
        let stock = manager.add_pile("Stock", Visibility::Hidden, None);
        let discard = manager.add_pile("Discard", Visibility::TopOnly, None);
        let _ = manager.spawn_standard_decks(stock, 1, 0);
        let _ = manager.shuffle_container(stock);

        let deal = if players == 2 { 7 } else { 5 };
        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            let h = manager.add_hand(format!("Player {}", p), PlayerId(p), 30);
            let _ = manager.draw(stock, h, deal, Some(false));
            hands.push(h);
        }
        let _ = manager.draw(stock, discard, 1, Some(true));
        let active_suit = manager
            .cards_in(discard)
            .last()
            .and_then(|&id| manager.card(id))
            .and_then(|c| c.kind.standard())
            .map(|(s, _)| s)
            .unwrap_or(Suit::Spades);

        Self {
            manager,
            stock,
            discard,
            hands,
            active_suit,
            turn: 0,
            pending_suit: false,
            status: GameStatus::InProgress,
        }
    }

    fn can_play(&self, cid: CardId) -> bool {
        let top_rank = self
            .manager
            .cards_in(self.discard)
            .last()
            .and_then(|&id| self.manager.card(id))
            .and_then(|c| c.kind.standard())
            .map(|(_, r)| r);
        match self.manager.card(cid).and_then(|c| c.kind.standard()) {
            Some((s, r)) => r == Rank::Eight || s == self.active_suit || Some(r) == top_rank,
            None => false,
        }
    }
}

impl CardGame for CrazyEightsGame {
    fn id(&self) -> GameId {
        GameId::CrazyEights
    }
    fn name(&self) -> &'static str {
        "Crazy Eights"
    }
    fn category(&self) -> GameCategory {
        GameCategory::CasualFamilyParty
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
        if self.pending_suit {
            return Suit::ALL.into_iter().map(GameAction::ChooseSuit).collect();
        }
        let mut acts: Vec<GameAction> = self
            .manager
            .cards_in(self.hands[self.turn])
            .iter()
            .copied()
            .filter(|&c| self.can_play(c))
            .map(GameAction::PlayCard)
            .collect();
        acts.push(GameAction::DrawCard);
        acts
    }
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        if self.pending_suit {
            if let GameAction::ChooseSuit(s) = action {
                self.active_suit = s;
                self.pending_suit = false;
                self.turn = (self.turn + 1) % self.hands.len();
                return Ok(vec![GameEvent::new("suit", format!("Suit changed to {}", s))]);
            }
            return Err(EngineError::InvalidAction("expected ChooseSuit".into()));
        }
        match action {
            GameAction::DrawCard => {
                if self.manager.cards_in(self.stock).is_empty() {
                    let disc = self.manager.cards_in(self.discard).to_vec();
                    if disc.len() > 1 {
                        let _ = self
                            .manager
                            .move_cards(&disc[..disc.len() - 1], self.stock, Some(false));
                        let _ = self.manager.shuffle_container(self.stock);
                    }
                }
                let _ = self.manager.draw(self.stock, self.hands[self.turn], 1, Some(false))?;
                self.turn = (self.turn + 1) % self.hands.len();
            }
            GameAction::PlayCard(cid) => {
                if !self.can_play(cid) {
                    return Err(EngineError::InvalidAction("illegal Crazy Eights play".into()));
                }
                let (s, r) = self.manager.card(cid).and_then(|c| c.kind.standard()).unwrap();
                self.manager.move_card(cid, self.discard, Some(true))?;
                if self.manager.cards_in(self.hands[self.turn]).is_empty() {
                    self.status = GameStatus::Finished {
                        winners: vec![PlayerId(self.turn)],
                        scores: self.hands.iter().map(|&h| -(self.manager.cards_in(h).len() as i64)).collect(),
                        reason: format!("Player {} wins Crazy Eights!", self.turn),
                    };
                } else if r == Rank::Eight {
                    self.pending_suit = true;
                } else {
                    self.active_suit = s;
                    self.turn = (self.turn + 1) % self.hands.len();
                }
            }
            _ => return Err(EngineError::InvalidAction("unsupported Crazy Eights action".into())),
        }
        Ok(vec![GameEvent::new("crazy_eights", "Turn resolved")])
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!("Crazy Eights | Active Suit: {} | Turn: P{}", self.active_suit, self.turn)
    }
}

// ============================================================================
// 3. GO FISH
// ============================================================================

#[derive(Debug, Clone)]
pub struct GoFishGame {
    manager: CardManager,
    ocean: ContainerId,
    hands: Vec<ContainerId>,
    books_pile: ContainerId,
    books_count: Vec<u8>,
    turn: usize,
    status: GameStatus,
}

impl GoFishGame {
    pub fn new(num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(2, 6);
        let mut manager = CardManager::new(seed);
        let ocean = manager.add_pile("Ocean", Visibility::Hidden, None);
        let books_pile = manager.add_pile("Books", Visibility::Public, None);
        let _ = manager.spawn_standard_decks(ocean, 1, 0);
        let _ = manager.shuffle_container(ocean);

        let deal = if players <= 3 { 7 } else { 5 };
        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            let h = manager.add_hand(format!("Player {}", p), PlayerId(p), 52);
            let _ = manager.draw(ocean, h, deal, Some(false));
            hands.push(h);
        }

        let mut g = Self {
            manager,
            ocean,
            hands,
            books_pile,
            books_count: vec![0; players],
            turn: 0,
            status: GameStatus::InProgress,
        };
        for p in 0..players {
            g.collect_books(p);
        }
        g
    }

    fn collect_books(&mut self, p: usize) {
        for rank in Rank::ALL {
            let matching: Vec<CardId> = self
                .manager
                .cards_in(self.hands[p])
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
            if matching.len() == 4 {
                let _ = self.manager.move_cards(&matching, self.books_pile, Some(true));
                self.books_count[p] += 1;
            }
        }
    }

    fn check_game_over(&mut self) {
        let total_books: u8 = self.books_count.iter().sum();
        let all_empty = self.hands.iter().all(|&h| self.manager.cards_in(h).is_empty())
            && self.manager.cards_in(self.ocean).is_empty();
        if total_books == 13 || all_empty {
            let max_b = *self.books_count.iter().max().unwrap_or(&0);
            let winners = self
                .books_count
                .iter()
                .enumerate()
                .filter(|&(_, &b)| b == max_b)
                .map(|(i, _)| PlayerId(i))
                .collect();
            self.status = GameStatus::Finished {
                winners,
                scores: self.books_count.iter().map(|&b| b as i64).collect(),
                reason: format!("Go Fish finished (most books: {})", max_b),
            };
        }
    }
}

impl CardGame for GoFishGame {
    fn id(&self) -> GameId {
        GameId::GoFish
    }
    fn name(&self) -> &'static str {
        "Go Fish"
    }
    fn category(&self) -> GameCategory {
        GameCategory::CasualFamilyParty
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
        let mut ranks: Vec<Rank> = self
            .manager
            .cards_in(self.hands[self.turn])
            .iter()
            .filter_map(|&id| self.manager.card(id).and_then(|c| c.kind.standard()).map(|(_, r)| r))
            .collect();
        ranks.sort();
        ranks.dedup();
        if ranks.is_empty() {
            return vec![GameAction::DrawCard];
        }
        let mut acts = Vec::new();
        for other in 0..self.hands.len() {
            if other != self.turn {
                for &r in &ranks {
                    acts.push(GameAction::AskRank {
                        target: PlayerId(other),
                        rank: r,
                    });
                }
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
                let _ = self.manager.draw(self.ocean, self.hands[p], 1, Some(false))?;
                self.collect_books(p);
                self.turn = (p + 1) % self.hands.len();
            }
            GameAction::AskRank { target, rank } => {
                let matching: Vec<CardId> = self
                    .manager
                    .cards_in(self.hands[target.0])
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
                if !matching.is_empty() {
                    self.manager.move_cards(&matching, self.hands[p], Some(false))?;
                    self.collect_books(p);
                    events.push(GameEvent::new("catch", format!("Got {} {}s!", matching.len(), rank)));
                } else {
                    let _ = self.manager.draw(self.ocean, self.hands[p], 1, Some(false));
                    self.collect_books(p);
                    self.turn = (p + 1) % self.hands.len();
                    events.push(GameEvent::new("go_fish", "Go Fish!"));
                }
            }
            _ => return Err(EngineError::InvalidAction("unsupported Go Fish action".into())),
        }
        self.check_game_over();
        Ok(events)
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Go Fish | Ocean: {} | Books: {:?}",
            self.manager.cards_in(self.ocean).len(),
            self.books_count
        )
    }
}

// ============================================================================
// 4. SLAPJACK & EGYPTIAN RAT SCREW (Reflex Games)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReflexVariant {
    Slapjack,
    EgyptianRatScrew,
}

#[derive(Debug, Clone)]
pub struct ReflexGame {
    variant: ReflexVariant,
    manager: CardManager,
    center: ContainerId,
    piles: Vec<ContainerId>,
    turn: usize,
    face_card_chances: Option<(usize, u8)>, // (challenger, remaining_chances)
    rounds: usize,
    status: GameStatus,
}

impl ReflexGame {
    pub fn new(variant: ReflexVariant, num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(2, 4);
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let center = manager.add_pile("Center Pile", Visibility::TopOnly, None);
        let _ = manager.spawn_standard_decks(deck, 1, 0);
        let _ = manager.shuffle_container(deck);

        let mut piles = Vec::with_capacity(players);
        for p in 0..players {
            piles.push(manager.add_pile(format!("P{} Deck", p), Visibility::Hidden, Some(PlayerId(p))));
        }
        let mut idx = 0;
        while !manager.cards_in(deck).is_empty() {
            let _ = manager.draw(deck, piles[idx % players], 1, Some(false));
            idx += 1;
        }

        Self {
            variant,
            manager,
            center,
            piles,
            turn: 0,
            face_card_chances: None,
            rounds: 0,
            status: GameStatus::InProgress,
        }
    }

    fn is_slappable(&self) -> bool {
        let c = self.manager.cards_in(self.center);
        let rank_at = |i: usize| {
            self.manager
                .card(c[i])
                .and_then(|card| card.kind.standard())
                .map(|(_, r)| r)
        };
        match self.variant {
            ReflexVariant::Slapjack => !c.is_empty() && rank_at(c.len() - 1) == Some(Rank::Jack),
            ReflexVariant::EgyptianRatScrew => {
                let n = c.len();
                let double = n >= 2 && rank_at(n - 1) == rank_at(n - 2);
                let sandwich = n >= 3 && rank_at(n - 1) == rank_at(n - 3);
                double || sandwich
            }
        }
    }

    fn check_winner(&mut self) {
        let alive: Vec<usize> = (0..self.piles.len())
            .filter(|&p| !self.manager.cards_in(self.piles[p]).is_empty())
            .collect();
        if alive.len() == 1 || self.rounds >= 120 {
            let scores: Vec<i64> = self
                .piles
                .iter()
                .map(|&pid| self.manager.cards_in(pid).len() as i64)
                .collect();
            let max_c = *scores.iter().max().unwrap_or(&0);
            let winners = scores
                .iter()
                .enumerate()
                .filter(|&(_, &s)| s == max_c)
                .map(|(i, _)| PlayerId(i))
                .collect();
            self.status = GameStatus::Finished {
                winners,
                scores,
                reason: format!("{} concluded", self.name()),
            };
        }
    }
}

impl CardGame for ReflexGame {
    fn id(&self) -> GameId {
        match self.variant {
            ReflexVariant::Slapjack => GameId::Slapjack,
            ReflexVariant::EgyptianRatScrew => GameId::EgyptianRatScrew,
        }
    }
    fn name(&self) -> &'static str {
        match self.variant {
            ReflexVariant::Slapjack => "Slapjack",
            ReflexVariant::EgyptianRatScrew => "Egyptian Rat Screw",
        }
    }
    fn category(&self) -> GameCategory {
        GameCategory::CasualFamilyParty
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
        if self.is_slappable() {
            acts.push(GameAction::Slap(PlayerId(self.turn)));
        }
        acts.push(GameAction::DrawCard);
        acts
    }
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let n = self.piles.len();
        self.rounds += 1;
        match action {
            GameAction::Slap(pid) => {
                if self.is_slappable() {
                    let all: Vec<CardId> = self.manager.cards_in(self.center).to_vec();
                    self.manager.move_cards(&all, self.piles[pid.0], Some(false))?;
                    self.face_card_chances = None;
                    self.turn = pid.0;
                } else {
                    // Burn 1 card penalty for bad slap
                    let _ = self.manager.draw(self.piles[pid.0], self.center, 1, Some(true));
                }
            }
            GameAction::DrawCard => {
                let drawn = self.manager.draw(self.piles[self.turn], self.center, 1, Some(true))?;
                if let Some(&cid) = drawn.first() {
                    if self.variant == ReflexVariant::EgyptianRatScrew {
                        let rank = self.manager.card(cid).and_then(|c| c.kind.standard()).map(|(_, r)| r);
                        let chances = match rank {
                            Some(Rank::Ace) => Some(4),
                            Some(Rank::King) => Some(3),
                            Some(Rank::Queen) => Some(2),
                            Some(Rank::Jack) => Some(1),
                            _ => None,
                        };
                        if let Some(ch) = chances {
                            self.face_card_chances = Some((self.turn, ch));
                            self.turn = (self.turn + 1) % n;
                        } else if let Some((challenger, rem)) = self.face_card_chances {
                            if rem <= 1 {
                                let all: Vec<CardId> = self.manager.cards_in(self.center).to_vec();
                                self.manager.move_cards(&all, self.piles[challenger], Some(false))?;
                                self.face_card_chances = None;
                                self.turn = challenger;
                            } else {
                                self.face_card_chances = Some((challenger, rem - 1));
                            }
                        } else {
                            self.turn = (self.turn + 1) % n;
                        }
                    } else {
                        self.turn = (self.turn + 1) % n;
                    }
                } else {
                    self.turn = (self.turn + 1) % n;
                }
            }
            _ => return Err(EngineError::InvalidAction("unsupported reflex action".into())),
        }
        self.check_winner();
        Ok(vec![GameEvent::new("reflex", "Pile updated")])
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "{} | Center: {} cards | Turn: P{}",
            self.name(),
            self.manager.cards_in(self.center).len(),
            self.turn
        )
    }
}

// ============================================================================
// 5. WAR
// ============================================================================

#[derive(Debug, Clone)]
pub struct WarGame {
    manager: CardManager,
    piles: [ContainerId; 2],
    battlefield: ContainerId,
    rounds: usize,
    status: GameStatus,
}

impl WarGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let battlefield = manager.add_board_zone("Battlefield", 2, None);
        let p0 = manager.add_pile("P0 Deck", Visibility::Hidden, Some(PlayerId(0)));
        let p1 = manager.add_pile("P1 Deck", Visibility::Hidden, Some(PlayerId(1)));
        let _ = manager.spawn_standard_decks(deck, 1, 0);
        let _ = manager.shuffle_container(deck);
        let _ = manager.draw(deck, p0, 26, Some(false));
        let _ = manager.draw(deck, p1, 26, Some(false));
        Self {
            manager,
            piles: [p0, p1],
            battlefield,
            rounds: 0,
            status: GameStatus::InProgress,
        }
    }
}

impl CardGame for WarGame {
    fn id(&self) -> GameId {
        GameId::War
    }
    fn name(&self) -> &'static str {
        "War"
    }
    fn category(&self) -> GameCategory {
        GameCategory::CasualFamilyParty
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(0))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if matches!(self.status, GameStatus::InProgress) {
            vec![GameAction::DrawCard]
        } else {
            vec![]
        }
    }
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        if action != GameAction::DrawCard {
            return Err(EngineError::InvalidAction("expected DrawCard".into()));
        }
        self.rounds += 1;
        let mut winner = None;
        for _war_depth in 0..5 {
            let c0 = self.manager.draw(self.piles[0], self.battlefield, 1, Some(true))?;
            let c1 = self.manager.draw(self.piles[1], self.battlefield, 1, Some(true))?;
            if c0.is_empty() || c1.is_empty() {
                winner = Some(if c0.is_empty() { 1 } else { 0 });
                break;
            }
            let r0 = self.manager.card(c0[0]).and_then(|c| c.kind.standard()).map(|(_, r)| r);
            let r1 = self.manager.card(c1[0]).and_then(|c| c.kind.standard()).map(|(_, r)| r);
            if r0 > r1 {
                winner = Some(0);
                break;
            } else if r1 > r0 {
                winner = Some(1);
                break;
            } else {
                // WAR! 3 face-down cards each
                let _ = self.manager.draw(self.piles[0], self.battlefield, 3, Some(false));
                let _ = self.manager.draw(self.piles[1], self.battlefield, 3, Some(false));
            }
        }
        let w = winner.unwrap_or(0);
        let spoils: Vec<CardId> = self.manager.cards_in(self.battlefield).to_vec();
        self.manager.move_cards(&spoils, self.piles[w], Some(false))?;

        let c0 = self.manager.cards_in(self.piles[0]).len() as i64;
        let c1 = self.manager.cards_in(self.piles[1]).len() as i64;
        if c0 == 0 || c1 == 0 || self.rounds >= 200 {
            let win_p = if c0 >= c1 { PlayerId(0) } else { PlayerId(1) };
            self.status = GameStatus::Finished {
                winners: vec![win_p],
                scores: vec![c0, c1],
                reason: format!("War ended after {} rounds ({} vs {})", self.rounds, c0, c1),
            };
        }
        Ok(vec![GameEvent::new("war_round", format!("P{} won the battle", w))])
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "War | P0: {} | P1: {} | Round {}",
            self.manager.cards_in(self.piles[0]).len(),
            self.manager.cards_in(self.piles[1]).len(),
            self.rounds
        )
    }
}

// ============================================================================
// 6. CHEAT (I Doubt It / Bullshit)
// ============================================================================

#[derive(Debug, Clone)]
pub struct CheatGame {
    manager: CardManager,
    pile: ContainerId,
    hands: Vec<ContainerId>,
    turn: usize,
    expected_rank_idx: usize,
    last_play: Option<(usize, Rank, Vec<CardId>)>,
    rounds: usize,
    status: GameStatus,
}

impl CheatGame {
    pub fn new(num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(3, 6);
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let pile = manager.add_pile("Center Pile", Visibility::Hidden, None);
        let _ = manager.spawn_standard_decks(deck, 1, 0);
        let _ = manager.shuffle_container(deck);

        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            hands.push(manager.add_hand(format!("Player {}", p), PlayerId(p), 52));
        }
        let mut i = 0;
        while !manager.cards_in(deck).is_empty() {
            let _ = manager.draw(deck, hands[i % players], 1, Some(false));
            i += 1;
        }
        Self {
            manager,
            pile,
            hands,
            turn: 0,
            expected_rank_idx: 0,
            last_play: None,
            rounds: 0,
            status: GameStatus::InProgress,
        }
    }
}

impl CardGame for CheatGame {
    fn id(&self) -> GameId {
        GameId::Cheat
    }
    fn name(&self) -> &'static str {
        "Cheat (I Doubt It / Bullshit)"
    }
    fn category(&self) -> GameCategory {
        GameCategory::CasualFamilyParty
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
        let rank = Rank::ALL[self.expected_rank_idx % 13];
        if let Some(&first_card) = self.manager.cards_in(self.hands[self.turn]).first() {
            acts.push(GameAction::PlayClaim {
                cards: vec![first_card],
                claimed_rank: rank,
            });
        }
        if self.last_play.is_some() {
            acts.push(GameAction::CallBluff(PlayerId(self.turn)));
        }
        acts
    }
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        self.rounds += 1;
        match action {
            GameAction::PlayClaim {
                cards,
                claimed_rank,
            } => {
                if cards.is_empty() {
                    return Err(EngineError::InvalidAction("must play at least 1 card".into()));
                }
                self.manager.move_cards(&cards, self.pile, Some(false))?;
                let actor = self.turn;
                self.last_play = Some((actor, claimed_rank, cards));
                if self.manager.cards_in(self.hands[actor]).is_empty() {
                    self.status = GameStatus::Finished {
                        winners: vec![PlayerId(actor)],
                        scores: self.hands.iter().map(|&h| -(self.manager.cards_in(h).len() as i64)).collect(),
                        reason: format!("Player {} shed all cards!", actor),
                    };
                } else {
                    self.expected_rank_idx = (self.expected_rank_idx + 1) % 13;
                    self.turn = (self.turn + 1) % self.hands.len();
                }
            }
            GameAction::CallBluff(caller) => {
                let (suspect, claimed, played) = self
                    .last_play
                    .take()
                    .ok_or_else(|| EngineError::InvalidAction("no play to challenge".into()))?;
                let was_truth = played.iter().all(|&cid| {
                    self.manager
                        .card(cid)
                        .and_then(|c| c.kind.standard())
                        .map(|(_, r)| r == claimed)
                        .unwrap_or(false)
                });
                let loser = if was_truth { caller.0 } else { suspect };
                let pile_cards: Vec<CardId> = self.manager.cards_in(self.pile).to_vec();
                self.manager.move_cards(&pile_cards, self.hands[loser], Some(false))?;
            }
            _ => return Err(EngineError::InvalidAction("unsupported Cheat action".into())),
        }
        if matches!(self.status, GameStatus::InProgress) && self.rounds >= 100 {
            let best = (0..self.hands.len())
                .min_by_key(|&p| self.manager.cards_in(self.hands[p]).len())
                .unwrap_or(0);
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(best)],
                scores: self.hands.iter().map(|&h| -(self.manager.cards_in(h).len() as i64)).collect(),
                reason: "Cheat round cap reached".into(),
            };
        }
        Ok(vec![GameEvent::new("cheat", "Action resolved")])
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Cheat | Expected Rank: {} | Center Pile: {}",
            Rank::ALL[self.expected_rank_idx % 13],
            self.manager.cards_in(self.pile).len()
        )
    }
}

// ============================================================================
// 7. EXPLODING KITTENS
// ============================================================================

#[derive(Debug, Clone)]
pub struct ExplodingKittensGame {
    manager: CardManager,
    draw_pile: ContainerId,
    discard: ContainerId,
    hands: Vec<ContainerId>,
    alive: Vec<bool>,
    turn: usize,
    turns_remaining: u8,
    pending_reinsert: Option<CardId>,
    status: GameStatus,
}

impl ExplodingKittensGame {
    pub fn new(num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(2, 5);
        let mut manager = CardManager::new(seed);
        let draw_pile = manager.add_pile("Draw Pile", Visibility::Hidden, None);
        let discard = manager.add_pile("Discard", Visibility::TopOnly, None);
        let _ = manager.spawn_exploding_kittens_base(draw_pile);
        let _ = manager.shuffle_container(draw_pile);

        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            let h = manager.add_hand(format!("Player {}", p), PlayerId(p), 20);
            let _ = manager.draw(draw_pile, h, 4, Some(false));
            // Every player starts with 1 Defuse
            let _ = manager.create_card(
                format!("Defuse_P{}", p),
                CardKind::ExplodingKittens(ExplodingKittenKind::Defuse),
                h,
                Some(false),
            );
            hands.push(h);
        }
        // Insert (players - 1) Exploding Kittens into deck and shuffle
        for k in 0..(players - 1) {
            let _ = manager.create_card(
                format!("ExplodingKitten_{}", k),
                CardKind::ExplodingKittens(ExplodingKittenKind::ExplodingKitten),
                draw_pile,
                Some(false),
            );
        }
        let _ = manager.shuffle_container(draw_pile);

        Self {
            manager,
            draw_pile,
            discard,
            hands,
            alive: vec![true; players],
            turn: 0,
            turns_remaining: 1,
            pending_reinsert: None,
            status: GameStatus::InProgress,
        }
    }

    fn advance_to_next_alive(&mut self) {
        let n = self.hands.len();
        for offset in 1..=n {
            let next = (self.turn + offset) % n;
            if self.alive[next] {
                self.turn = next;
                return;
            }
        }
    }

    fn check_survivor(&mut self) {
        let survivors: Vec<usize> = self
            .alive
            .iter()
            .enumerate()
            .filter(|&(_, &a)| a)
            .map(|(i, _)| i)
            .collect();
        if survivors.len() == 1 {
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(survivors[0])],
                scores: self.alive.iter().map(|&a| if a { 1 } else { 0 }).collect(),
                reason: format!("Player {} is the last survivor!", survivors[0]),
            };
        }
    }
}

impl CardGame for ExplodingKittensGame {
    fn id(&self) -> GameId {
        GameId::ExplodingKittens
    }
    fn name(&self) -> &'static str {
        "Exploding Kittens"
    }
    fn category(&self) -> GameCategory {
        GameCategory::CasualFamilyParty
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
        if self.pending_reinsert.is_some() {
            return vec![GameAction::ReinsertKitten(0)];
        }
        let mut acts = vec![GameAction::DrawCard];
        for &cid in self.manager.cards_in(self.hands[self.turn]) {
            if let Some(CardKind::ExplodingKittens(k)) = self.manager.card(cid).map(|c| &c.kind) {
                if matches!(
                    k,
                    ExplodingKittenKind::Skip
                        | ExplodingKittenKind::Attack
                        | ExplodingKittenKind::Shuffle
                        | ExplodingKittenKind::SeeTheFuture
                ) {
                    acts.push(GameAction::PlayCard(cid));
                }
            }
        }
        acts
    }
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let mut events = Vec::new();
        if let Some(kitten_id) = self.pending_reinsert {
            if let GameAction::ReinsertKitten(pos) = action {
                self.manager.move_card(kitten_id, self.draw_pile, Some(false))?;
                if let Some(c) = self.manager.container_mut(self.draw_pile) {
                    if let Some(last) = c.cards.pop() {
                        let idx = pos.min(c.cards.len());
                        c.cards.insert(idx, last);
                    }
                }
                self.pending_reinsert = None;
                self.turns_remaining = self.turns_remaining.saturating_sub(1);
                if self.turns_remaining == 0 {
                    self.turns_remaining = 1;
                    self.advance_to_next_alive();
                }
                return Ok(vec![GameEvent::new("reinsert", "Kitten reinserted into deck")]);
            }
            return Err(EngineError::InvalidAction("must reinsert defused kitten".into()));
        }

        match action {
            GameAction::PlayCard(cid) => {
                let kind = match self.manager.card(cid).map(|c| &c.kind) {
                    Some(CardKind::ExplodingKittens(k)) => *k,
                    _ => return Err(EngineError::CardNotFound(cid)),
                };
                self.manager.move_card(cid, self.discard, Some(true))?;
                match kind {
                    ExplodingKittenKind::Skip => {
                        self.turns_remaining = self.turns_remaining.saturating_sub(1);
                        if self.turns_remaining == 0 {
                            self.turns_remaining = 1;
                            self.advance_to_next_alive();
                        }
                    }
                    ExplodingKittenKind::Attack => {
                        self.advance_to_next_alive();
                        self.turns_remaining = 2;
                    }
                    ExplodingKittenKind::Shuffle => {
                        self.manager.shuffle_container(self.draw_pile)?;
                    }
                    ExplodingKittenKind::SeeTheFuture => {
                        events.push(GameEvent::new("peek", "Peeked at top 3 cards"));
                    }
                    _ => {}
                }
            }
            GameAction::DrawCard => {
                let drawn = self.manager.draw(self.draw_pile, self.hands[self.turn], 1, Some(false))?;
                if let Some(&cid) = drawn.first() {
                    if matches!(
                        self.manager.card(cid).map(|c| &c.kind),
                        Some(CardKind::ExplodingKittens(ExplodingKittenKind::ExplodingKitten))
                    ) {
                        // Look for Defuse in hand
                        let defuse = self
                            .manager
                            .cards_in(self.hands[self.turn])
                            .iter()
                            .copied()
                            .find(|&id| {
                                matches!(
                                    self.manager.card(id).map(|c| &c.kind),
                                    Some(CardKind::ExplodingKittens(ExplodingKittenKind::Defuse))
                                )
                            });
                        if let Some(def_id) = defuse {
                            self.manager.move_card(def_id, self.discard, Some(true))?;
                            self.pending_reinsert = Some(cid);
                            events.push(GameEvent::new("defuse", "Exploding Kitten DEFUSED!"));
                            return Ok(events);
                        } else {
                            self.alive[self.turn] = false;
                            self.manager.move_card(cid, self.discard, Some(true))?;
                            events.push(GameEvent::new(
                                "explode",
                                format!("Player {} EXPLODED!", self.turn),
                            ));
                            self.turns_remaining = 1;
                            self.advance_to_next_alive();
                            self.check_survivor();
                            return Ok(events);
                        }
                    }
                }
                self.turns_remaining = self.turns_remaining.saturating_sub(1);
                if self.turns_remaining == 0 {
                    self.turns_remaining = 1;
                    self.advance_to_next_alive();
                }
            }
            _ => return Err(EngineError::InvalidAction("unsupported Exploding Kittens action".into())),
        }
        Ok(events)
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        let alive_n = self.alive.iter().filter(|&&a| a).count();
        format!(
            "Exploding Kittens | Survivors: {} | Deck: {} | Turn: P{}",
            alive_n,
            self.manager.cards_in(self.draw_pile).len(),
            self.turn
        )
    }
}

// ============================================================================
// 8. CARDS AGAINST HUMANITY
// ============================================================================

#[derive(Debug, Clone)]
pub struct CardsAgainstHumanityGame {
    manager: CardManager,
    black_deck: ContainerId,
    white_deck: ContainerId,
    hands: Vec<ContainerId>,
    czar: usize,
    active_prompt: Option<CardId>,
    submissions: Vec<(PlayerId, Vec<CardId>)>,
    scores: Vec<i64>,
    target_points: i64,
    status: GameStatus,
}

impl CardsAgainstHumanityGame {
    pub fn new(num_players: usize, target_points: i64, seed: u64) -> Self {
        let players = num_players.clamp(3, 8);
        let mut manager = CardManager::new(seed);
        let black_deck = manager.add_pile("Black Deck", Visibility::Hidden, None);
        let white_deck = manager.add_pile("White Deck", Visibility::Hidden, None);
        let _ = manager.spawn_cah_decks(black_deck, white_deck);
        let _ = manager.shuffle_container(black_deck);
        let _ = manager.shuffle_container(white_deck);

        let mut hands = Vec::with_capacity(players);
        for p in 0..players {
            let h = manager.add_hand(format!("Player {}", p), PlayerId(p), 10);
            let _ = manager.draw(white_deck, h, 5, Some(false));
            hands.push(h);
        }
        let prompt = manager.cards_in(black_deck).last().copied();
        Self {
            manager,
            black_deck,
            white_deck,
            hands,
            czar: 0,
            active_prompt: prompt,
            submissions: Vec::new(),
            scores: vec![0; players],
            target_points: target_points.max(1),
            status: GameStatus::InProgress,
        }
    }

    fn blanks_needed(&self) -> usize {
        self.active_prompt
            .and_then(|id| self.manager.card(id))
            .and_then(|c| match c.kind {
                CardKind::PromptResponse { blanks, .. } => Some(blanks.max(1) as usize),
                _ => None,
            })
            .unwrap_or(1)
    }

    fn next_submitter(&self) -> Option<usize> {
        (0..self.hands.len()).find(|&p| {
            p != self.czar && !self.submissions.iter().any(|(sp, _)| sp.0 == p)
        })
    }
}

impl CardGame for CardsAgainstHumanityGame {
    fn id(&self) -> GameId {
        GameId::CardsAgainstHumanity
    }
    fn name(&self) -> &'static str {
        "Cards Against Humanity"
    }
    fn category(&self) -> GameCategory {
        GameCategory::CasualFamilyParty
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        if !matches!(self.status, GameStatus::InProgress) {
            return None;
        }
        Some(PlayerId(self.next_submitter().unwrap_or(self.czar)))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        if let Some(p) = self.next_submitter() {
            let need = self.blanks_needed();
            let hand = self.manager.cards_in(self.hands[p]);
            if hand.len() >= need {
                vec![GameAction::SubmitPromptCards(hand[..need].to_vec())]
            } else {
                vec![]
            }
        } else {
            (0..self.submissions.len()).map(GameAction::PickWinner).collect()
        }
    }
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        match action {
            GameAction::SubmitPromptCards(cards) => {
                let p = self
                    .next_submitter()
                    .ok_or_else(|| EngineError::InvalidAction("all players already submitted".into()))?;
                self.submissions.push((PlayerId(p), cards));
                Ok(vec![GameEvent::new("submit", format!("Player {} submitted response", p))])
            }
            GameAction::PickWinner(idx) => {
                let (winner, _) = self
                    .submissions
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| EngineError::InvalidAction("invalid submission index".into()))?;
                self.scores[winner.0] += 1;
                self.submissions.clear();

                // Refill hands and rotate Czar
                for p in 0..self.hands.len() {
                    let cur = self.manager.cards_in(self.hands[p]).len();
                    if cur < 5 {
                        let _ = self.manager.draw(self.white_deck, self.hands[p], 5 - cur, Some(false));
                    }
                }
                if self.scores[winner.0] >= self.target_points {
                    self.status = GameStatus::Finished {
                        winners: vec![winner],
                        scores: self.scores.clone(),
                        reason: format!("Player {} reached {} Awesome Points!", winner.0, self.target_points),
                    };
                } else {
                    self.czar = (self.czar + 1) % self.hands.len();
                    if let Some(c) = self.manager.container_mut(self.black_deck) {
                        c.cards.pop();
                    }
                    self.active_prompt = self.manager.cards_in(self.black_deck).last().copied();
                }
                Ok(vec![GameEvent::new("czar_pick", format!("Player {} won the round!", winner.0))])
            }
            _ => Err(EngineError::InvalidAction("unsupported CAH action".into())),
        }
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!("Cards Against Humanity | Czar: P{} | Scores: {:?}", self.czar, self.scores)
    }
}
