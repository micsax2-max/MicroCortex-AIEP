use crate::core::{CardId, CardManager, ContainerId, EngineError, PlayerId, Rank, Suit, Visibility};
use crate::mechanics::{CardGame, GameAction, GameCategory, GameEvent, GameId, GameStatus};

// ============================================================================
// 1. KLONDIKE SOLITAIRE
// ============================================================================

#[derive(Debug, Clone)]
pub struct KlondikeGame {
    manager: CardManager,
    stock: ContainerId,
    waste: ContainerId,
    foundations: [ContainerId; 4],
    tableaus: [ContainerId; 7],
    moves: usize,
    status: GameStatus,
}

impl KlondikeGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let stock = manager.add_pile("Stock", Visibility::Hidden, None);
        let waste = manager.add_pile("Waste", Visibility::TopOnly, None);
        let mut foundations = [ContainerId(0); 4];
        for i in 0..4 {
            foundations[i] = manager.add_pile(format!("Foundation {}", i + 1), Visibility::Public, None);
        }
        let mut tableaus = [ContainerId(0); 7];
        for i in 0..7 {
            tableaus[i] = manager.add_tableau(format!("Tableau {}", i + 1), 28.0);
        }

        let _ = manager.spawn_standard_decks(stock, 1, 0);
        let _ = manager.shuffle_container(stock);

        for col in 0..7 {
            for row in 0..=col {
                let face_up = row == col;
                let _ = manager.draw(stock, tableaus[col], 1, Some(face_up));
            }
        }

        Self {
            manager,
            stock,
            waste,
            foundations,
            tableaus,
            moves: 0,
            status: GameStatus::InProgress,
        }
    }

    fn can_place_on_foundation(&self, card_id: CardId, f_idx: usize) -> bool {
        let (suit, rank) = match self.manager.card(card_id).and_then(|c| c.kind.standard()) {
            Some(sr) => sr,
            None => return false,
        };
        let pile = self.manager.cards_in(self.foundations[f_idx]);
        match pile.last() {
            None => rank == Rank::Ace,
            Some(&top_id) => {
                if let Some((ts, tr)) = self.manager.card(top_id).and_then(|c| c.kind.standard()) {
                    ts == suit && rank.value_ace_low() == tr.value_ace_low() + 1
                } else {
                    false
                }
            }
        }
    }

    fn can_place_on_tableau(&self, card_id: CardId, col: usize) -> bool {
        let (suit, rank) = match self.manager.card(card_id).and_then(|c| c.kind.standard()) {
            Some(sr) => sr,
            None => return false,
        };
        let pile = self.manager.cards_in(self.tableaus[col]);
        match pile.last() {
            None => rank == Rank::King,
            Some(&top_id) => {
                if let Some((ts, tr)) = self.manager.card(top_id).and_then(|c| c.kind.standard()) {
                    suit.color() != ts.color() && rank.value_ace_low() + 1 == tr.value_ace_low()
                } else {
                    false
                }
            }
        }
    }

    fn reveal_top_cards(&mut self) {
        for &col in &self.tableaus {
            if let Some(&top) = self.manager.cards_in(col).last() {
                if let Some(c) = self.manager.card_mut(top) {
                    c.face_up = true;
                }
            }
        }
    }

    fn check_win(&mut self) {
        let total: usize = self
            .foundations
            .iter()
            .map(|&f| self.manager.cards_in(f).len())
            .sum();
        if total == 52 {
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(0)],
                scores: vec![total as i64],
                reason: format!("Klondike solved in {} moves!", self.moves),
            };
        }
    }
}

