use std::collections::BTreeMap;
use std::fmt;

/// Unique identifier for a card instance managed by `CardManager`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CardId(pub u64);

/// Unique identifier for a `CardContainer` (pile, hand, tableau, board zone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContainerId(pub u64);

/// Zero-based player index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlayerId(pub usize);

/// Zero-based team / partnership index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TeamId(pub usize);

/// Standard 4 suits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Suit {
    Clubs,
    Diamonds,
    Hearts,
    Spades,
}

impl Suit {
    pub const ALL: [Suit; 4] = [Suit::Clubs, Suit::Diamonds, Suit::Hearts, Suit::Spades];

    pub fn color(self) -> CardColor {
        match self {
            Suit::Hearts | Suit::Diamonds => CardColor::Red,
            Suit::Clubs | Suit::Spades => CardColor::Black,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Suit::Clubs => "♣",
            Suit::Diamonds => "♦",
            Suit::Hearts => "♥",
            Suit::Spades => "♠",
        }
    }

    pub fn asset_slug(self) -> &'static str {
        match self {
            Suit::Clubs => "clubs",
            Suit::Diamonds => "diamonds",
            Suit::Hearts => "hearts",
            Suit::Spades => "spades",
        }
    }
}

impl fmt::Display for Suit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.symbol())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardColor {
    Red,
    Black,
}

/// Standard 13 ranks (Two = 2 .. Ace = 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rank {
    Two = 2,
    Three = 3,
    Four = 4,
    Five = 5,
    Six = 6,
    Seven = 7,
    Eight = 8,
    Nine = 9,
    Ten = 10,
    Jack = 11,
    Queen = 12,
    King = 13,
    Ace = 14,
}

impl Rank {
    pub const ALL: [Rank; 13] = [
        Rank::Two,
        Rank::Three,
        Rank::Four,
        Rank::Five,
        Rank::Six,
        Rank::Seven,
        Rank::Eight,
        Rank::Nine,
        Rank::Ten,
        Rank::Jack,
        Rank::Queen,
        Rank::King,
        Rank::Ace,
    ];

    pub fn value_ace_high(self) -> u8 {
        self as u8
    }

    pub fn value_ace_low(self) -> u8 {
        match self {
            Rank::Ace => 1,
            other => other as u8,
        }
    }

    pub fn blackjack_value(self) -> u8 {
        match self {
            Rank::Ace => 11,
            Rank::King | Rank::Queen | Rank::Jack | Rank::Ten => 10,
            other => other as u8,
        }
    }

    pub fn baccarat_value(self) -> u8 {
        match self {
            Rank::Ace => 1,
            Rank::Ten | Rank::Jack | Rank::Queen | Rank::King => 0,
            other => other as u8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Rank::Two => "2",
            Rank::Three => "3",
            Rank::Four => "4",
            Rank::Five => "5",
            Rank::Six => "6",
            Rank::Seven => "7",
            Rank::Eight => "8",
            Rank::Nine => "9",
            Rank::Ten => "10",
            Rank::Jack => "J",
            Rank::Queen => "Q",
            Rank::King => "K",
            Rank::Ace => "A",
        }
    }
}

impl fmt::Display for Rank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

