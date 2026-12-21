use crate::core::{
    CardId, CardKind, CardManager, ContainerId, EngineError, PlayerId, TcgCardType, TcgSystem,
    Visibility,
};
use crate::mechanics::{CardGame, GameAction, GameCategory, GameEvent, GameId, GameStatus};

// ============================================================================
// 1. MAGIC: THE GATHERING
// ============================================================================

#[derive(Debug, Clone)]
pub struct MagicGame {
    manager: CardManager,
    libraries: [ContainerId; 2],
    hands: [ContainerId; 2],
    battlefields: [ContainerId; 2],
    graveyards: [ContainerId; 2],
    life: [i32; 2],
    mana_pool: [u8; 2],
    land_played_this_turn: bool,
    turn: usize,
    turn_number: usize,
    status: GameStatus,
}

impl MagicGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let mut libraries = [ContainerId(0); 2];
        let mut hands = [ContainerId(0); 2];
        let mut battlefields = [ContainerId(0); 2];
        let mut graveyards = [ContainerId(0); 2];

        for p in 0..2 {
            libraries[p] = manager.add_pile(format!("P{} Library", p), Visibility::Hidden, Some(PlayerId(p)));
            hands[p] = manager.add_hand(format!("P{} Hand", p), PlayerId(p), 12);
            battlefields[p] = manager.add_board_zone(format!("P{} Battlefield", p), 6, Some(PlayerId(p)));
            graveyards[p] = manager.add_pile(format!("P{} Graveyard", p), Visibility::Public, Some(PlayerId(p)));
            let _ = manager.spawn_tcg_starter_deck(TcgSystem::Magic, libraries[p], PlayerId(p));
            let _ = manager.shuffle_container(libraries[p]);
            let _ = manager.draw(libraries[p], hands[p], 7, Some(false));
        }

        Self {
            manager,
            libraries,
            hands,
            battlefields,
            graveyards,
            life: [20, 20],
            mana_pool: [0, 0],
            land_played_this_turn: false,
            turn: 0,
            turn_number: 1,
            status: GameStatus::InProgress,
        }
    }

    fn start_turn(&mut self) {
        let p = self.turn;
        self.land_played_this_turn = false;
        let mut lands = 0u8;
        let bf_cards: Vec<CardId> = self.manager.cards_in(self.battlefields[p]).to_vec();
        for cid in bf_cards {
            if let Some(c) = self.manager.card_mut(cid) {
                c.tapped = false;
                c.summoning_sick = false;
                if matches!(
                    c.kind,
                    CardKind::Collectible(ref d) if d.card_type == TcgCardType::Land
                ) {
                    lands += 1;
                }
            }
        }
        self.mana_pool[p] = lands;
        let drawn = self.manager.draw(self.libraries[p], self.hands[p], 1, Some(false)).unwrap_or_default();
        if drawn.is_empty() {
            // Decked out
            self.finish(1 - p, format!("Player {} decked out", p));
        }
    }

    fn finish(&mut self, winner: usize, reason: String) {
        self.status = GameStatus::Finished {
            winners: vec![PlayerId(winner)],
            scores: vec![self.life[0] as i64, self.life[1] as i64],
            reason,
        };
    }
}

