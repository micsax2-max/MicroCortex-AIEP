use std::collections::HashMap;

use super::assets::AssetCatalog;
use super::card::{
    Card, CardId, CardKind, ContainerId, ExplodingKittenKind, Phase10Color, Phase10Value,
    PlayerId, Rank, Suit, TcgCardData, TcgCardType, TcgSystem, TileColor, UnoColor, UnoValue,
};
use super::container::{CardContainer, ContainerKind, HandLayout, PileLayout, Visibility};
use super::error::EngineError;
use super::history::HistoryElement;
use super::rng::Rng;

/// Central coordinator for all cards, containers, deck factories, layout transforms,
/// and undo/redo history (ported from Godot `card-framework/card_manager.gd`).
#[derive(Debug, Clone)]
pub struct CardManager {
    next_card_id: u64,
    next_container_id: u64,
    pub card_width: f32,
    pub card_height: f32,
    pub assets: AssetCatalog,
    pub cards: HashMap<CardId, Card>,
    pub containers: HashMap<ContainerId, CardContainer>,
    pub history: Vec<HistoryElement>,
    pub redo_stack: Vec<HistoryElement>,
    pub rng: Rng,
}

impl CardManager {
    pub fn new(seed: u64) -> Self {
        Self {
            next_card_id: 1,
            next_container_id: 1,
            card_width: 150.0,
            card_height: 210.0,
            assets: AssetCatalog::default_local(),
            cards: HashMap::new(),
            containers: HashMap::new(),
            history: Vec::new(),
            redo_stack: Vec::new(),
            rng: Rng::from_seed(seed),
        }
    }

    pub fn create_container(&mut self, mut container: CardContainer) -> ContainerId {
        let id = ContainerId(self.next_container_id);
        self.next_container_id += 1;
        container.id = id;
        self.containers.insert(id, container);
        id
    }

    pub fn add_pile(
        &mut self,
        name: impl Into<String>,
        visibility: Visibility,
        owner: Option<PlayerId>,
    ) -> ContainerId {
        let mut c = CardContainer::new(
            ContainerId(0),
            name,
            ContainerKind::Pile(PileLayout::default()),
            visibility,
        );
        c.owner = owner;
        self.create_container(c)
    }

    pub fn add_hand(
        &mut self,
        name: impl Into<String>,
        owner: PlayerId,
        max_hand_size: usize,
    ) -> ContainerId {
        let layout = HandLayout {
            max_hand_size,
            ..HandLayout::default()
        };
        let c = CardContainer::new(
            ContainerId(0),
            name,
            ContainerKind::Hand(layout),
            Visibility::OwnerOnly,
        )
        .with_owner(owner);
        self.create_container(c)
    }

    pub fn add_tableau(&mut self, name: impl Into<String>, offset_px: f32) -> ContainerId {
        let layout = PileLayout {
            direction: super::container::PileDirection::Down,
            offset_px,
            face_down_offset_px: offset_px * 0.45,
            max_stack_display: 52,
        };
        let c = CardContainer::new(
            ContainerId(0),
            name,
            ContainerKind::Tableau(layout),
            Visibility::Public,
        );
        self.create_container(c)
    }

    pub fn add_board_zone(
        &mut self,
        name: impl Into<String>,
        columns: usize,
        owner: Option<PlayerId>,
    ) -> ContainerId {
        let mut c = CardContainer::new(
            ContainerId(0),
            name,
            ContainerKind::BoardZone {
                columns,
                slot_spacing_x: self.card_width + 16.0,
                slot_spacing_y: self.card_height + 16.0,
            },
            Visibility::Public,
        );
        c.owner = owner;
        self.create_container(c)
    }

    pub fn create_card(
        &mut self,
        name: impl Into<String>,
        kind: CardKind,
        target: ContainerId,
        face_up: Option<bool>,
    ) -> Result<CardId, EngineError> {
        let default_face = self
            .containers
            .get(&target)
            .ok_or(EngineError::ContainerNotFound(target))?
            .face_up_default;

        let id = CardId(self.next_card_id);
        self.next_card_id += 1;

        let mut card = Card::new(id, name, kind);
        card.face_up = face_up.unwrap_or(default_face);
        card.back_asset = Some(self.assets.card_back(0));
        if let CardKind::Standard { suit, rank } = card.kind {
            card.front_asset = Some(self.assets.standard_card_front(suit, rank));
        }
        card.container = Some(target);
        card.transform.width = self.card_width;
        card.transform.height = self.card_height;

        self.cards.insert(id, card);
        if let Some(c) = self.containers.get_mut(&target) {
            c.cards.push(id);
        }
        self.sync_transforms(target);
        Ok(id)
    }

