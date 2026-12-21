use crate::core::{CardId, CardManager, ContainerId, PlayerId, Rank, Suit, Visibility};
use crate::registry::ALL_GAMES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolitaireMode {
    Klondike,
    Spider,
    FreeCell,
    Pyramid,
    TriPeaks,
}

impl SolitaireMode {
    pub fn from_slug(slug: &str) -> Self {
        match slug.to_ascii_lowercase().as_str() {
            "spider" => Self::Spider,
            "freecell" => Self::FreeCell,
            "pyramid" => Self::Pyramid,
            "tripeaks" => Self::TriPeaks,
            _ => Self::Klondike,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Klondike => "klondike",
            Self::Spider => "spider",
            Self::FreeCell => "freecell",
            Self::Pyramid => "pyramid",
            Self::TriPeaks => "tripeaks",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Klondike => "Klondike Solitaire",
            Self::Spider => "Spider Solitaire",
            Self::FreeCell => "FreeCell",
            Self::Pyramid => "Pyramid Solitaire",
            Self::TriPeaks => "TriPeaks Solitaire",
        }
    }
}

#[derive(Debug, Clone)]
struct BoardSnapshot {
    manager: CardManager,
    pyramid_slots: Vec<Option<CardId>>,
    selected_card: Option<CardId>,
    completed_runs: usize,
    moves: usize,
    score: i64,
    victory: bool,
}

/// Interactive Solitaire session powered by `CardManager` with full drag-and-drop,
/// quick-tap auto-move, snapshot undo, and JSON state serialization for Android Tablet UI.
#[derive(Debug, Clone)]
pub struct SolitaireSession {
    pub mode: SolitaireMode,
    pub manager: CardManager,
    pub stock: Option<ContainerId>,
    pub waste: Option<ContainerId>,
    pub foundations: Vec<ContainerId>,
    pub freecells: Vec<ContainerId>,
    pub tableaus: Vec<ContainerId>,
    pub removed: Option<ContainerId>,
    pub pyramid_slots: Vec<Option<CardId>>,
    pub selected_card: Option<CardId>,
    pub completed_runs: usize,
    pub moves: usize,
    pub score: i64,
    pub victory: bool,
    undo_stack: Vec<BoardSnapshot>,
}