impl CardGame for MagicGame {
    fn id(&self) -> GameId {
        GameId::MagicTheGathering
    }
    fn name(&self) -> &'static str {
        "Magic: The Gathering"
    }
    fn category(&self) -> GameCategory {
        GameCategory::TradingCardGame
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
        let p = self.turn;
        let mut acts = Vec::new();
        for &cid in self.manager.cards_in(self.hands[p]) {
            if let Some(CardKind::Collectible(ref d)) = self.manager.card(cid).map(|c| &c.kind) {
                if d.card_type == TcgCardType::Land && !self.land_played_this_turn {
                    acts.push(GameAction::PlayCard(cid));
                } else if d.card_type != TcgCardType::Land && d.cost <= self.mana_pool[p] {
                    acts.push(GameAction::PlayCard(cid));
                }
            }
        }
        for &cid in self.manager.cards_in(self.battlefields[p]) {
            if let Some(c) = self.manager.card(cid) {
                if !c.tapped && !c.summoning_sick {
                    if let CardKind::Collectible(ref d) = c.kind {
                        if d.card_type == TcgCardType::Creature {
                            acts.push(GameAction::AttackTarget {
                                attacker: cid,
                                defender: None,
                            });
                        }
                    }
                }
            }
        }
        acts.push(GameAction::EndTurn);
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let p = self.turn;
        let opp = 1 - p;
        let mut events = Vec::new();
        match action {
            GameAction::PlayCard(cid) => {
                let data = match self.manager.card(cid).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.clone(),
                    _ => return Err(EngineError::CardNotFound(cid)),
                };
                match data.card_type {
                    TcgCardType::Land => {
                        if self.land_played_this_turn {
                            return Err(EngineError::InvalidAction("already played a land this turn".into()));
                        }
                        self.manager.move_card(cid, self.battlefields[p], Some(true))?;
                        self.land_played_this_turn = true;
                        self.mana_pool[p] += 1;
                        events.push(GameEvent::new("land", "Played Land (+1 Mana)"));
                    }
                    TcgCardType::Instant | TcgCardType::Sorcery => {
                        if data.cost > self.mana_pool[p] {
                            return Err(EngineError::InsufficientResources("not enough mana".into()));
                        }
                        self.mana_pool[p] -= data.cost;
                        self.manager.move_card(cid, self.graveyards[p], Some(true))?;
                        self.life[opp] -= data.power;
                        events.push(GameEvent::new("spell", format!("Dealt {} spell damage", data.power)));
                    }
                    TcgCardType::Creature => {
                        if data.cost > self.mana_pool[p] {
                            return Err(EngineError::InsufficientResources("not enough mana".into()));
                        }
                        self.mana_pool[p] -= data.cost;
                        self.manager.move_card(cid, self.battlefields[p], Some(true))?;
                        let has_haste = data.keywords.iter().any(|k| k == "Haste");
                        if let Some(c) = self.manager.card_mut(cid) {
                            c.summoning_sick = !has_haste;
                        }
                        events.push(GameEvent::new("summon", "Cast Creature"));
                    }
                    _ => {}
                }
            }
            GameAction::AttackTarget { attacker, .. } => {
                let power = match self.manager.card(attacker).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.power,
                    _ => 0,
                };
                if let Some(c) = self.manager.card_mut(attacker) {
                    c.tapped = true;
                }
                self.life[opp] -= power;
                events.push(GameEvent::new("combat", format!("Creature attacks for {}", power)));
            }
            GameAction::EndTurn => {
                self.turn = opp;
                self.turn_number += 1;
                self.start_turn();
            }
            _ => return Err(EngineError::InvalidAction("unsupported MTG action".into())),
        }

        if self.life[opp] <= 0 {
            self.finish(p, format!("Player {} reduced opponent to {} life!", p, self.life[opp]));
        } else if self.turn_number >= 40 {
            let w = if self.life[0] >= self.life[1] { 0 } else { 1 };
            self.finish(w, "Turn limit reached".into());
        }
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Magic: The Gathering | Life: {}-{} | Mana: {:?} | Turn {}",
            self.life[0], self.life[1], self.mana_pool, self.turn_number
        )
    }
}

// ============================================================================
// 2. POKÉMON TCG
// ============================================================================

#[derive(Debug, Clone)]
pub struct PokemonTcgGame {
    manager: CardManager,
    decks: [ContainerId; 2],
    hands: [ContainerId; 2],
    active: [ContainerId; 2],
    benches: [ContainerId; 2],
    prizes: [ContainerId; 2],
    discards: [ContainerId; 2],
    energy_attached_this_turn: bool,
    turn: usize,
    turn_number: usize,
    status: GameStatus,
}

impl PokemonTcgGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let mut decks = [ContainerId(0); 2];
        let mut hands = [ContainerId(0); 2];
        let mut active = [ContainerId(0); 2];
        let mut benches = [ContainerId(0); 2];
        let mut prizes = [ContainerId(0); 2];
        let mut discards = [ContainerId(0); 2];

        for p in 0..2 {
            decks[p] = manager.add_pile(format!("P{} Deck", p), Visibility::Hidden, Some(PlayerId(p)));
            hands[p] = manager.add_hand(format!("P{} Hand", p), PlayerId(p), 12);
            active[p] = manager.add_board_zone(format!("P{} Active", p), 1, Some(PlayerId(p)));
            benches[p] = manager.add_board_zone(format!("P{} Bench", p), 5, Some(PlayerId(p)));
            prizes[p] = manager.add_pile(format!("P{} Prizes", p), Visibility::Hidden, Some(PlayerId(p)));
            discards[p] = manager.add_pile(format!("P{} Discard", p), Visibility::Public, Some(PlayerId(p)));

            let _ = manager.spawn_tcg_starter_deck(TcgSystem::Pokemon, decks[p], PlayerId(p));
            let _ = manager.shuffle_container(decks[p]);
            let _ = manager.draw(decks[p], prizes[p], 3, Some(false)); // 3-prize quick match
            let _ = manager.draw(decks[p], hands[p], 7, Some(false));

            // Auto-place first Basic Pokémon as Active
            let basic = manager.cards_in(hands[p]).iter().copied().find(|&id| {
                matches!(
                    manager.card(id).map(|c| &c.kind),
                    Some(CardKind::Collectible(d)) if d.card_type == TcgCardType::PokemonBasic
                )
            });
            if let Some(bid) = basic {
                let _ = manager.move_card(bid, active[p], Some(true));
            }
        }

        Self {
            manager,
            decks,
            hands,
            active,
            benches,
            prizes,
            discards,
            energy_attached_this_turn: false,
            turn: 0,
            turn_number: 1,
            status: GameStatus::InProgress,
        }
    }
}