    pub fn card(&self, id: CardId) -> Option<&Card> {
        self.cards.get(&id)
    }

    pub fn card_mut(&mut self, id: CardId) -> Option<&mut Card> {
        self.cards.get_mut(&id)
    }

    pub fn container(&self, id: ContainerId) -> Option<&CardContainer> {
        self.containers.get(&id)
    }

    pub fn container_mut(&mut self, id: ContainerId) -> Option<&mut CardContainer> {
        self.containers.get_mut(&id)
    }

    pub fn cards_in(&self, container: ContainerId) -> &[CardId] {
        self.containers
            .get(&container)
            .map(|c| c.cards.as_slice())
            .unwrap_or(&[])
    }

    pub fn shuffle_container(&mut self, container: ContainerId) -> Result<(), EngineError> {
        let c = self
            .containers
            .get_mut(&container)
            .ok_or(EngineError::ContainerNotFound(container))?;
        self.rng.shuffle(&mut c.cards);
        self.sync_transforms(container);
        Ok(())
    }

    /// Moves one or more cards from their current container to `to`, recording an undo entry.
    pub fn move_cards(
        &mut self,
        card_ids: &[CardId],
        to: ContainerId,
        face_up: Option<bool>,
    ) -> Result<(), EngineError> {
        if card_ids.is_empty() {
            return Ok(());
        }
        let target = self
            .containers
            .get(&to)
            .ok_or(EngineError::ContainerNotFound(to))?;
        let target_default_face = target.face_up_default;

        // Check source container and original indices
        let mut from_container: Option<ContainerId> = None;
        let mut from_indices = Vec::with_capacity(card_ids.len());
        let mut prev_face_up = Vec::with_capacity(card_ids.len());
        let mut new_face_up = Vec::with_capacity(card_ids.len());

        for (idx, &cid) in card_ids.iter().enumerate() {
            let card = self.cards.get(&cid).ok_or(EngineError::CardNotFound(cid))?;
            if idx == 0 {
                from_container = card.container;
            }
            prev_face_up.push(card.face_up);
            new_face_up.push(face_up.unwrap_or(target_default_face));
            if let Some(src_id) = card.container {
                let src = self
                    .containers
                    .get(&src_id)
                    .ok_or(EngineError::ContainerNotFound(src_id))?;
                let pos = src
                    .cards
                    .iter()
                    .position(|&x| x == cid)
                    .ok_or(EngineError::CardNotInContainer {
                        card: cid,
                        container: src_id,
                    })?;
                from_indices.push(pos);
            }
        }

        // Remove from source container(s)
        for &cid in card_ids {
            if let Some(src_id) = self.cards.get(&cid).and_then(|c| c.container) {
                if let Some(src) = self.containers.get_mut(&src_id) {
                    src.cards.retain(|&x| x != cid);
                }
            }
        }

        // Add to destination
        if let Some(dst) = self.containers.get_mut(&to) {
            for &cid in card_ids {
                dst.cards.push(cid);
            }
        }

        // Update card states
        for (i, &cid) in card_ids.iter().enumerate() {
            if let Some(card) = self.cards.get_mut(&cid) {
                card.container = Some(to);
                card.face_up = new_face_up[i];
            }
        }

        if let Some(src_id) = from_container {
            self.sync_transforms(src_id);
        }
        self.sync_transforms(to);

        self.history.push(HistoryElement {
            from: from_container,
            to,
            cards: card_ids.to_vec(),
            from_indices,
            prev_face_up,
            new_face_up,
        });
        self.redo_stack.clear();
        Ok(())
    }

    pub fn move_card(
        &mut self,
        card_id: CardId,
        to: ContainerId,
        face_up: Option<bool>,
    ) -> Result<(), EngineError> {
        self.move_cards(&[card_id], to, face_up)
    }