impl CardGame for KlondikeGame {
    fn id(&self) -> GameId {
        GameId::Klondike
    }
    fn name(&self) -> &'static str {
        "Klondike Solitaire"
    }
    fn category(&self) -> GameCategory {
        GameCategory::Solitaire
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(0))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        let mut acts = Vec::new();
        // Foundation moves from waste or tableau tops
        if let Some(&w) = self.manager.cards_in(self.waste).last() {
            if (0..4).any(|f| self.can_place_on_foundation(w, f)) {
                acts.push(GameAction::MoveToFoundation(w));
            }
        }
        for col in 0..7 {
            if let Some(&top) = self.manager.cards_in(self.tableaus[col]).last() {
                if (0..4).any(|f| self.can_place_on_foundation(top, f)) {
                    acts.push(GameAction::MoveToFoundation(top));
                }
            }
        }
        // Tableau to tableau moves (top face-up run)
        for from in 0..7 {
            let cards = self.manager.cards_in(self.tableaus[from]);
            for (idx, &cid) in cards.iter().enumerate() {
                if self.manager.card(cid).map_or(false, |c| c.face_up) {
                    for to in 0..7 {
                        if from != to && self.can_place_on_tableau(cid, to) {
                            acts.push(GameAction::MoveTableau {
                                from_col: from,
                                card_index: idx,
                                to_col: to,
                            });
                        }
                    }
                }
            }
        }
        if !self.manager.cards_in(self.stock).is_empty()
            || !self.manager.cards_in(self.waste).is_empty()
        {
            acts.push(GameAction::DrawCard);
        }
        if !self.manager.history.is_empty() {
            acts.push(GameAction::Undo);
        }
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let mut events = Vec::new();
        match action {
            GameAction::DrawCard => {
                if !self.manager.cards_in(self.stock).is_empty() {
                    let _ = self.manager.draw(self.stock, self.waste, 1, Some(true))?;
                } else {
                    let waste_cards: Vec<CardId> =
                        self.manager.cards_in(self.waste).iter().rev().copied().collect();
                    self.manager.move_cards(&waste_cards, self.stock, Some(false))?;
                }
                events.push(GameEvent::new("draw", "Stock/Waste cycled"));
            }
            GameAction::MoveToFoundation(cid) => {
                let target_f = (0..4)
                    .find(|&f| self.can_place_on_foundation(cid, f))
                    .ok_or_else(|| EngineError::InvalidAction("cannot move to foundation".into()))?;
                self.manager.move_card(cid, self.foundations[target_f], Some(true))?;
                self.reveal_top_cards();
                events.push(GameEvent::new("foundation", "Moved card to foundation"));
            }
            GameAction::MoveTableau {
                from_col,
                card_index,
                to_col,
            } => {
                let slice: Vec<CardId> = self.manager.cards_in(self.tableaus[from_col])[card_index..].to_vec();
                if slice.is_empty() || !self.can_place_on_tableau(slice[0], to_col) {
                    return Err(EngineError::InvalidAction("illegal tableau move".into()));
                }
                self.manager.move_cards(&slice, self.tableaus[to_col], Some(true))?;
                self.reveal_top_cards();
                events.push(GameEvent::new("move", format!("Moved {} cards", slice.len())));
            }
            GameAction::Undo => {
                self.manager.undo()?;
                events.push(GameEvent::new("undo", "Undid last move"));
            }
            _ => return Err(EngineError::InvalidAction("unsupported klondike action".into())),
        }
        self.moves += 1;
        self.check_win();
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }

    fn summary(&self) -> String {
        let f_count: usize = self.foundations.iter().map(|&f| self.manager.cards_in(f).len()).sum();
        format!(
            "Klondike | Foundations: {}/52 | Stock: {} | Moves: {}",
            f_count,
            self.manager.cards_in(self.stock).len(),
            self.moves
        )
    }
}

// ============================================================================
// 2. SPIDER SOLITAIRE (2 decks = 104 cards, 10 tableau columns)
// ============================================================================

#[derive(Debug, Clone)]
pub struct SpiderSolitaireGame {
    manager: CardManager,
    stock: ContainerId,
    tableaus: [ContainerId; 10],
    completed_runs: usize,
    completed_pile: ContainerId,
    status: GameStatus,
}