impl CardGame for PokemonTcgGame {
    fn id(&self) -> GameId {
        GameId::PokemonTcg
    }
    fn name(&self) -> &'static str {
        "Pokémon TCG"
    }
    fn category(&self) -> GameCategory {
        GameCategory::TradingCardGame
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
        let p = self.turn;
        let mut acts = Vec::new();
        let active_mon = self.manager.cards_in(self.active[p]).first().copied();

        for &cid in self.manager.cards_in(self.hands[p]) {
            if let Some(CardKind::Collectible(ref d)) = self.manager.card(cid).map(|c| &c.kind) {
                match d.card_type {
                    TcgCardType::PokemonBasic => {
                        if active_mon.is_none() || self.manager.cards_in(self.benches[p]).len() < 5 {
                            acts.push(GameAction::PlayCard(cid));
                        }
                    }
                    TcgCardType::Energy if !self.energy_attached_this_turn => {
                        if let Some(target) = active_mon {
                            acts.push(GameAction::AttachEnergy {
                                energy: cid,
                                target,
                            });
                        }
                    }
                    TcgCardType::Trainer => acts.push(GameAction::PlayCard(cid)),
                    _ => {}
                }
            }
        }

        if let Some(atk_id) = active_mon {
            if let Some(c) = self.manager.card(atk_id) {
                if let CardKind::Collectible(ref d) = c.kind {
                    if c.counter("energy") >= d.cost as i32 {
                        acts.push(GameAction::AttackTarget {
                            attacker: atk_id,
                            defender: self.manager.cards_in(self.active[1 - p]).first().copied(),
                        });
                    }
                }
            }
        }
        acts.push(GameAction::EndTurn);
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let p = self.turn;
        let opp = 1 - p;
        let mut events = Vec::new();
        match action {
            GameAction::PlayCard(cid) => {
                let ct = match self.manager.card(cid).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.card_type,
                    _ => return Err(EngineError::CardNotFound(cid)),
                };
                match ct {
                    TcgCardType::PokemonBasic => {
                        let dst = if self.manager.cards_in(self.active[p]).is_empty() {
                            self.active[p]
                        } else {
                            self.benches[p]
                        };
                        self.manager.move_card(cid, dst, Some(true))?;
                    }
                    TcgCardType::Trainer => {
                        if let Some(&act) = self.manager.cards_in(self.active[p]).first() {
                            if let Some(c) = self.manager.card_mut(act) {
                                let dmg = c.counter("damage");
                                c.add_counter("damage", -(dmg.min(30)));
                            }
                        }
                        self.manager.move_card(cid, self.discards[p], Some(true))?;
                    }
                    _ => {}
                }
            }
            GameAction::AttachEnergy { energy, target } => {
                self.manager.move_card(energy, self.discards[p], Some(true))?;
                if let Some(c) = self.manager.card_mut(target) {
                    c.add_counter("energy", 1);
                }
                self.energy_attached_this_turn = true;
                events.push(GameEvent::new("energy", "Attached 1 Energy"));
            }
            GameAction::AttackTarget { attacker, defender } => {
                let dmg = match self.manager.card(attacker).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.power,
                    _ => 0,
                };
                if let Some(def_id) = defender {
                    let ko = if let Some(c) = self.manager.card_mut(def_id) {
                        c.add_counter("damage", dmg);
                        let hp = match c.kind {
                            CardKind::Collectible(ref d) => d.toughness_or_hp,
                            _ => 0,
                        };
                        c.counter("damage") >= hp
                    } else {
                        false
                    };
                    if ko {
                        self.manager.move_card(def_id, self.discards[opp], Some(true))?;
                        let _ = self.manager.draw(self.prizes[p], self.hands[p], 1, Some(false));
                        // Promote bench Pokémon if available
                        if let Some(&next_mon) = self.manager.cards_in(self.benches[opp]).first() {
                            self.manager.move_card(next_mon, self.active[opp], Some(true))?;
                        }
                        events.push(GameEvent::new("ko", "Opponent Pokémon Knocked Out! Took Prize card."));
                        if self.manager.cards_in(self.prizes[p]).is_empty()
                            || self.manager.cards_in(self.active[opp]).is_empty()
                        {
                            self.status = GameStatus::Finished {
                                winners: vec![PlayerId(p)],
                                scores: vec![
                                    (3 - self.manager.cards_in(self.prizes[0]).len()) as i64,
                                    (3 - self.manager.cards_in(self.prizes[1]).len()) as i64,
                                ],
                                reason: format!("Player {} wins Pokémon TCG!", p),
                            };
                            return Ok(events);
                        }
                    }
                }
                // Attack ends turn in Pokémon TCG
                self.turn = opp;
                self.turn_number += 1;
                self.energy_attached_this_turn = false;
                let _ = self.manager.draw(self.decks[opp], self.hands[opp], 1, Some(false));
            }
            GameAction::EndTurn => {
                self.turn = opp;
                self.turn_number += 1;
                self.energy_attached_this_turn = false;
                let _ = self.manager.draw(self.decks[opp], self.hands[opp], 1, Some(false));
            }
            _ => return Err(EngineError::InvalidAction("unsupported Pokémon TCG action".into())),
        }

        if matches!(self.status, GameStatus::InProgress) && self.turn_number >= 40 {
            let p0 = 3 - self.manager.cards_in(self.prizes[0]).len() as i64;
            let p1 = 3 - self.manager.cards_in(self.prizes[1]).len() as i64;
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(if p0 >= p1 { 0 } else { 1 })],
                scores: vec![p0, p1],
                reason: "Pokémon TCG turn cap reached".into(),
            };
        }
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Pokémon TCG | Prizes Left: {}-{} | Turn {}",
            self.manager.cards_in(self.prizes[0]).len(),
            self.manager.cards_in(self.prizes[1]).len(),
            self.turn_number
        )
    }
}