    /// Draws up to `count` cards from the top of `from` to `to`.
    pub fn draw(
        &mut self,
        from: ContainerId,
        to: ContainerId,
        count: usize,
        face_up: Option<bool>,
    ) -> Result<Vec<CardId>, EngineError> {
        let available: Vec<CardId> = {
            let src = self
                .containers
                .get(&from)
                .ok_or(EngineError::ContainerNotFound(from))?;
            let take = count.min(src.cards.len());
            src.cards[src.cards.len() - take..].iter().rev().copied().collect()
        };
        if !available.is_empty() {
            self.move_cards(&available, to, face_up)?;
        }
        Ok(available)
    }

    /// Reverses the last recorded card movement with exact index restoration.
    pub fn undo(&mut self) -> Result<HistoryElement, EngineError> {
        let elem = self.history.pop().ok_or(EngineError::NothingToUndo)?;

        // Remove from `elem.to`
        if let Some(dst) = self.containers.get_mut(&elem.to) {
            dst.cards.retain(|c| !elem.cards.contains(c));
        }

        // Restore into `elem.from` at original indices (sorted ascending)
        if let Some(src_id) = elem.from {
            let mut pairs: Vec<(usize, CardId)> = elem
                .from_indices
                .iter()
                .copied()
                .zip(elem.cards.iter().copied())
                .collect();
            pairs.sort_by_key(|&(idx, _)| idx);

            if let Some(src) = self.containers.get_mut(&src_id) {
                for (idx, cid) in pairs {
                    let insert_at = idx.min(src.cards.len());
                    src.cards.insert(insert_at, cid);
                }
            }
        }

        for (i, &cid) in elem.cards.iter().enumerate() {
            if let Some(card) = self.cards.get_mut(&cid) {
                card.container = elem.from;
                if let Some(&was_up) = elem.prev_face_up.get(i) {
                    card.face_up = was_up;
                }
            }
        }

        self.sync_transforms(elem.to);
        if let Some(src_id) = elem.from {
            self.sync_transforms(src_id);
        }

        self.redo_stack.push(elem.clone());
        Ok(elem)
    }

    /// Re-applies the most recently undone movement.
    pub fn redo(&mut self) -> Result<HistoryElement, EngineError> {
        let elem = self.redo_stack.pop().ok_or(EngineError::NothingToRedo)?;
        if let Some(src_id) = elem.from {
            if let Some(src) = self.containers.get_mut(&src_id) {
                src.cards.retain(|c| !elem.cards.contains(c));
            }
        }
        if let Some(dst) = self.containers.get_mut(&elem.to) {
            for &cid in &elem.cards {
                dst.cards.push(cid);
            }
        }
        for (i, &cid) in elem.cards.iter().enumerate() {
            if let Some(card) = self.cards.get_mut(&cid) {
                card.container = Some(elem.to);
                if let Some(&is_up) = elem.new_face_up.get(i) {
                    card.face_up = is_up;
                }
            }
        }
        self.sync_transforms(elem.to);
        if let Some(src_id) = elem.from {
            self.sync_transforms(src_id);
        }
        self.history.push(elem.clone());
        Ok(elem)
    }