impl SpiderSolitaireGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let stock = manager.add_pile("Stock", Visibility::Hidden, None);
        let completed_pile = manager.add_pile("Completed Sequences", Visibility::Public, None);
        let mut tableaus = [ContainerId(0); 10];
        for i in 0..10 {
            tableaus[i] = manager.add_tableau(format!("Column {}", i + 1), 24.0);
        }
        let _ = manager.spawn_standard_decks(stock, 2, 0); // 104 cards
        let _ = manager.shuffle_container(stock);

        // Deal 54 cards: first 4 columns get 6 cards, next 6 columns get 5 cards
        for col in 0..10 {
            let count = if col < 4 { 6 } else { 5 };
            for r in 0..count {
                let _ = manager.draw(stock, tableaus[col], 1, Some(r + 1 == count));
            }
        }

        Self {
            manager,
            stock,
            tableaus,
            completed_runs: 0,
            completed_pile,
            status: GameStatus::InProgress,
        }
    }

    fn check_complete_sequence(&mut self, col: usize) {
        let cards = self.manager.cards_in(self.tableaus[col]);
        if cards.len() < 13 {
            return;
        }
        let tail = &cards[cards.len() - 13..];
        let mut suit_opt: Option<Suit> = None;
        for (i, &cid) in tail.iter().enumerate() {
            let expected_val = 13 - i as u8;
            match self.manager.card(cid).and_then(|c| c.kind.standard()) {
                Some((s, r)) if r.value_ace_low() == expected_val => {
                    if let Some(prev_s) = suit_opt {
                        if prev_s != s {
                            return;
                        }
                    } else {
                        suit_opt = Some(s);
                    }
                }
                _ => return,
            }
        }
        let to_remove = tail.to_vec();
        let _ = self.manager.move_cards(&to_remove, self.completed_pile, Some(true));
        self.completed_runs += 1;
        if self.completed_runs >= 8 {
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(0)],
                scores: vec![8],
                reason: "All 8 Spider sequences cleared!".into(),
            };
        }
    }
}

impl CardGame for SpiderSolitaireGame {
    fn id(&self) -> GameId {
        GameId::SpiderSolitaire
    }
    fn name(&self) -> &'static str {
        "Spider Solitaire"
    }
    fn category(&self) -> GameCategory {
        GameCategory::Solitaire
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(0))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        let mut acts = Vec::new();
        for from in 0..10 {
            let cards = self.manager.cards_in(self.tableaus[from]);
            if let Some(&top) = cards.last() {
                if let Some((_, rank)) = self.manager.card(top).and_then(|c| c.kind.standard()) {
                    for to in 0..10 {
                        if from == to {
                            continue;
                        }
                        let dst = self.manager.cards_in(self.tableaus[to]);
                        let can_drop = match dst.last() {
                            None => true,
                            Some(&dtop) => self
                                .manager
                                .card(dtop)
                                .and_then(|c| c.kind.standard())
                                .map(|(_, dr)| rank.value_ace_low() + 1 == dr.value_ace_low())
                                .unwrap_or(false),
                        };
                        if can_drop {
                            acts.push(GameAction::MoveTableau {
                                from_col: from,
                                card_index: cards.len() - 1,
                                to_col: to,
                            });
                        }
                    }
                }
            }
        }
        if self.manager.cards_in(self.stock).len() >= 10 {
            acts.push(GameAction::DealRow);
        }
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let mut events = Vec::new();
        match action {
            GameAction::DealRow => {
                for col in 0..10 {
                    let _ = self.manager.draw(self.stock, self.tableaus[col], 1, Some(true))?;
                    self.check_complete_sequence(col);
                }
                events.push(GameEvent::new("deal_row", "Dealt 10 cards across columns"));
            }
            GameAction::MoveTableau {
                from_col,
                card_index,
                to_col,
            } => {
                let slice: Vec<CardId> = self.manager.cards_in(self.tableaus[from_col])[card_index..].to_vec();
                self.manager.move_cards(&slice, self.tableaus[to_col], Some(true))?;
                if let Some(&new_top) = self.manager.cards_in(self.tableaus[from_col]).last() {
                    if let Some(c) = self.manager.card_mut(new_top) {
                        c.face_up = true;
                    }
                }
                self.check_complete_sequence(to_col);
                events.push(GameEvent::new("move", "Moved Spider cards"));
            }
            _ => return Err(EngineError::InvalidAction("unsupported spider action".into())),
        }
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }

    fn summary(&self) -> String {
        format!(
            "Spider Solitaire | Completed Runs: {}/8 | Stock: {}",
            self.completed_runs,
            self.manager.cards_in(self.stock).len()
        )
    }
}

// ============================================================================
// 3. FREECELL (8 cascades, 4 free cells, 4 foundations)
// ============================================================================

#[derive(Debug, Clone)]
pub struct FreeCellGame {
    manager: CardManager,
    free_cells: [ContainerId; 4],
    foundations: [ContainerId; 4],
    cascades: [ContainerId; 8],
    status: GameStatus,
}