// ============================================================================
// 3. YU-GI-OH!
// ============================================================================

#[derive(Debug, Clone)]
pub struct YuGiOhGame {
    manager: CardManager,
    decks: [ContainerId; 2],
    hands: [ContainerId; 2],
    monsters: [ContainerId; 2],
    spell_traps: [ContainerId; 2],
    graveyards: [ContainerId; 2],
    lp: [i32; 2],
    normal_summoned_this_turn: bool,
    turn: usize,
    turn_number: usize,
    status: GameStatus,
}

impl YuGiOhGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let mut decks = [ContainerId(0); 2];
        let mut hands = [ContainerId(0); 2];
        let mut monsters = [ContainerId(0); 2];
        let mut spell_traps = [ContainerId(0); 2];
        let mut graveyards = [ContainerId(0); 2];

        for p in 0..2 {
            decks[p] = manager.add_pile(format!("P{} Deck", p), Visibility::Hidden, Some(PlayerId(p)));
            hands[p] = manager.add_hand(format!("P{} Hand", p), PlayerId(p), 10);
            monsters[p] = manager.add_board_zone(format!("P{} Monsters", p), 5, Some(PlayerId(p)));
            spell_traps[p] = manager.add_board_zone(format!("P{} Spell/Trap", p), 5, Some(PlayerId(p)));
            graveyards[p] = manager.add_pile(format!("P{} Graveyard", p), Visibility::Public, Some(PlayerId(p)));
            let _ = manager.spawn_tcg_starter_deck(TcgSystem::YuGiOh, decks[p], PlayerId(p));
            let _ = manager.shuffle_container(decks[p]);
            let _ = manager.draw(decks[p], hands[p], 5, Some(false));
        }

        Self {
            manager,
            decks,
            hands,
            monsters,
            spell_traps,
            graveyards,
            lp: [8000, 8000],
            normal_summoned_this_turn: false,
            turn: 0,
            turn_number: 1,
            status: GameStatus::InProgress,
        }
    }
}

