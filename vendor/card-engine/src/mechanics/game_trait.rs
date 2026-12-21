use crate::core::{CardId, CardManager, EngineError, PlayerId, Rank, Suit, UnoColor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameCategory {
    TraditionalCasino,
    RummyMeld,
    TrickTaking,
    Solitaire,
    CasualFamilyParty,
    SheddingClimbing,
    TradingCardGame,
}

impl GameCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::TraditionalCasino => "Traditional & Casino",
            Self::RummyMeld => "Rummy & Meld",
            Self::TrickTaking => "Trick-Taking",
            Self::Solitaire => "Solitaire (Patience)",
            Self::CasualFamilyParty => "Casual, Family & Party",
            Self::SheddingClimbing => "Shedding & Climbing",
            Self::TradingCardGame => "Trading Card Games (TCGs)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameId {
    // 1. Traditional & Casino
    TexasHoldEm,
    Omaha,
    SevenCardStud,
    Blackjack,
    Baccarat,
    Bridge,
    // 2. Rummy & Meld
    ClassicRummy,
    GinRummy,
    Canasta,
    Rummi,
    // 3. Trick-Taking
    Spades,
    Hearts,
    Euchre,
    Belote,
    Skat,
    Pinochle,
    Whist,
    // 4. Solitaire
    Klondike,
    SpiderSolitaire,
    FreeCell,
    Pyramid,
    TriPeaks,
    // 5. Casual, Family & Party
    Uno,
    CrazyEights,
    GoFish,
    Slapjack,
    EgyptianRatScrew,
    War,
    Cheat,
    ExplodingKittens,
    CardsAgainstHumanity,
    // 6. Shedding & Climbing
    President,
    BigTwo,
    Durak,
    Phase10,
    // 7. TCGs / CCGs
    MagicTheGathering,
    PokemonTcg,
    YuGiOh,
    Hearthstone,
    MarvelSnap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameStatus {
    InProgress,
    Finished {
        winners: Vec<PlayerId>,
        scores: Vec<i64>,
        reason: String,
    },
}

/// Unified action vocabulary covering all 7 game families.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameAction {
    // Generic / Turn
    Pass,
    EndTurn,
    DrawCard,
    DrawFromDiscard,
    PlayCard(CardId),
    PlayCards(Vec<CardId>),
    Discard(CardId),
    Undo,

    // Betting / Casino
    Fold,
    Check,
    Call,
    Bet(u64),
    Raise(u64),
    AllIn,
    Hit,
    Stand,
    DoubleDown,
    Split,
    BaccaratBet(BaccaratSide, u64),

    // Bidding / Trump / Contracts
    Bid {
        amount: u8,
        trump: Option<Suit>,
    },
    OrderUpTrump(bool),
    ChooseSuit(Suit),
    ChooseUnoColor(UnoColor),

    // Rummy / Meld / Phase 10
    Meld(Vec<CardId>),
    LayOff {
        card: CardId,
        meld_index: usize,
    },
    Knock(CardId),
    GoGin(CardId),

    // Solitaire
    MoveToFoundation(CardId),
    MoveTableau {
        from_col: usize,
        card_index: usize,
        to_col: usize,
    },
    MoveToFreeCell {
        card: CardId,
        cell: usize,
    },
    MoveFromFreeCell {
        cell: usize,
        to_col: usize,
    },
    RemovePair(CardId, CardId),
    ClearCard(CardId),
    DealRow,

    // Party / Reflex / Deception
    AskRank {
        target: PlayerId,
        rank: Rank,
    },
    Slap(PlayerId),
    PlayClaim {
        cards: Vec<CardId>,
        claimed_rank: Rank,
    },
    CallBluff(PlayerId),
    SubmitPromptCards(Vec<CardId>),
    PickWinner(usize),
    ReinsertKitten(usize),
    PlayNope(PlayerId),

    // Durak
    Attack(CardId),
    Defend {
        attack_index: usize,
        card: CardId,
    },
    TakeTable,

    // TCG / CCG
    PlayToSlot {
        card: CardId,
        slot: usize,
        defense_pos: bool,
    },
    AttachEnergy {
        energy: CardId,
        target: CardId,
    },
    AttackTarget {
        attacker: CardId,
        defender: Option<CardId>,
    },
    UseHeroPower,
    Retreat(usize),
    Snap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaccaratSide {
    Player,
    Banker,
    Tie,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameEvent {
    pub kind: String,
    pub message: String,
}

impl GameEvent {
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
        }
    }
}

/// Common interface implemented by every game in the engine.
pub trait CardGame {
    fn id(&self) -> GameId;
    fn name(&self) -> &'static str;
    fn category(&self) -> GameCategory;
    fn status(&self) -> GameStatus;
    fn current_player(&self) -> Option<PlayerId>;
    fn legal_actions(&self) -> Vec<GameAction>;
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError>;
    fn manager(&self) -> &CardManager;
    fn summary(&self) -> String;
}