impl FreeCellGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let _ = manager.spawn_standard_decks(deck, 1, 0);
        let _ = manager.shuffle_container(deck);

        let mut free_cells = [ContainerId(0); 4];
        let mut foundations = [ContainerId(0); 4];
        let mut cascades = [ContainerId(0); 8];

        for i in 0..4 {
            free_cells[i] = manager.add_pile(format!("FreeCell {}", i + 1), Visibility::Public, None);
            if let Some(c) = manager.container_mut(free_cells[i]) {
                c.max_capacity = Some(1);
            }
            foundations[i] = manager.add_pile(format!("Foundation {}", i + 1), Visibility::Public, None);
        }
        for i in 0..8 {
            cascades[i] = manager.add_tableau(format!("Cascade {}", i + 1), 26.0);
        }
        // Deal all 52 cards face up across 8 cascades (4x7 + 4x6)
        let mut col = 0;
        while !manager.cards_in(deck).is_empty() {
            let _ = manager.draw(deck, cascades[col], 1, Some(true));
            col = (col + 1) % 8;
        }

        Self {
            manager,
            free_cells,
            foundations,
            cascades,
            status: GameStatus::InProgress,
        }
    }

    /// Standard FreeCell supermove capacity: `(1 + empty_free_cells) * 2^(empty_cascades)`.
    pub fn max_supermove_size(&self) -> usize {
        let empty_cells = self
            .free_cells
            .iter()
            .filter(|&&c| self.manager.cards_in(c).is_empty())
            .count();
        let empty_cols = self
            .cascades
            .iter()
            .filter(|&&c| self.manager.cards_in(c).is_empty())
            .count();
        (1 + empty_cells) * (1usize << empty_cols.min(4))
    }

    fn can_foundation(&self, cid: CardId, f: usize) -> bool {
        let (s, r) = match self.manager.card(cid).and_then(|c| c.kind.standard()) {
            Some(x) => x,
            None => return false,
        };
        match self.manager.cards_in(self.foundations[f]).last() {
            None => r == Rank::Ace,
            Some(&top) => self
                .manager
                .card(top)
                .and_then(|c| c.kind.standard())
                .map(|(ts, tr)| ts == s && r.value_ace_low() == tr.value_ace_low() + 1)
                .unwrap_or(false),
        }
    }

    fn can_cascade(&self, cid: CardId, col: usize) -> bool {
        let (s, r) = match self.manager.card(cid).and_then(|c| c.kind.standard()) {
            Some(x) => x,
            None => return false,
        };
        match self.manager.cards_in(self.cascades[col]).last() {
            None => true,
            Some(&top) => self
                .manager
                .card(top)
                .and_then(|c| c.kind.standard())
                .map(|(ts, tr)| ts.color() != s.color() && r.value_ace_low() + 1 == tr.value_ace_low())
                .unwrap_or(false),
        }
    }
}