impl CardGame for YuGiOhGame {
    fn id(&self) -> GameId {
        GameId::YuGiOh
    }
    fn name(&self) -> &'static str {
        "Yu-Gi-Oh!"
    }
    fn category(&self) -> GameCategory {
        GameCategory::TradingCardGame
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
        let p = self.turn;
        let opp = 1 - p;
        let mut acts = Vec::new();
        for &cid in self.manager.cards_in(self.hands[p]) {
            if let Some(CardKind::Collectible(ref d)) = self.manager.card(cid).map(|c| &c.kind) {
                match d.card_type {
                    TcgCardType::Monster if !self.normal_summoned_this_turn => {
                        let need_tribute = d.level >= 5;
                        if !need_tribute || !self.manager.cards_in(self.monsters[p]).is_empty() {
                            acts.push(GameAction::PlayToSlot {
                                card: cid,
                                slot: 0,
                                defense_pos: false,
                            });
                        }
                    }
                    TcgCardType::Spell | TcgCardType::Trap => acts.push(GameAction::PlayCard(cid)),
                    _ => {}
                }
            }
        }
        if self.turn_number > 1 {
            let opp_mon = self.manager.cards_in(self.monsters[opp]).first().copied();
            for &cid in self.manager.cards_in(self.monsters[p]) {
                if let Some(c) = self.manager.card(cid) {
                    if !c.tapped && !c.defense_position {
                        acts.push(GameAction::AttackTarget {
                            attacker: cid,
                            defender: opp_mon,
                        });
                    }
                }
            }
        }
        acts.push(GameAction::EndTurn);
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let p = self.turn;
        let opp = 1 - p;
        match action {
            GameAction::PlayToSlot {
                card, defense_pos, ..
            } => {
                let level = match self.manager.card(card).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.level,
                    _ => 0,
                };
                if level >= 5 {
                    if let Some(&trib) = self.manager.cards_in(self.monsters[p]).first() {
                        self.manager.move_card(trib, self.graveyards[p], Some(true))?;
                    }
                }
                self.manager.move_card(card, self.monsters[p], Some(true))?;
                if let Some(c) = self.manager.card_mut(card) {
                    c.defense_position = defense_pos;
                }
                self.normal_summoned_this_turn = true;
            }
            GameAction::PlayCard(cid) => {
                let ct = match self.manager.card(cid).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.card_type,
                    _ => return Err(EngineError::CardNotFound(cid)),
                };
                if ct == TcgCardType::Spell {
                    // Dark Hole wipes all monsters
                    let m0: Vec<CardId> = self.manager.cards_in(self.monsters[0]).to_vec();
                    let m1: Vec<CardId> = self.manager.cards_in(self.monsters[1]).to_vec();
                    let _ = self.manager.move_cards(&m0, self.graveyards[0], Some(true));
                    let _ = self.manager.move_cards(&m1, self.graveyards[1], Some(true));
                    self.manager.move_card(cid, self.graveyards[p], Some(true))?;
                } else {
                    self.manager.move_card(cid, self.spell_traps[p], Some(false))?;
                }
            }
            GameAction::AttackTarget { attacker, defender } => {
                let atk = match self.manager.card(attacker).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.power,
                    _ => 0,
                };
                if let Some(c) = self.manager.card_mut(attacker) {
                    c.tapped = true;
                }
                match defender {
                    None => self.lp[opp] -= atk,
                    Some(def_id) => {
                        let def_atk = match self.manager.card(def_id).map(|c| &c.kind) {
                            Some(CardKind::Collectible(d)) => d.power,
                            _ => 0,
                        };
                        if atk > def_atk {
                            self.lp[opp] -= atk - def_atk;
                            self.manager.move_card(def_id, self.graveyards[opp], Some(true))?;
                        } else if def_atk > atk {
                            self.lp[p] -= def_atk - atk;
                            self.manager.move_card(attacker, self.graveyards[p], Some(true))?;
                        } else {
                            self.manager.move_card(attacker, self.graveyards[p], Some(true))?;
                            self.manager.move_card(def_id, self.graveyards[opp], Some(true))?;
                        }
                    }
                }
            }
            GameAction::EndTurn => {
                self.turn = opp;
                self.turn_number += 1;
                self.normal_summoned_this_turn = false;
                let mons: Vec<CardId> = self.manager.cards_in(self.monsters[opp]).to_vec();
                for m in mons {
                    if let Some(c) = self.manager.card_mut(m) {
                        c.tapped = false;
                    }
                }
                let _ = self.manager.draw(self.decks[opp], self.hands[opp], 1, Some(false));
            }
            _ => return Err(EngineError::InvalidAction("unsupported Yu-Gi-Oh! action".into())),
        }

        if self.lp[0] <= 0 || self.lp[1] <= 0 || self.turn_number >= 40 {
            let winner = if self.lp[0] >= self.lp[1] { 0 } else { 1 };
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(winner)],
                scores: vec![self.lp[0] as i64, self.lp[1] as i64],
                reason: format!("Duel ended! LP: {} vs {}", self.lp[0], self.lp[1]),
            };
        }
        Ok(vec![GameEvent::new("yugioh", "Duel updated")])
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!("Yu-Gi-Oh! | LP: {}-{} | Turn {}", self.lp[0], self.lp[1], self.turn_number)
    }
}