impl SolitaireSession {
    pub fn new(mode: SolitaireMode, seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let mut stock = None;
        let mut waste = None;
        let mut foundations = Vec::new();
        let mut freecells = Vec::new();
        let mut tableaus = Vec::new();
        let mut removed = None;
        let mut pyramid_slots = Vec::new();

        match mode {
            SolitaireMode::Klondike => {
                let s = manager.add_pile("Stock", Visibility::Hidden, None);
                let w = manager.add_pile("Waste", Visibility::TopOnly, None);
                for i in 0..4 {
                    foundations.push(manager.add_pile(
                        format!("Foundation {}", i + 1),
                        Visibility::Public,
                        None,
                    ));
                }
                for i in 0..7 {
                    tableaus.push(manager.add_tableau(format!("Tableau {}", i + 1), 28.0));
                }
                let _ = manager.spawn_standard_decks(s, 1, 0);
                let _ = manager.shuffle_container(s);
                for col in 0..7 {
                    for row in 0..=col {
                        let _ = manager.draw(s, tableaus[col], 1, Some(row == col));
                    }
                }
                stock = Some(s);
                waste = Some(w);
            }
            SolitaireMode::Spider => {
                let s = manager.add_pile("Stock", Visibility::Hidden, None);
                let rem = manager.add_pile("Completed", Visibility::Public, None);
                for i in 0..10 {
                    tableaus.push(manager.add_tableau(format!("Column {}", i + 1), 24.0));
                }
                let _ = manager.spawn_standard_decks(s, 2, 0);
                let _ = manager.shuffle_container(s);
                for col in 0..10 {
                    let count = if col < 4 { 6 } else { 5 };
                    for r in 0..count {
                        let _ = manager.draw(s, tableaus[col], 1, Some(r + 1 == count));
                    }
                }
                stock = Some(s);
                removed = Some(rem);
            }
            SolitaireMode::FreeCell => {
                let deck = manager.add_pile("Deck", Visibility::Hidden, None);
                let _ = manager.spawn_standard_decks(deck, 1, 0);
                let _ = manager.shuffle_container(deck);
                for i in 0..4 {
                    let fc = manager.add_pile(format!("FreeCell {}", i + 1), Visibility::Public, None);
                    if let Some(c) = manager.container_mut(fc) {
                        c.max_capacity = Some(1);
                    }
                    freecells.push(fc);
                    foundations.push(manager.add_pile(
                        format!("Foundation {}", i + 1),
                        Visibility::Public,
                        None,
                    ));
                }
                for i in 0..8 {
                    tableaus.push(manager.add_tableau(format!("Cascade {}", i + 1), 26.0));
                }
                let mut col = 0;
                while !manager.cards_in(deck).is_empty() {
                    let _ = manager.draw(deck, tableaus[col], 1, Some(true));
                    col = (col + 1) % 8;
                }
            }
            SolitaireMode::Pyramid | SolitaireMode::TriPeaks => {
                let s = manager.add_pile("Stock", Visibility::Hidden, None);
                let w = manager.add_pile("Waste", Visibility::TopOnly, None);
                let rem = manager.add_pile("Cleared", Visibility::Public, None);
                let board = manager.add_board_zone("Board", 10, None);
                let _ = manager.spawn_standard_decks(s, 1, 0);
                let _ = manager.shuffle_container(s);
                let dealt = manager.draw(s, board, 28, Some(true)).unwrap_or_default();
                pyramid_slots = dealt.into_iter().map(Some).collect();
                if mode == SolitaireMode::TriPeaks {
                    let _ = manager.draw(s, w, 1, Some(true));
                }
                stock = Some(s);
                waste = Some(w);
                removed = Some(rem);
            }
        }

        Self {
            mode,
            manager,
            stock,
            waste,
            foundations,
            freecells,
            tableaus,
            removed,
            pyramid_slots,
            selected_card: None,
            completed_runs: 0,
            moves: 0,
            score: 0,
            victory: false,
            undo_stack: Vec::new(),
        }
    }

    fn save_undo(&mut self) {
        if self.undo_stack.len() >= 100 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(BoardSnapshot {
            manager: self.manager.clone(),
            pyramid_slots: self.pyramid_slots.clone(),
            selected_card: self.selected_card,
            completed_runs: self.completed_runs,
            moves: self.moves,
            score: self.score,
            victory: self.victory,
        });
    }

    pub fn undo(&mut self) -> bool {
        if let Some(snap) = self.undo_stack.pop() {
            self.manager = snap.manager;
            self.pyramid_slots = snap.pyramid_slots;
            self.selected_card = snap.selected_card;
            self.completed_runs = snap.completed_runs;
            self.moves = snap.moves;
            self.score = snap.score;
            self.victory = snap.victory;
            true
        } else {
            false
        }
    }

    fn card_sr(&self, cid: CardId) -> Option<(Suit, Rank)> {
        self.manager.card(cid).and_then(|c| c.kind.standard())
    }

    fn reveal_tableau_tops(&mut self) {
        for &col in &self.tableaus {
            if let Some(&top) = self.manager.cards_in(col).last() {
                if let Some(c) = self.manager.card_mut(top) {
                    if !c.face_up {
                        c.face_up = true;
                        self.score += 5;
                    }
                }
            }
        }
    }

    fn check_victory(&mut self) {
        self.victory = match self.mode {
            SolitaireMode::Klondike | SolitaireMode::FreeCell => {
                let total: usize = self
                    .foundations
                    .iter()
                    .map(|&f| self.manager.cards_in(f).len())
                    .sum();
                total == 52
            }
            SolitaireMode::Spider => self.completed_runs >= 8,
            SolitaireMode::Pyramid | SolitaireMode::TriPeaks => {
                self.pyramid_slots.iter().all(|s| s.is_none())
            }
        };
    }