impl CardGame for FreeCellGame {
    fn id(&self) -> GameId {
        GameId::FreeCell
    }
    fn name(&self) -> &'static str {
        "FreeCell"
    }
    fn category(&self) -> GameCategory {
        GameCategory::Solitaire
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(0))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        let mut acts = Vec::new();
        for cell in 0..4 {
            if let Some(&cid) = self.manager.cards_in(self.free_cells[cell]).last() {
                if (0..4).any(|f| self.can_foundation(cid, f)) {
                    acts.push(GameAction::MoveToFoundation(cid));
                }
                for col in 0..8 {
                    if self.can_cascade(cid, col) {
                        acts.push(GameAction::MoveFromFreeCell { cell, to_col: col });
                    }
                }
            }
        }
        let empty_cell = (0..4).find(|&c| self.manager.cards_in(self.free_cells[c]).is_empty());
        for from in 0..8 {
            let cards = self.manager.cards_in(self.cascades[from]);
            if let Some(&top) = cards.last() {
                if (0..4).any(|f| self.can_foundation(top, f)) {
                    acts.push(GameAction::MoveToFoundation(top));
                }
                if let Some(cell) = empty_cell {
                    acts.push(GameAction::MoveToFreeCell { card: top, cell });
                }
                for to in 0..8 {
                    if from != to && self.can_cascade(top, to) {
                        acts.push(GameAction::MoveTableau {
                            from_col: from,
                            card_index: cards.len() - 1,
                            to_col: to,
                        });
                    }
                }
            }
        }
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        match action {
            GameAction::MoveToFoundation(cid) => {
                let f = (0..4)
                    .find(|&f| self.can_foundation(cid, f))
                    .ok_or_else(|| EngineError::InvalidAction("invalid foundation move".into()))?;
                self.manager.move_card(cid, self.foundations[f], Some(true))?;
            }
            GameAction::MoveToFreeCell { card, cell } => {
                if !self.manager.cards_in(self.free_cells[cell]).is_empty() {
                    return Err(EngineError::InvalidAction("free cell occupied".into()));
                }
                self.manager.move_card(card, self.free_cells[cell], Some(true))?;
            }
            GameAction::MoveFromFreeCell { cell, to_col } => {
                let cid = self
                    .manager
                    .cards_in(self.free_cells[cell])
                    .last()
                    .copied()
                    .ok_or_else(|| EngineError::InvalidAction("free cell empty".into()))?;
                if !self.can_cascade(cid, to_col) {
                    return Err(EngineError::InvalidAction("illegal cascade placement".into()));
                }
                self.manager.move_card(cid, self.cascades[to_col], Some(true))?;
            }
            GameAction::MoveTableau {
                from_col,
                card_index,
                to_col,
            } => {
                let slice: Vec<CardId> = self.manager.cards_in(self.cascades[from_col])[card_index..].to_vec();
                if slice.is_empty() || slice.len() > self.max_supermove_size() {
                    return Err(EngineError::InvalidAction("exceeds supermove capacity".into()));
                }
                if !self.can_cascade(slice[0], to_col) {
                    return Err(EngineError::InvalidAction("illegal cascade move".into()));
                }
                self.manager.move_cards(&slice, self.cascades[to_col], Some(true))?;
            }
            _ => return Err(EngineError::InvalidAction("unsupported freecell action".into())),
        }

        let f_total: usize = self
            .foundations
            .iter()
            .map(|&f| self.manager.cards_in(f).len())
            .sum();
        if f_total == 52 {
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(0)],
                scores: vec![52],
                reason: "FreeCell solved!".into(),
            };
        }
        Ok(vec![GameEvent::new("freecell_move", "Move applied")])
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }

    fn summary(&self) -> String {
        let f_total: usize = self.foundations.iter().map(|&f| self.manager.cards_in(f).len()).sum();
        format!(
            "FreeCell | Foundations: {}/52 | Supermove Cap: {}",
            f_total,
            self.max_supermove_size()
        )
    }
}

// ============================================================================
// 4. PYRAMID & TRIPEAKS SOLITAIRE
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EliminationSolitaireVariant {
    Pyramid,
    TriPeaks,
}

#[derive(Debug, Clone)]
pub struct PyramidTriPeaksGame {
    variant: EliminationSolitaireVariant,
    manager: CardManager,
    stock: ContainerId,
    waste: ContainerId,
    removed: ContainerId,
    _board: ContainerId,
    /// 28-slot pyramid/tripeaks layout (`None` = cleared).
    slots: Vec<Option<CardId>>,
    status: GameStatus,
}

impl PyramidTriPeaksGame {
    pub fn new(variant: EliminationSolitaireVariant, seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let stock = manager.add_pile("Stock", Visibility::Hidden, None);
        let waste = manager.add_pile("Waste", Visibility::TopOnly, None);
        let removed = manager.add_pile("Cleared", Visibility::Public, None);
        let board = manager.add_board_zone("Board", 10, None);

        let _ = manager.spawn_standard_decks(stock, 1, 0);
        let _ = manager.shuffle_container(stock);

        let dealt = manager.draw(stock, board, 28, Some(true)).unwrap_or_default();
        let slots: Vec<Option<CardId>> = dealt.into_iter().map(Some).collect();

        if variant == EliminationSolitaireVariant::TriPeaks {
            let _ = manager.draw(stock, waste, 1, Some(true));
        }

        Self {
            variant,
            manager,
            stock,
            waste,
            removed,
            _board: board,
            slots,
            status: GameStatus::InProgress,
        }
    }

    /// Returns indices of uncovered cards in the 28-card 7-row pyramid (row r has r+1 cards).
    fn uncovered_slots(&self) -> Vec<(usize, CardId)> {
        let mut out = Vec::new();
        let mut idx = 0;
        for row in 0..7 {
            let row_len = row + 1;
            for _col in 0..row_len {
                if let Some(cid) = self.slots[idx] {
                    let covered = if row == 6 {
                        false
                    } else {
                        let next_row_start = idx + row_len;
                        let left_child = next_row_start;
                        let right_child = next_row_start + 1;
                        self.slots.get(left_child).copied().flatten().is_some()
                            || self.slots.get(right_child).copied().flatten().is_some()
                    };
                    if !covered {
                        out.push((idx, cid));
                    }
                }
                idx += 1;
            }
        }
        out
    }