// ============================================================================
// 4. HEARTHSTONE
// ============================================================================

#[derive(Debug, Clone)]
pub struct HearthstoneGame {
    manager: CardManager,
    decks: [ContainerId; 2],
    hands: [ContainerId; 2],
    boards: [ContainerId; 2],
    graveyards: [ContainerId; 2],
    hp: [i32; 2],
    max_mana: [u8; 2],
    cur_mana: [u8; 2],
    hero_power_used: bool,
    turn: usize,
    turn_number: usize,
    status: GameStatus,
}

impl HearthstoneGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let mut decks = [ContainerId(0); 2];
        let mut hands = [ContainerId(0); 2];
        let mut boards = [ContainerId(0); 2];
        let mut graveyards = [ContainerId(0); 2];

        for p in 0..2 {
            decks[p] = manager.add_pile(format!("P{} Deck", p), Visibility::Hidden, Some(PlayerId(p)));
            hands[p] = manager.add_hand(format!("P{} Hand", p), PlayerId(p), 10);
            boards[p] = manager.add_board_zone(format!("P{} Board", p), 7, Some(PlayerId(p)));
            graveyards[p] = manager.add_pile(format!("P{} Grave", p), Visibility::Public, Some(PlayerId(p)));
            let _ = manager.spawn_tcg_starter_deck(TcgSystem::Hearthstone, decks[p], PlayerId(p));
            let _ = manager.shuffle_container(decks[p]);
            let _ = manager.draw(decks[p], hands[p], if p == 0 { 3 } else { 4 }, Some(false));
        }

        Self {
            manager,
            decks,
            hands,
            boards,
            graveyards,
            hp: [30, 30],
            max_mana: [1, 0],
            cur_mana: [1, 0],
            hero_power_used: false,
            turn: 0,
            turn_number: 1,
            status: GameStatus::InProgress,
        }
    }
}