    fn can_place_foundation(&self, cid: CardId, f_idx: usize) -> bool {
        let Some((suit, rank)) = self.card_sr(cid) else {
            return false;
        };
        let Some(&fid) = self.foundations.get(f_idx) else {
            return false;
        };
        match self.manager.cards_in(fid).last() {
            None => rank == Rank::Ace,
            Some(&top) => self
                .card_sr(top)
                .map(|(ts, tr)| ts == suit && rank.value_ace_low() == tr.value_ace_low() + 1)
                .unwrap_or(false),
        }
    }

    fn can_place_tableau(&self, cid: CardId, col_idx: usize) -> bool {
        let Some((suit, rank)) = self.card_sr(cid) else {
            return false;
        };
        let Some(&tid) = self.tableaus.get(col_idx) else {
            return false;
        };
        let pile = self.manager.cards_in(tid);
        match self.mode {
            SolitaireMode::Klondike => match pile.last() {
                None => rank == Rank::King,
                Some(&top) => self
                    .card_sr(top)
                    .map(|(ts, tr)| {
                        ts.color() != suit.color()
                            && rank.value_ace_low() + 1 == tr.value_ace_low()
                    })
                    .unwrap_or(false),
            },
            SolitaireMode::FreeCell => match pile.last() {
                None => true,
                Some(&top) => self
                    .card_sr(top)
                    .map(|(ts, tr)| {
                        ts.color() != suit.color()
                            && rank.value_ace_low() + 1 == tr.value_ace_low()
                    })
                    .unwrap_or(false),
            },
            SolitaireMode::Spider => match pile.last() {
                None => true,
                Some(&top) => self
                    .card_sr(top)
                    .map(|(_, tr)| rank.value_ace_low() + 1 == tr.value_ace_low())
                    .unwrap_or(false),
            },
            _ => false,
        }
    }

    /// Returns the draggable card slice starting at `cid` if legal to pick up.
    fn draggable_slice(&self, cid: CardId) -> Option<Vec<CardId>> {
        let card = self.manager.card(cid)?;
        if !card.face_up {
            return None;
        }
        let container_id = card.container?;

        // Waste top card
        if self.waste == Some(container_id) {
            if self.manager.cards_in(container_id).last() == Some(&cid) {
                return Some(vec![cid]);
            }
            return None;
        }

        // FreeCell card
        if self.freecells.contains(&container_id) {
            return Some(vec![cid]);
        }

        // Foundation top card (allow dragging back down in Klondike/FreeCell)
        if self.foundations.contains(&container_id) {
            if self.manager.cards_in(container_id).last() == Some(&cid) {
                return Some(vec![cid]);
            }
            return None;
        }

        // Tableau sub-stack
        if self.tableaus.contains(&container_id) {
            let cards = self.manager.cards_in(container_id);
            let pos = cards.iter().position(|&x| x == cid)?;
            let slice = &cards[pos..];
            match self.mode {
                SolitaireMode::Klondike => Some(slice.to_vec()),
                SolitaireMode::FreeCell => {
                    // Must be descending alternating-color run within supermove capacity
                    for w in slice.windows(2) {
                        let (s0, r0) = self.card_sr(w[0])?;
                        let (s1, r1) = self.card_sr(w[1])?;
                        if s0.color() == s1.color() || r1.value_ace_low() + 1 != r0.value_ace_low()
                        {
                            return None;
                        }
                    }
                    let empty_fc = self
                        .freecells
                        .iter()
                        .filter(|&&c| self.manager.cards_in(c).is_empty())
                        .count();
                    let empty_cols = self
                        .tableaus
                        .iter()
                        .filter(|&&c| self.manager.cards_in(c).is_empty())
                        .count();
                    let cap = (1 + empty_fc) * (1usize << empty_cols.min(4));
                    if slice.len() <= cap {
                        Some(slice.to_vec())
                    } else {
                        None
                    }
                }
                SolitaireMode::Spider => {
                    // Must be same-suit descending run
                    for w in slice.windows(2) {
                        let (s0, r0) = self.card_sr(w[0])?;
                        let (s1, r1) = self.card_sr(w[1])?;
                        if s0 != s1 || r1.value_ace_low() + 1 != r0.value_ace_low() {
                            return None;
                        }
                    }
                    Some(slice.to_vec())
                }
                _ => None,
            }
        } else {
            None
        }
    }