    /// Recomputes 2D card transforms for a container (fan curves, pile offsets, grid slots).
    pub fn sync_transforms(&mut self, container_id: ContainerId) {
        let transforms = match self.containers.get(&container_id) {
            Some(c) => c.compute_transforms(self.card_width, self.card_height),
            None => return,
        };
        for (cid, tf) in transforms {
            if let Some(card) = self.cards.get_mut(&cid) {
                card.transform = tf;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Deck Factory Presets (covering all 7 game categories)
    // -----------------------------------------------------------------------

    /// Standard 52-card deck(s), optionally with jokers per deck.
    pub fn spawn_standard_decks(
        &mut self,
        target: ContainerId,
        num_decks: usize,
        jokers_per_deck: usize,
    ) -> Result<Vec<CardId>, EngineError> {
        let mut ids = Vec::with_capacity(num_decks * (52 + jokers_per_deck));
        for _ in 0..num_decks {
            for suit in Suit::ALL {
                for rank in Rank::ALL {
                    let name = format!("{}_{}", rank.label(), suit.asset_slug());
                    let id = self.create_card(
                        name,
                        CardKind::Standard { suit, rank },
                        target,
                        Some(false),
                    )?;
                    ids.push(id);
                }
            }
            for j in 0..jokers_per_deck {
                let colored = j % 2 == 0;
                let id = self.create_card(
                    if colored { "Joker_Red" } else { "Joker_Black" },
                    CardKind::Joker { colored },
                    target,
                    Some(false),
                )?;
                ids.push(id);
            }
        }
        Ok(ids)
    }

    /// Stripped standard deck (e.g., Euchre 9..A = 24, Skat/Belote 7..A = 32, Durak 6..A = 36, Pinochle 2x 9..A = 48).
    pub fn spawn_stripped_deck(
        &mut self,
        target: ContainerId,
        min_rank: Rank,
        copies: usize,
    ) -> Result<Vec<CardId>, EngineError> {
        let mut ids = Vec::new();
        for _ in 0..copies {
            for suit in Suit::ALL {
                for rank in Rank::ALL {
                    if rank >= min_rank {
                        let name = format!("{}_{}", rank.label(), suit.asset_slug());
                        let id = self.create_card(
                            name,
                            CardKind::Standard { suit, rank },
                            target,
                            Some(false),
                        )?;
                        ids.push(id);
                    }
                }
            }
        }
        Ok(ids)
    }

    /// Official 108-card Uno deck.
    pub fn spawn_uno_deck(&mut self, target: ContainerId) -> Result<Vec<CardId>, EngineError> {
        let mut ids = Vec::with_capacity(108);
        let colors = [
            UnoColor::Red,
            UnoColor::Yellow,
            UnoColor::Green,
            UnoColor::Blue,
        ];
        for color in colors {
            ids.push(self.create_card(
                format!("{:?}_0", color),
                CardKind::Uno {
                    color,
                    value: UnoValue::Number(0),
                },
                target,
                Some(false),
            )?);
            for n in 1..=9 {
                for _ in 0..2 {
                    ids.push(self.create_card(
                        format!("{:?}_{}", color, n),
                        CardKind::Uno {
                            color,
                            value: UnoValue::Number(n),
                        },
                        target,
                        Some(false),
                    )?);
                }
            }
            for action in [UnoValue::Skip, UnoValue::Reverse, UnoValue::DrawTwo] {
                for _ in 0..2 {
                    ids.push(self.create_card(
                        format!("{:?}_{:?}", color, action),
                        CardKind::Uno {
                            color,
                            value: action,
                        },
                        target,
                        Some(false),
                    )?);
                }
            }
        }
        for _ in 0..4 {
            ids.push(self.create_card(
                "Wild",
                CardKind::Uno {
                    color: UnoColor::Wild,
                    value: UnoValue::Wild,
                },
                target,
                Some(false),
            )?);
            ids.push(self.create_card(
                "Wild_Draw4",
                CardKind::Uno {
                    color: UnoColor::Wild,
                    value: UnoValue::WildDrawFour,
                },
                target,
                Some(false),
            )?);
        }
        Ok(ids)
    }

    /// Official 108-card Phase 10 deck.
    pub fn spawn_phase10_deck(&mut self, target: ContainerId) -> Result<Vec<CardId>, EngineError> {
        let mut ids = Vec::with_capacity(108);
        let colors = [
            Phase10Color::Red,
            Phase10Color::Blue,
            Phase10Color::Green,
            Phase10Color::Yellow,
        ];
        for color in colors {
            for n in 1..=12 {
                for _ in 0..2 {
                    ids.push(self.create_card(
                        format!("P10_{:?}_{}", color, n),
                        CardKind::Phase10 {
                            color,
                            value: Phase10Value::Number(n),
                        },
                        target,
                        Some(false),
                    )?);
                }
            }
        }
        for _ in 0..8 {
            ids.push(self.create_card(
                "P10_Wild",
                CardKind::Phase10 {
                    color: Phase10Color::Wild,
                    value: Phase10Value::Wild,
                },
                target,
                Some(false),
            )?);
        }
        for _ in 0..4 {
            ids.push(self.create_card(
                "P10_Skip",
                CardKind::Phase10 {
                    color: Phase10Color::Wild,
                    value: Phase10Value::Skip,
                },
                target,
                Some(false),
            )?);
        }
        Ok(ids)
    }

    /// Standard 106-tile Rummi / Mahjong-Rummy Hybrid deck (4 colors x 1-13 x 2 + 2 Jokers).
    pub fn spawn_rummi_tiles(&mut self, target: ContainerId) -> Result<Vec<CardId>, EngineError> {
        let mut ids = Vec::with_capacity(106);
        let colors = [
            TileColor::Red,
            TileColor::Blue,
            TileColor::Black,
            TileColor::Orange,
        ];
        for _ in 0..2 {
            for color in colors {
                for num in 1..=13 {
                    ids.push(self.create_card(
                        format!("Tile_{:?}_{}", color, num),
                        CardKind::RummiTile { color, number: num },
                        target,
                        Some(false),
                    )?);
                }
            }
        }
        for _ in 0..2 {
            ids.push(self.create_card(
                "Tile_Joker",
                CardKind::RummiTile {
                    color: TileColor::Joker,
                    number: 0,
                },
                target,
                Some(false),
            )?);
        }
        Ok(ids)
    }

    /// Exploding Kittens base action deck (excluding Exploding Kittens & initial Defuses,
    /// which are inserted after dealing).
    pub fn spawn_exploding_kittens_base(
        &mut self,
        target: ContainerId,
    ) -> Result<Vec<CardId>, EngineError> {
        let spec = [
            (ExplodingKittenKind::Attack, 4),
            (ExplodingKittenKind::Skip, 4),
            (ExplodingKittenKind::Favor, 4),
            (ExplodingKittenKind::Shuffle, 4),
            (ExplodingKittenKind::SeeTheFuture, 5),
            (ExplodingKittenKind::Nope, 5),
            (ExplodingKittenKind::CatCard(1), 4),
            (ExplodingKittenKind::CatCard(2), 4),
            (ExplodingKittenKind::CatCard(3), 4),
            (ExplodingKittenKind::CatCard(4), 4),
            (ExplodingKittenKind::CatCard(5), 4),
        ];
        let mut ids = Vec::new();
        for (kind, count) in spec {
            for _ in 0..count {
                ids.push(self.create_card(
                    format!("EK_{:?}", kind),
                    CardKind::ExplodingKittens(kind),
                    target,
                    Some(false),
                )?);
            }
        }
        Ok(ids)
    }

    /// Spawns a built-in prompt/response deck for Cards Against Humanity.
    pub fn spawn_cah_decks(
        &mut self,
        black_deck: ContainerId,
        white_deck: ContainerId,
    ) -> Result<(), EngineError> {
        let prompts = [
            ("Why can't I sleep at night? ___.", 1),
            ("What's that smell? ___.", 1),
            ("In the future, historians will agree that ___ ended civilization.", 1),
            ("Step 1: ___. Step 2: ___. Step 3: Profit.", 2),
            ("My new startup is basically Uber, but for ___.", 1),
            ("The secret ingredient in grandma's pie is ___.", 1),
            ("Before I kill you, Mr. Bond, I must show you ___.", 1),
            ("Lifetime presents: ___, the story of ___.", 2),
        ];
        for (i, (text, blanks)) in prompts.iter().enumerate() {
            self.create_card(
                format!("Black_{}", i),
                CardKind::PromptResponse {
                    is_prompt: true,
                    text: (*text).to_string(),
                    blanks: *blanks,
                },
                black_deck,
                Some(false),
            )?;
        }

        let responses = [
            "A mildly inconvenient dragon",
            "Debugging in production at 3 AM",
            "An aggressively polite goose",
            "Forty-seven raccoons in a trench coat",
            "Unexplained jazz",
            "The Rust borrow checker",
            "A suspiciously heavy briefcase",
            "Quantum entanglement",
            "Free Wi-Fi at the airport",
            "A really good sandwich",
            "Existential dread",
            "Three hours of unskippable tutorials",
            "Passive-aggressive sticky notes",
            "A time-traveling Victorian ghost",
            "Unlimited breadsticks",
            "Accidentally replying-all",
            "A laser-guided pigeon",
            "Zero-cost abstractions",
            "The last slice of pizza",
            "Spontaneous combustion",
            "A dramatic prairie dog",
            "Over-engineered spreadsheets",
            "An ominous foghorn",
            "A surprisingly competitive game of Go Fish",
            "Infinite recursion",
            "A tiny violin",
            "Tax-deductible chaos",
            "The Wi-Fi password",
            "A sentient toaster",
            "Suspiciously cheap sushi",
        ];
        for (i, text) in responses.iter().enumerate() {
            self.create_card(
                format!("White_{}", i),
                CardKind::PromptResponse {
                    is_prompt: false,
                    text: (*text).to_string(),
                    blanks: 0,
                },
                white_deck,
                Some(false),
            )?;
        }
        Ok(())
    }

    /// Spawns a balanced starter TCG deck for any of the 5 TCG/CCG systems.
    pub fn spawn_tcg_starter_deck(
        &mut self,
        system: TcgSystem,
        target: ContainerId,
        owner: PlayerId,
    ) -> Result<Vec<CardId>, EngineError> {
        let mut ids = Vec::new();
        let templates: Vec<(&str, TcgCardData)> = match system {
            TcgSystem::Magic => vec![
                (
                    "Mountain",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Land,
                        cost: 0,
                        power: 0,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Red".into(),
                        keywords: vec![],
                        rules_text: "Tap: Add 1 Red mana.".into(),
                    },
                ),
                (
                    "Goblin Guide",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Creature,
                        cost: 1,
                        power: 2,
                        toughness_or_hp: 2,
                        defense: 0,
                        level: 0,
                        element: "Red".into(),
                        keywords: vec!["Haste".into()],
                        rules_text: "Haste".into(),
                    },
                ),
                (
                    "Runeclaw Bear",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Creature,
                        cost: 2,
                        power: 2,
                        toughness_or_hp: 2,
                        defense: 0,
                        level: 0,
                        element: "Green".into(),
                        keywords: vec![],
                        rules_text: "".into(),
                    },
                ),
                (
                    "Lightning Bolt",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Instant,
                        cost: 1,
                        power: 3,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Red".into(),
                        keywords: vec!["DirectDamage".into()],
                        rules_text: "Deal 3 damage to any target.".into(),
                    },
                ),
                (
                    "Serra Angel",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Creature,
                        cost: 4,
                        power: 4,
                        toughness_or_hp: 4,
                        defense: 0,
                        level: 0,
                        element: "White".into(),
                        keywords: vec!["Flying".into(), "Vigilance".into()],
                        rules_text: "Flying, Vigilance".into(),
                    },
                ),
            ],
            TcgSystem::Pokemon => vec![
                (
                    "Fire Energy",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Energy,
                        cost: 0,
                        power: 0,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Fire".into(),
                        keywords: vec![],
                        rules_text: "Attach 1 Fire Energy to a Pokémon.".into(),
                    },
                ),
                (
                    "Charmander",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::PokemonBasic,
                        cost: 1,
                        power: 30,
                        toughness_or_hp: 70,
                        defense: 0,
                        level: 1,
                        element: "Fire".into(),
                        keywords: vec!["Ember".into()],
                        rules_text: "1 Energy: Deal 30 damage.".into(),
                    },
                ),
                (
                    "Pikachu",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::PokemonBasic,
                        cost: 1,
                        power: 30,
                        toughness_or_hp: 60,
                        defense: 0,
                        level: 1,
                        element: "Lightning".into(),
                        keywords: vec!["ThunderShock".into()],
                        rules_text: "1 Energy: Deal 30 damage.".into(),
                    },
                ),
                (
                    "Snorlax",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::PokemonBasic,
                        cost: 2,
                        power: 60,
                        toughness_or_hp: 130,
                        defense: 0,
                        level: 1,
                        element: "Colorless".into(),
                        keywords: vec!["BodySlam".into()],
                        rules_text: "2 Energy: Deal 60 damage.".into(),
                    },
                ),
                (
                    "Potion",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Trainer,
                        cost: 0,
                        power: 30,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Item".into(),
                        keywords: vec!["Heal".into()],
                        rules_text: "Heal 30 damage from your Active Pokémon.".into(),
                    },
                ),
            ],
            TcgSystem::YuGiOh => vec![
                (
                    "Celtic Guardian",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Monster,
                        cost: 0,
                        power: 1400,
                        toughness_or_hp: 0,
                        defense: 1200,
                        level: 4,
                        element: "Earth".into(),
                        keywords: vec!["Warrior".into()],
                        rules_text: "Level 4 Warrior.".into(),
                    },
                ),
                (
                    "La Jinn",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Monster,
                        cost: 0,
                        power: 1800,
                        toughness_or_hp: 0,
                        defense: 1000,
                        level: 4,
                        element: "Dark".into(),
                        keywords: vec!["Fiend".into()],
                        rules_text: "Level 4 Fiend.".into(),
                    },
                ),
                (
                    "Summoned Skull",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Monster,
                        cost: 1,
                        power: 2500,
                        toughness_or_hp: 0,
                        defense: 1200,
                        level: 6,
                        element: "Dark".into(),
                        keywords: vec!["Tribute1".into()],
                        rules_text: "Requires 1 Tribute.".into(),
                    },
                ),
                (
                    "Dark Hole",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Spell,
                        cost: 0,
                        power: 0,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Spell".into(),
                        keywords: vec!["BoardWipe".into()],
                        rules_text: "Destroy all monsters on the field.".into(),
                    },
                ),
                (
                    "Trap Hole",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Trap,
                        cost: 0,
                        power: 1000,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Trap".into(),
                        keywords: vec!["CounterSummon".into()],
                        rules_text: "Destroy an opponent's monster with 1000+ ATK.".into(),
                    },
                ),
            ],
            TcgSystem::Hearthstone => vec![
                (
                    "Elven Archer",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Minion,
                        cost: 1,
                        power: 1,
                        toughness_or_hp: 1,
                        defense: 0,
                        level: 0,
                        element: "Neutral".into(),
                        keywords: vec!["Battlecry:Damage1".into()],
                        rules_text: "Battlecry: Deal 1 damage to enemy hero.".into(),
                    },
                ),
                (
                    "Bloodfen Raptor",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Minion,
                        cost: 2,
                        power: 3,
                        toughness_or_hp: 2,
                        defense: 0,
                        level: 0,
                        element: "Beast".into(),
                        keywords: vec![],
                        rules_text: "".into(),
                    },
                ),
                (
                    "Sen'jin Shieldmasta",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Minion,
                        cost: 4,
                        power: 3,
                        toughness_or_hp: 5,
                        defense: 0,
                        level: 0,
                        element: "Neutral".into(),
                        keywords: vec!["Taunt".into()],
                        rules_text: "Taunt".into(),
                    },
                ),
                (
                    "Fireball",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Spell,
                        cost: 4,
                        power: 6,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Fire".into(),
                        keywords: vec!["DirectDamage".into()],
                        rules_text: "Deal 6 damage.".into(),
                    },
                ),
                (
                    "Chillwind Yeti",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Minion,
                        cost: 4,
                        power: 4,
                        toughness_or_hp: 5,
                        defense: 0,
                        level: 0,
                        element: "Neutral".into(),
                        keywords: vec![],
                        rules_text: "".into(),
                    },
                ),
            ],
            TcgSystem::MarvelSnap => vec![
                (
                    "Ant-Man",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Character,
                        cost: 1,
                        power: 1,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Avengers".into(),
                        keywords: vec!["Ongoing:FullLocation+3".into()],
                        rules_text: "Ongoing: +3 Power if you have 3 other cards here.".into(),
                    },
                ),
                (
                    "Medusa",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Character,
                        cost: 2,
                        power: 2,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Inhumans".into(),
                        keywords: vec!["OnReveal:Mid+3".into()],
                        rules_text: "On Reveal: +3 Power if played at the middle location.".into(),
                    },
                ),
                (
                    "Cyclops",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Character,
                        cost: 3,
                        power: 4,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "X-Men".into(),
                        keywords: vec![],
                        rules_text: "".into(),
                    },
                ),
                (
                    "Iron Man",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Character,
                        cost: 5,
                        power: 0,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Avengers".into(),
                        keywords: vec!["Ongoing:DoublePower".into()],
                        rules_text: "Ongoing: Your total Power is doubled here.".into(),
                    },
                ),
                (
                    "Hulk",
                    TcgCardData {
                        system,
                        card_type: TcgCardType::Character,
                        cost: 6,
                        power: 12,
                        toughness_or_hp: 0,
                        defense: 0,
                        level: 0,
                        element: "Avengers".into(),
                        keywords: vec![],
                        rules_text: "HULK SMASH!".into(),
                    },
                ),
            ],
        };

        let copies_per_template = match system {
            TcgSystem::MarvelSnap => 2, // 10-12 card deck
            _ => 4,                     // 20-card playable starter deck
        };

        for (name, data) in templates {
            for copy in 0..copies_per_template {
                let id = self.create_card(
                    format!("{}_{}", name, copy + 1),
                    CardKind::Collectible(data.clone()),
                    target,
                    Some(false),
                )?;
                if let Some(c) = self.cards.get_mut(&id) {
                    c.owner = Some(owner);
                    c.controller = Some(owner);
                }
                ids.push(id);
            }
        }
        Ok(ids)
    }
}