impl CardGame for HearthstoneGame {
    fn id(&self) -> GameId {
        GameId::Hearthstone
    }
    fn name(&self) -> &'static str {
        "Hearthstone"
    }
    fn category(&self) -> GameCategory {
        GameCategory::TradingCardGame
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
        let p = self.turn;
        let opp = 1 - p;
        let mut acts = Vec::new();
        for &cid in self.manager.cards_in(self.hands[p]) {
            if let Some(CardKind::Collectible(ref d)) = self.manager.card(cid).map(|c| &c.kind) {
                if d.cost <= self.cur_mana[p] {
                    acts.push(GameAction::PlayCard(cid));
                }
            }
        }
        if !self.hero_power_used && self.cur_mana[p] >= 2 {
            acts.push(GameAction::UseHeroPower);
        }
        // Check Taunt on opponent board
        let taunt = self.manager.cards_in(self.boards[opp]).iter().copied().find(|&id| {
            matches!(
                self.manager.card(id).map(|c| &c.kind),
                Some(CardKind::Collectible(d)) if d.keywords.iter().any(|k| k == "Taunt")
            )
        });
        for &cid in self.manager.cards_in(self.boards[p]) {
            if let Some(c) = self.manager.card(cid) {
                if !c.tapped && !c.summoning_sick {
                    acts.push(GameAction::AttackTarget {
                        attacker: cid,
                        defender: taunt,
                    });
                }
            }
        }
        acts.push(GameAction::EndTurn);
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let p = self.turn;
        let opp = 1 - p;
        match action {
            GameAction::PlayCard(cid) => {
                let d = match self.manager.card(cid).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.clone(),
                    _ => return Err(EngineError::CardNotFound(cid)),
                };
                if d.cost > self.cur_mana[p] {
                    return Err(EngineError::InsufficientResources("not enough mana".into()));
                }
                self.cur_mana[p] -= d.cost;
                if d.card_type == TcgCardType::Spell {
                    self.hp[opp] -= d.power;
                    self.manager.move_card(cid, self.graveyards[p], Some(true))?;
                } else {
                    self.manager.move_card(cid, self.boards[p], Some(true))?;
                    if let Some(c) = self.manager.card_mut(cid) {
                        c.summoning_sick = true;
                    }
                    if d.keywords.iter().any(|k| k == "Battlecry:Damage1") {
                        self.hp[opp] -= 1;
                    }
                }
            }
            GameAction::UseHeroPower => {
                self.cur_mana[p] -= 2;
                self.hero_power_used = true;
                self.hp[opp] -= 1; // Mage Fireblast
            }
            GameAction::AttackTarget { attacker, defender } => {
                let atk = match self.manager.card(attacker).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.power,
                    _ => 0,
                };
                if let Some(c) = self.manager.card_mut(attacker) {
                    c.tapped = true;
                }
                match defender {
                    None => self.hp[opp] -= atk,
                    Some(def_id) => {
                        let def_atk = match self.manager.card(def_id).map(|c| &c.kind) {
                            Some(CardKind::Collectible(d)) => d.power,
                            _ => 0,
                        };
                        let def_dead = if let Some(c) = self.manager.card_mut(def_id) {
                            c.add_counter("damage", atk);
                            let hp = match c.kind {
                                CardKind::Collectible(ref d) => d.toughness_or_hp,
                                _ => 0,
                            };
                            c.counter("damage") >= hp
                        } else {
                            false
                        };
                        let atk_dead = if let Some(c) = self.manager.card_mut(attacker) {
                            c.add_counter("damage", def_atk);
                            let hp = match c.kind {
                                CardKind::Collectible(ref d) => d.toughness_or_hp,
                                _ => 0,
                            };
                            c.counter("damage") >= hp
                        } else {
                            false
                        };
                        if def_dead {
                            self.manager.move_card(def_id, self.graveyards[opp], Some(true))?;
                        }
                        if atk_dead {
                            self.manager.move_card(attacker, self.graveyards[p], Some(true))?;
                        }
                    }
                }
            }
            GameAction::EndTurn => {
                self.turn = opp;
                self.turn_number += 1;
                self.max_mana[opp] = (self.max_mana[opp] + 1).min(10);
                self.cur_mana[opp] = self.max_mana[opp];
                self.hero_power_used = false;
                let minions: Vec<CardId> = self.manager.cards_in(self.boards[opp]).to_vec();
                for m in minions {
                    if let Some(c) = self.manager.card_mut(m) {
                        c.tapped = false;
                        c.summoning_sick = false;
                    }
                }
                let _ = self.manager.draw(self.decks[opp], self.hands[opp], 1, Some(false));
            }
            _ => return Err(EngineError::InvalidAction("unsupported Hearthstone action".into())),
        }

        if self.hp[0] <= 0 || self.hp[1] <= 0 || self.turn_number >= 40 {
            let winner = if self.hp[0] >= self.hp[1] { 0 } else { 1 };
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(winner)],
                scores: vec![self.hp[0] as i64, self.hp[1] as i64],
                reason: format!("Hearthstone match ended ({} vs {} HP)", self.hp[0], self.hp[1]),
            };
        }
        Ok(vec![GameEvent::new("hearthstone", "Board updated")])
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Hearthstone | HP: {}-{} | Mana: {}/{} | Turn {}",
            self.hp[0], self.hp[1], self.cur_mana[self.turn], self.max_mana[self.turn], self.turn_number
        )
    }
}

// ============================================================================
// 5. MARVEL SNAP (6 turns, 3 Locations, Energy 1-6, Snap Cubes)
// ============================================================================

#[derive(Debug, Clone)]
pub struct MarvelSnapGame {
    manager: CardManager,
    decks: [ContainerId; 2],
    hands: [ContainerId; 2],
    locations: [[ContainerId; 3]; 2], // [player][location 0..3]
    energy: [u8; 2],
    turn_number: u8, // 1..=6
    active_player: usize,
    cubes: u8,
    status: GameStatus,
}