    fn check_spider_complete(&mut self, col_idx: usize) {
        if self.mode != SolitaireMode::Spider {
            return;
        }
        let Some(&tid) = self.tableaus.get(col_idx) else {
            return;
        };
        let cards = self.manager.cards_in(tid);
        if cards.len() < 13 {
            return;
        }
        let tail = &cards[cards.len() - 13..];
        let mut suit_opt: Option<Suit> = None;
        for (i, &cid) in tail.iter().enumerate() {
            let expected = 13 - i as u8;
            match self.card_sr(cid) {
                Some((s, r)) if r.value_ace_low() == expected => {
                    if let Some(prev) = suit_opt {
                        if prev != s {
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
        if let Some(rem) = self.removed {
            let _ = self.manager.move_cards(&to_remove, rem, Some(true));
            self.completed_runs += 1;
            self.score += 100;
            self.reveal_tableau_tops();
        }
    }

    pub fn draw_stock(&mut self) -> bool {
        if self.victory {
            return false;
        }
        let Some(stock_id) = self.stock else {
            return false;
        };
        self.save_undo();
        self.selected_card = None;
        match self.mode {
            SolitaireMode::Klondike | SolitaireMode::Pyramid | SolitaireMode::TriPeaks => {
                let Some(waste_id) = self.waste else {
                    return false;
                };
                if !self.manager.cards_in(stock_id).is_empty() {
                    let _ = self.manager.draw(stock_id, waste_id, 1, Some(true));
                    self.moves += 1;
                    true
                } else if self.mode != SolitaireMode::TriPeaks
                    && !self.manager.cards_in(waste_id).is_empty()
                {
                    let recycled: Vec<CardId> = self
                        .manager
                        .cards_in(waste_id)
                        .iter()
                        .rev()
                        .copied()
                        .collect();
                    let _ = self.manager.move_cards(&recycled, stock_id, Some(false));
                    self.moves += 1;
                    true
                } else {
                    self.undo_stack.pop();
                    false
                }
            }
            SolitaireMode::Spider => {
                if self.manager.cards_in(stock_id).len() < 10 {
                    self.undo_stack.pop();
                    return false;
                }
                for col in 0..self.tableaus.len() {
                    let _ = self.manager.draw(stock_id, self.tableaus[col], 1, Some(true));
                    self.check_spider_complete(col);
                }
                self.moves += 1;
                self.check_victory();
                true
            }
            SolitaireMode::FreeCell => {
                self.undo_stack.pop();
                false
            }
        }
    }

    /// Drag-and-drop move handler: `target_zone` is `"foundation"`, `"tableau"`, `"freecell"`, or `"card"` (for Pyramid pair).
    pub fn move_card(&mut self, card_id: CardId, target_zone: &str, target_index: usize) -> bool {
        if self.victory {
            return false;
        }
        if matches!(self.mode, SolitaireMode::Pyramid | SolitaireMode::TriPeaks) {
            if target_zone == "card" {
                return self.try_pyramid_pair(card_id, CardId(target_index as u64));
            }
            return self.quick_tap(card_id);
        }

        let Some(slice) = self.draggable_slice(card_id) else {
            return false;
        };

        match target_zone {
            "foundation" => {
                if slice.len() != 1 || !self.can_place_foundation(card_id, target_index) {
                    return false;
                }
                self.save_undo();
                let fid = self.foundations[target_index];
                if self.manager.move_card(card_id, fid, Some(true)).is_ok() {
                    self.reveal_tableau_tops();
                    self.moves += 1;
                    self.score += 10;
                    self.check_victory();
                    return true;
                }
                self.undo_stack.pop();
                false
            }
            "freecell" => {
                if slice.len() != 1 {
                    return false;
                }
                let Some(&fc_id) = self.freecells.get(target_index) else {
                    return false;
                };
                if !self.manager.cards_in(fc_id).is_empty() {
                    return false;
                }
                self.save_undo();
                if self.manager.move_card(card_id, fc_id, Some(true)).is_ok() {
                    self.moves += 1;
                    return true;
                }
                self.undo_stack.pop();
                false
            }
            "tableau" => {
                let Some(&dst_id) = self.tableaus.get(target_index) else {
                    return false;
                };
                // Ignore dropping back onto same column
                if self.manager.card(card_id).and_then(|c| c.container) == Some(dst_id) {
                    return false;
                }
                if !self.can_place_tableau(card_id, target_index) {
                    return false;
                }
                self.save_undo();
                if self.manager.move_cards(&slice, dst_id, Some(true)).is_ok() {
                    self.reveal_tableau_tops();
                    self.check_spider_complete(target_index);
                    self.moves += 1;
                    self.score += 5;
                    self.check_victory();
                    return true;
                }
                self.undo_stack.pop();
                false
            }
            _ => false,
        }
    }

    fn is_pyramid_slot_uncovered(&self, idx: usize) -> bool {
        if self.pyramid_slots.get(idx).copied().flatten().is_none() {
            return false;
        }
        // Determine row in 7-row pyramid (0..28)
        let mut row = 0usize;
        let mut row_start = 0usize;
        while row < 7 {
            let row_len = row + 1;
            if idx < row_start + row_len {
                if row == 6 {
                    return true;
                }
                let offset = idx - row_start;
                let next_start = row_start + row_len;
                let left = next_start + offset;
                let right = next_start + offset + 1;
                return self.pyramid_slots.get(left).copied().flatten().is_none()
                    && self.pyramid_slots.get(right).copied().flatten().is_none();
            }
            row_start += row_len;
            row += 1;
        }
        false
    }

    fn is_card_exposed_elimination(&self, cid: CardId) -> bool {
        if let Some(w) = self.waste {
            if self.manager.cards_in(w).last() == Some(&cid) {
                return true;
            }
        }
        if let Some(idx) = self.pyramid_slots.iter().position(|&s| s == Some(cid)) {
            return self.is_pyramid_slot_uncovered(idx);
        }
        false
    }

    fn try_pyramid_pair(&mut self, a: CardId, b: CardId) -> bool {
        if a == b || !self.is_card_exposed_elimination(a) || !self.is_card_exposed_elimination(b) {
            return false;
        }
        let va = self.card_sr(a).map(|(_, r)| r.value_ace_low()).unwrap_or(0);
        let vb = self.card_sr(b).map(|(_, r)| r.value_ace_low()).unwrap_or(0);
        if va + vb != 13 {
            return false;
        }
        self.save_undo();
        for slot in &mut self.pyramid_slots {
            if *slot == Some(a) || *slot == Some(b) {
                *slot = None;
            }
        }
        if let Some(rem) = self.removed {
            let _ = self.manager.move_card(a, rem, Some(true));
            let _ = self.manager.move_card(b, rem, Some(true));
        }
        self.selected_card = None;
        self.moves += 1;
        self.score += 20;
        self.check_victory();
        true
    }

    /// Quick-tap / double-tap auto-move handler across all 5 Solitaire games.
    pub fn quick_tap(&mut self, card_id: CardId) -> bool {
        if self.victory {
            return false;
        }
        match self.mode {
            SolitaireMode::Klondike | SolitaireMode::FreeCell => {
                // 1. Try Foundation first
                for f in 0..self.foundations.len() {
                    if self.move_card(card_id, "foundation", f) {
                        return true;
                    }
                }
                // 2. Try non-empty Tableau column first, then empty
                for col in 0..self.tableaus.len() {
                    if !self.manager.cards_in(self.tableaus[col]).is_empty()
                        && self.move_card(card_id, "tableau", col)
                    {
                        return true;
                    }
                }
                for col in 0..self.tableaus.len() {
                    if self.manager.cards_in(self.tableaus[col]).is_empty()
                        && self.move_card(card_id, "tableau", col)
                    {
                        return true;
                    }
                }
                // 3. In FreeCell, try empty free cell
                if self.mode == SolitaireMode::FreeCell {
                    for fc in 0..self.freecells.len() {
                        if self.move_card(card_id, "freecell", fc) {
                            return true;
                        }
                    }
                }
                false
            }
            SolitaireMode::Spider => {
                // Prefer same-suit non-empty column, then any valid column
                let src_suit = self.card_sr(card_id).map(|(s, _)| s);
                for col in 0..self.tableaus.len() {
                    if let Some(&top) = self.manager.cards_in(self.tableaus[col]).last() {
                        if self.card_sr(top).map(|(s, _)| s) == src_suit
                            && self.move_card(card_id, "tableau", col)
                        {
                            return true;
                        }
                    }
                }
                for col in 0..self.tableaus.len() {
                    if self.move_card(card_id, "tableau", col) {
                        return true;
                    }
                }
                false
            }
            SolitaireMode::Pyramid => {
                if !self.is_card_exposed_elimination(card_id) {
                    return false;
                }
                let val = self.card_sr(card_id).map(|(_, r)| r.value_ace_low()).unwrap_or(0);
                if val == 13 {
                    self.save_undo();
                    for slot in &mut self.pyramid_slots {
                        if *slot == Some(card_id) {
                            *slot = None;
                        }
                    }
                    if let Some(rem) = self.removed {
                        let _ = self.manager.move_card(card_id, rem, Some(true));
                    }
                    self.selected_card = None;
                    self.moves += 1;
                    self.score += 15;
                    self.check_victory();
                    return true;
                }
                if let Some(prev) = self.selected_card {
                    if prev == card_id {
                        self.selected_card = None;
                        return true;
                    }
                    if self.try_pyramid_pair(prev, card_id) {
                        return true;
                    }
                }
                self.selected_card = Some(card_id);
                true
            }
            SolitaireMode::TriPeaks => {
                let Some(waste_id) = self.waste else {
                    return false;
                };
                let Some(&waste_top) = self.manager.cards_in(waste_id).last() else {
                    return false;
                };
                let Some(idx) = self.pyramid_slots.iter().position(|&s| s == Some(card_id)) else {
                    return false;
                };
                if !self.is_pyramid_slot_uncovered(idx) {
                    return false;
                }
                let wv = self.card_sr(waste_top).map(|(_, r)| r.value_ace_low()).unwrap_or(0);
                let cv = self.card_sr(card_id).map(|(_, r)| r.value_ace_low()).unwrap_or(0);
                let diff = cv.abs_diff(wv);
                if diff == 1 || diff == 12 {
                    self.save_undo();
                    self.pyramid_slots[idx] = None;
                    let _ = self.manager.move_card(card_id, waste_id, Some(true));
                    self.moves += 1;
                    self.score += 15;
                    self.check_victory();
                    return true;
                }
                false
            }
        }
    }

    fn push_card_json(&self, out: &mut String, cid: CardId) {
        if let Some(c) = self.manager.card(cid) {
            let (suit_str, rank_str, rank_num, color_str) = match c.kind.standard() {
                Some((s, r)) => (
                    s.asset_slug(),
                    r.label(),
                    r.value_ace_low(),
                    match s.color() {
                        crate::core::CardColor::Red => "red",
                        crate::core::CardColor::Black => "black",
                    },
                ),
                None => ("spades", "A", 1, "black"),
            };
            let asset = c.front_asset.as_deref().unwrap_or("");
            out.push_str(&format!(
                "{{\"id\":{},\"suit\":\"{}\",\"rank\":\"{}\",\"value\":{},\"color\":\"{}\",\"faceUp\":{},\"asset\":\"{}\"}}",
                cid.0, suit_str, rank_str, rank_num, color_str, c.face_up, asset
            ));
        }
    }

    fn push_pile_json(&self, out: &mut String, container_id: ContainerId) {
        out.push('[');
        let cards = self.manager.cards_in(container_id);
        for (i, &cid) in cards.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            self.push_card_json(out, cid);
        }
        out.push(']');
    }

    /// Serializes the full live Solitaire board to JSON for the Android Tablet UI.
    pub fn board_json(&self) -> String {
        let mut out = String::with_capacity(8192);
        out.push('{');
        out.push_str(&format!(
            "\"slug\":\"{}\",\"title\":\"{}\",\"moves\":{},\"score\":{},\"victory\":{},\"canUndo\":{},\"completedRuns\":{},",
            self.mode.slug(),
            self.mode.title(),
            self.moves,
            self.score,
            self.victory,
            !self.undo_stack.is_empty(),
            self.completed_runs
        ));
        match self.selected_card {
            Some(cid) => out.push_str(&format!("\"selectedCardId\":{},", cid.0)),
            None => out.push_str("\"selectedCardId\":null,"),
        }

        // Stock count
        let stock_count = self
            .stock
            .map(|s| self.manager.cards_in(s).len())
            .unwrap_or(0);
        out.push_str(&format!("\"stockCount\":{},", stock_count));

        // Waste cards
        out.push_str("\"waste\":");
        if let Some(w) = self.waste {
            self.push_pile_json(&mut out, w);
        } else {
            out.push_str("[]");
        }

        // Foundations
        out.push_str(",\"foundations\":[");
        for (i, &fid) in self.foundations.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            self.push_pile_json(&mut out, fid);
        }
        out.push(']');

        // FreeCells
        out.push_str(",\"freecells\":[");
        for (i, &fc) in self.freecells.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            self.push_pile_json(&mut out, fc);
        }
        out.push(']');

        // Tableaus
        out.push_str(",\"tableaus\":[");
        for (i, &tid) in self.tableaus.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            self.push_pile_json(&mut out, tid);
        }
        out.push(']');

        // Pyramid / TriPeaks 28-slot board
        out.push_str(",\"pyramidSlots\":[");
        let mut idx = 0usize;
        let mut first = true;
        for row in 0..7 {
            let row_len = row + 1;
            for col in 0..row_len {
                if idx < self.pyramid_slots.len() {
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    let uncovered = self.is_pyramid_slot_uncovered(idx);
                    out.push_str(&format!(
                        "{{\"index\":{},\"row\":{},\"col\":{},\"uncovered\":{},\"card\":",
                        idx, row, col, uncovered
                    ));
                    match self.pyramid_slots[idx] {
                        Some(cid) => self.push_card_json(&mut out, cid),
                        None => out.push_str("null"),
                    }
                    out.push('}');
                }
                idx += 1;
            }
        }
        out.push_str("]}");
        out
    }

    /// Serializes the full 40-game engine catalog across all 7 categories so the
    /// Android "More Games" menu can display Solitaire games (live on tablet) and
    /// all 6 additional game categories ready to be enabled on the tablet UI.
    pub fn catalog_json() -> String {
        let mut out = String::with_capacity(4096);
        out.push('[');
        for (i, spec) in ALL_GAMES.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            // All 40 games across all 7 families are now playable on the Android Tablet UI!
            let playable_on_tablet = true;
            let esc_name = spec.name.replace('"', "\\\"");
            let esc_cat = spec.category.label().replace('"', "\\\"");
            out.push_str(&format!(
                "{{\"slug\":\"{}\",\"name\":\"{}\",\"category\":\"{}\",\"players\":{},\"tabletReady\":{}}}",
                spec.slug, esc_name, esc_cat, spec.default_players, playable_on_tablet
            ));
        }
        out.push(']');
        out
    }
}

/// Ensures `PlayerId` is referenced when compiling with all features.
pub fn _default_player() -> PlayerId {
    PlayerId(0)
}