    fn card_val(&self, cid: CardId) -> u8 {
        self.manager
            .card(cid)
            .and_then(|c| c.kind.standard())
            .map(|(_, r)| r.value_ace_low())
            .unwrap_or(0)
    }

    fn check_end(&mut self) {
        if self.slots.iter().all(|s| s.is_none()) {
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(0)],
                scores: vec![28],
                reason: format!("{} cleared!", self.name()),
            };
        } else if self.legal_actions().is_empty() {
            let cleared = self.slots.iter().filter(|s| s.is_none()).count() as i64;
            self.status = GameStatus::Finished {
                winners: vec![],
                scores: vec![cleared],
                reason: format!("No more moves ({}/28 cleared)", cleared),
            };
        }
    }
}

impl CardGame for PyramidTriPeaksGame {
    fn id(&self) -> GameId {
        match self.variant {
            EliminationSolitaireVariant::Pyramid => GameId::Pyramid,
            EliminationSolitaireVariant::TriPeaks => GameId::TriPeaks,
        }
    }
    fn name(&self) -> &'static str {
        match self.variant {
            EliminationSolitaireVariant::Pyramid => "Pyramid Solitaire",
            EliminationSolitaireVariant::TriPeaks => "TriPeaks Solitaire",
        }
    }
    fn category(&self) -> GameCategory {
        GameCategory::Solitaire
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(0))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        let mut acts = Vec::new();
        let exposed = self.uncovered_slots();
        match self.variant {
            EliminationSolitaireVariant::Pyramid => {
                // Single Kings (=13)
                for &(_, cid) in &exposed {
                    if self.card_val(cid) == 13 {
                        acts.push(GameAction::ClearCard(cid));
                    }
                }
                // Pairs summing to 13
                let mut pool: Vec<CardId> = exposed.iter().map(|&(_, c)| c).collect();
                if let Some(&w) = self.manager.cards_in(self.waste).last() {
                    if self.card_val(w) == 13 {
                        acts.push(GameAction::ClearCard(w));
                    }
                    pool.push(w);
                }
                for i in 0..pool.len() {
                    for j in (i + 1)..pool.len() {
                        if self.card_val(pool[i]) + self.card_val(pool[j]) == 13 {
                            acts.push(GameAction::RemovePair(pool[i], pool[j]));
                        }
                    }
                }
            }
            EliminationSolitaireVariant::TriPeaks => {
                if let Some(&w) = self.manager.cards_in(self.waste).last() {
                    let wv = self.card_val(w);
                    for &(_, cid) in &exposed {
                        let cv = self.card_val(cid);
                        let diff = cv.abs_diff(wv);
                        if diff == 1 || diff == 12 {
                            // ±1 with Ace-King wrap
                            acts.push(GameAction::ClearCard(cid));
                        }
                    }
                }
            }
        }
        if !self.manager.cards_in(self.stock).is_empty() {
            acts.push(GameAction::DrawCard);
        }
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        match action {
            GameAction::DrawCard => {
                let _ = self.manager.draw(self.stock, self.waste, 1, Some(true))?;
            }
            GameAction::ClearCard(cid) => {
                for slot in &mut self.slots {
                    if *slot == Some(cid) {
                        *slot = None;
                    }
                }
                let dst = if self.variant == EliminationSolitaireVariant::TriPeaks {
                    self.waste
                } else {
                    self.removed
                };
                self.manager.move_card(cid, dst, Some(true))?;
            }
            GameAction::RemovePair(a, b) => {
                for slot in &mut self.slots {
                    if *slot == Some(a) || *slot == Some(b) {
                        *slot = None;
                    }
                }
                self.manager.move_card(a, self.removed, Some(true))?;
                self.manager.move_card(b, self.removed, Some(true))?;
            }
            _ => return Err(EngineError::InvalidAction("unsupported elimination solitaire action".into())),
        }
        self.check_end();
        Ok(vec![GameEvent::new("solitaire", "Board updated")])
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }

    fn summary(&self) -> String {
        let rem = self.slots.iter().filter(|s| s.is_some()).count();
        format!(
            "{} | Remaining on Board: {}/28 | Stock: {}",
            self.name(),
            rem,
            self.manager.cards_in(self.stock).len()
        )
    }
}