impl MarvelSnapGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let mut decks = [ContainerId(0); 2];
        let mut hands = [ContainerId(0); 2];
        let mut locations = [[ContainerId(0); 3]; 2];

        for p in 0..2 {
            decks[p] = manager.add_pile(format!("P{} Deck", p), Visibility::Hidden, Some(PlayerId(p)));
            hands[p] = manager.add_hand(format!("P{} Hand", p), PlayerId(p), 7);
            for loc in 0..3 {
                locations[p][loc] = manager.add_board_zone(format!("P{} Loc {}", p, loc + 1), 4, Some(PlayerId(p)));
            }
            let _ = manager.spawn_tcg_starter_deck(TcgSystem::MarvelSnap, decks[p], PlayerId(p));
            let _ = manager.shuffle_container(decks[p]);
            let _ = manager.draw(decks[p], hands[p], 4, Some(false));
        }

        Self {
            manager,
            decks,
            hands,
            locations,
            energy: [1, 1],
            turn_number: 1,
            active_player: 0,
            cubes: 2,
            status: GameStatus::InProgress,
        }
    }

    pub fn location_power(&self, player: usize, loc: usize) -> i32 {
        let cards = self.manager.cards_in(self.locations[player][loc]);
        let mut total = 0i32;
        let mut double = false;
        for &cid in cards {
            if let Some(CardKind::Collectible(ref d)) = self.manager.card(cid).map(|c| &c.kind) {
                total += d.power;
                if d.keywords.iter().any(|k| k == "Ongoing:FullLocation+3") && cards.len() == 4 {
                    total += 3;
                }
                if d.keywords.iter().any(|k| k == "OnReveal:Mid+3") && loc == 1 {
                    total += 3;
                }
                if d.keywords.iter().any(|k| k == "Ongoing:DoublePower") {
                    double = true;
                }
            }
        }
        if double {
            total *= 2;
        }
        total
    }

    fn resolve_match(&mut self) {
        let mut p0_locs = 0;
        let mut p1_locs = 0;
        let mut p0_total = 0;
        let mut p1_total = 0;
        for loc in 0..3 {
            let a = self.location_power(0, loc);
            let b = self.location_power(1, loc);
            p0_total += a;
            p1_total += b;
            if a > b {
                p0_locs += 1;
            } else if b > a {
                p1_locs += 1;
            }
        }
        let winner = if p0_locs > p1_locs || (p0_locs == p1_locs && p0_total >= p1_total) {
            0
        } else {
            1
        };
        self.status = GameStatus::Finished {
            winners: vec![PlayerId(winner)],
            scores: vec![p0_total as i64, p1_total as i64],
            reason: format!(
                "Locations won {}-{} (Total Power {}-{}, {} Cubes)",
                p0_locs, p1_locs, p0_total, p1_total, self.cubes
            ),
        };
    }
}

impl CardGame for MarvelSnapGame {
    fn id(&self) -> GameId {
        GameId::MarvelSnap
    }
    fn name(&self) -> &'static str {
        "Marvel Snap"
    }
    fn category(&self) -> GameCategory {
        GameCategory::TradingCardGame
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(self.active_player))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        let p = self.active_player;
        let mut acts = Vec::new();
        for &cid in self.manager.cards_in(self.hands[p]) {
            if let Some(CardKind::Collectible(ref d)) = self.manager.card(cid).map(|c| &c.kind) {
                if d.cost <= self.energy[p] {
                    for loc in 0..3 {
                        if self.manager.cards_in(self.locations[p][loc]).len() < 4 {
                            acts.push(GameAction::PlayToSlot {
                                card: cid,
                                slot: loc,
                                defense_pos: false,
                            });
                        }
                    }
                }
            }
        }
        if self.cubes < 8 {
            acts.push(GameAction::Snap);
        }
        acts.push(GameAction::EndTurn);
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let p = self.active_player;
        match action {
            GameAction::PlayToSlot { card, slot, .. } => {
                let cost = match self.manager.card(card).map(|c| &c.kind) {
                    Some(CardKind::Collectible(d)) => d.cost,
                    _ => return Err(EngineError::CardNotFound(card)),
                };
                if cost > self.energy[p] {
                    return Err(EngineError::InsufficientResources("not enough energy".into()));
                }
                self.energy[p] -= cost;
                self.manager.move_card(card, self.locations[p][slot], Some(true))?;
            }
            GameAction::Snap => {
                self.cubes = (self.cubes * 2).min(8);
            }
            GameAction::EndTurn => {
                if self.active_player == 0 {
                    self.active_player = 1;
                } else {
                    self.active_player = 0;
                    if self.turn_number >= 6 {
                        self.resolve_match();
                    } else {
                        self.turn_number += 1;
                        self.energy = [self.turn_number, self.turn_number];
                        let _ = self.manager.draw(self.decks[0], self.hands[0], 1, Some(false));
                        let _ = self.manager.draw(self.decks[1], self.hands[1], 1, Some(false));
                    }
                }
            }
            _ => return Err(EngineError::InvalidAction("unsupported Marvel Snap action".into())),
        }
        Ok(vec![GameEvent::new("snap", "Turn updated")])
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Marvel Snap | Turn {}/6 | Cubes: {} | Loc Power: ({}-{}, {}-{}, {}-{})",
            self.turn_number,
            self.cubes,
            self.location_power(0, 0),
            self.location_power(1, 0),
            self.location_power(0, 1),
            self.location_power(1, 1),
            self.location_power(0, 2),
            self.location_power(1, 2),
        )
    }
}