// ---------------------------------------------------------------------------
// Extended Card Types (Uno, Phase 10, Rummi Tiles, Party, CAH, TCGs)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnoColor {
    Red,
    Yellow,
    Green,
    Blue,
    Wild,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnoValue {
    Number(u8),
    Skip,
    Reverse,
    DrawTwo,
    Wild,
    WildDrawFour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Phase10Color {
    Red,
    Blue,
    Green,
    Yellow,
    Wild,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Phase10Value {
    Number(u8), // 1..=12
    Skip,
    Wild,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TileColor {
    Red,
    Blue,
    Black,
    Orange,
    Joker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExplodingKittenKind {
    ExplodingKitten,
    Defuse,
    Skip,
    Attack,
    Nope,
    Favor,
    Shuffle,
    SeeTheFuture,
    CatCard(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TcgSystem {
    Magic,
    Pokemon,
    YuGiOh,
    Hearthstone,
    MarvelSnap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TcgCardType {
    Land,
    Creature,
    Instant,
    Sorcery,
    Enchantment,
    PokemonBasic,
    PokemonEvolution,
    Energy,
    Trainer,
    Monster,
    Spell,
    Trap,
    Minion,
    HeroPower,
    Character,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TcgCardData {
    pub system: TcgSystem,
    pub card_type: TcgCardType,
    pub cost: u8,
    pub power: i32,
    pub toughness_or_hp: i32,
    pub defense: i32,
    pub level: u8,
    pub element: String,
    pub keywords: Vec<String>,
    pub rules_text: String,
}

/// Polymorphic card payload supporting all 7 game families.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardKind {
    Standard {
        suit: Suit,
        rank: Rank,
    },
    Joker {
        colored: bool,
    },
    Uno {
        color: UnoColor,
        value: UnoValue,
    },
    Phase10 {
        color: Phase10Color,
        value: Phase10Value,
    },
    RummiTile {
        color: TileColor,
        number: u8, // 1..=13, 0 for Joker
    },
    ExplodingKittens(ExplodingKittenKind),
    PromptResponse {
        is_prompt: bool,
        text: String,
        blanks: u8,
    },
    Collectible(TcgCardData),
}

impl CardKind {
    pub fn standard(&self) -> Option<(Suit, Rank)> {
        match *self {
            CardKind::Standard { suit, rank } => Some((suit, rank)),
            _ => None,
        }
    }

    pub fn short_label(&self) -> String {
        match self {
            CardKind::Standard { suit, rank } => format!("{}{}", rank, suit),
            CardKind::Joker { colored } => {
                if *colored {
                    "Joker(R)".to_string()
                } else {
                    "Joker(B)".to_string()
                }
            }
            CardKind::Uno { color, value } => format!("{:?} {:?}", color, value),
            CardKind::Phase10 { color, value } => format!("{:?} {:?}", color, value),
            CardKind::RummiTile { color, number } => {
                if *color == TileColor::Joker {
                    "Tile(Joker)".to_string()
                } else {
                    format!("{:?}-{}", color, number)
                }
            }
            CardKind::ExplodingKittens(k) => format!("{:?}", k),
            CardKind::PromptResponse {
                is_prompt, text, ..
            } => {
                let tag = if *is_prompt { "Black" } else { "White" };
                format!("[{}] {}", tag, text)
            }
            CardKind::Collectible(t) => format!(
                "{:?} (cost {}, {}/{})",
                t.card_type, t.cost, t.power, t.toughness_or_hp
            ),
        }
    }
}

/// 2D spatial transform mirroring Godot `Card` / `DraggableObject` layout state.
/// Any renderer (Bevy, egui, Godot GDExtension, WASM Canvas, TUI) can read these directly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardTransform {
    pub x: f32,
    pub y: f32,
    pub rotation_rad: f32,
    pub z_index: i32,
    pub width: f32,
    pub height: f32,
}

impl Default for CardTransform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            rotation_rad: 0.0,
            z_index: 0,
            width: 150.0,
            height: 210.0,
        }
    }
}

/// Core Card entity (ported and extended from Godot `card-framework/card.gd`).
#[derive(Debug, Clone)]
pub struct Card {
    pub id: CardId,
    pub name: String,
    pub kind: CardKind,
    pub face_up: bool,
    pub tapped: bool,
    pub defense_position: bool,
    pub summoning_sick: bool,
    pub owner: Option<PlayerId>,
    pub controller: Option<PlayerId>,
    pub container: Option<ContainerId>,
    pub counters: BTreeMap<String, i32>,
    pub front_asset: Option<String>,
    pub back_asset: Option<String>,
    pub metadata: BTreeMap<String, String>,
    pub transform: CardTransform,
}

impl Card {
    pub fn new(id: CardId, name: impl Into<String>, kind: CardKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            face_up: false,
            tapped: false,
            defense_position: false,
            summoning_sick: false,
            owner: None,
            controller: None,
            container: None,
            counters: BTreeMap::new(),
            front_asset: None,
            back_asset: None,
            metadata: BTreeMap::new(),
            transform: CardTransform::default(),
        }
    }

    pub fn add_counter(&mut self, key: impl Into<String>, delta: i32) {
        let entry = self.counters.entry(key.into()).or_insert(0);
        *entry += delta;
    }

    pub fn counter(&self, key: &str) -> i32 {
        self.counters.get(key).copied().unwrap_or(0)
    }
}
