use crate::games::casino::{BaccaratGame, BlackjackGame, BridgeGame, PokerGame, PokerVariant};
use crate::games::party::{
    CardsAgainstHumanityGame, CheatGame, CrazyEightsGame, ExplodingKittensGame, GoFishGame,
    ReflexGame, ReflexVariant, UnoGame, WarGame,
};
use crate::games::rummy::{RummyGame, RummyVariant};
use crate::games::shedding::{ClimbingGame, ClimbingVariant, DurakGame, Phase10Game};
use crate::games::solitaire::{
    EliminationSolitaireVariant, FreeCellGame, KlondikeGame, PyramidTriPeaksGame,
    SpiderSolitaireGame,
};
use crate::games::tcg::{
    HearthstoneGame, MagicGame, MarvelSnapGame, PokemonTcgGame, YuGiOhGame,
};
use crate::games::trick_taking::{TrickTakingGame, TrickVariant};
use crate::mechanics::{CardGame, GameCategory, GameId};

#[derive(Debug, Clone, Copy)]
pub struct GameSpec {
    pub id: GameId,
    pub slug: &'static str,
    pub name: &'static str,
    pub category: GameCategory,
    pub default_players: usize,
}

/// Complete catalog of all 36 games across all 7 categories.
pub const ALL_GAMES: &[GameSpec] = &[
    // 1. Traditional & Casino
    GameSpec { id: GameId::TexasHoldEm, slug: "holdem", name: "Poker (Texas Hold'em)", category: GameCategory::TraditionalCasino, default_players: 4 },
    GameSpec { id: GameId::Omaha, slug: "omaha", name: "Poker (Omaha)", category: GameCategory::TraditionalCasino, default_players: 4 },
    GameSpec { id: GameId::SevenCardStud, slug: "stud", name: "Poker (Seven-Card Stud)", category: GameCategory::TraditionalCasino, default_players: 4 },
    GameSpec { id: GameId::Blackjack, slug: "blackjack", name: "Blackjack (Twenty-One)", category: GameCategory::TraditionalCasino, default_players: 2 },
    GameSpec { id: GameId::Baccarat, slug: "baccarat", name: "Baccarat (Punto Banco)", category: GameCategory::TraditionalCasino, default_players: 2 },
    GameSpec { id: GameId::Bridge, slug: "bridge", name: "Contract Bridge", category: GameCategory::TraditionalCasino, default_players: 4 },
    // 2. Rummy & Meld
    GameSpec { id: GameId::ClassicRummy, slug: "rummy", name: "Classic Rummy", category: GameCategory::RummyMeld, default_players: 2 },
    GameSpec { id: GameId::GinRummy, slug: "gin", name: "Gin Rummy", category: GameCategory::RummyMeld, default_players: 2 },
    GameSpec { id: GameId::Canasta, slug: "canasta", name: "Canasta", category: GameCategory::RummyMeld, default_players: 4 },
    GameSpec { id: GameId::Rummi, slug: "rummi", name: "Rummi (Mahjong/Rummy Hybrid)", category: GameCategory::RummyMeld, default_players: 2 },
    // 3. Trick-Taking
    GameSpec { id: GameId::Spades, slug: "spades", name: "Spades", category: GameCategory::TrickTaking, default_players: 4 },
    GameSpec { id: GameId::Hearts, slug: "hearts", name: "Hearts", category: GameCategory::TrickTaking, default_players: 4 },
    GameSpec { id: GameId::Euchre, slug: "euchre", name: "Euchre", category: GameCategory::TrickTaking, default_players: 4 },
    GameSpec { id: GameId::Belote, slug: "belote", name: "Belote", category: GameCategory::TrickTaking, default_players: 4 },
    GameSpec { id: GameId::Skat, slug: "skat", name: "Skat", category: GameCategory::TrickTaking, default_players: 3 },
    GameSpec { id: GameId::Pinochle, slug: "pinochle", name: "Pinochle", category: GameCategory::TrickTaking, default_players: 4 },
    GameSpec { id: GameId::Whist, slug: "whist", name: "Whist", category: GameCategory::TrickTaking, default_players: 4 },
    // 4. Solitaire (Patience)
    GameSpec { id: GameId::Klondike, slug: "klondike", name: "Klondike Solitaire", category: GameCategory::Solitaire, default_players: 1 },
    GameSpec { id: GameId::SpiderSolitaire, slug: "spider", name: "Spider Solitaire", category: GameCategory::Solitaire, default_players: 1 },
    GameSpec { id: GameId::FreeCell, slug: "freecell", name: "FreeCell", category: GameCategory::Solitaire, default_players: 1 },
    GameSpec { id: GameId::Pyramid, slug: "pyramid", name: "Pyramid Solitaire", category: GameCategory::Solitaire, default_players: 1 },
    GameSpec { id: GameId::TriPeaks, slug: "tripeaks", name: "TriPeaks Solitaire", category: GameCategory::Solitaire, default_players: 1 },
    // 5. Casual, Family & Party
    GameSpec { id: GameId::Uno, slug: "uno", name: "Uno", category: GameCategory::CasualFamilyParty, default_players: 4 },
    GameSpec { id: GameId::CrazyEights, slug: "crazy8", name: "Crazy Eights", category: GameCategory::CasualFamilyParty, default_players: 4 },
    GameSpec { id: GameId::GoFish, slug: "gofish", name: "Go Fish", category: GameCategory::CasualFamilyParty, default_players: 4 },
    GameSpec { id: GameId::Slapjack, slug: "slapjack", name: "Slapjack", category: GameCategory::CasualFamilyParty, default_players: 2 },
    GameSpec { id: GameId::EgyptianRatScrew, slug: "ers", name: "Egyptian Rat Screw", category: GameCategory::CasualFamilyParty, default_players: 2 },
    GameSpec { id: GameId::War, slug: "war", name: "War", category: GameCategory::CasualFamilyParty, default_players: 2 },
    GameSpec { id: GameId::Cheat, slug: "cheat", name: "Cheat (I Doubt It / Bullshit)", category: GameCategory::CasualFamilyParty, default_players: 4 },
    GameSpec { id: GameId::ExplodingKittens, slug: "kittens", name: "Exploding Kittens", category: GameCategory::CasualFamilyParty, default_players: 4 },
    GameSpec { id: GameId::CardsAgainstHumanity, slug: "cah", name: "Cards Against Humanity", category: GameCategory::CasualFamilyParty, default_players: 4 },
    // 6. Shedding & Climbing
    GameSpec { id: GameId::President, slug: "president", name: "President (Scum)", category: GameCategory::SheddingClimbing, default_players: 4 },
    GameSpec { id: GameId::BigTwo, slug: "bigtwo", name: "Big Two", category: GameCategory::SheddingClimbing, default_players: 4 },
    GameSpec { id: GameId::Durak, slug: "durak", name: "Durak", category: GameCategory::SheddingClimbing, default_players: 2 },
    GameSpec { id: GameId::Phase10, slug: "phase10", name: "Phase 10", category: GameCategory::SheddingClimbing, default_players: 4 },
    // 7. Trading Card Games (TCGs) / CCGs
    GameSpec { id: GameId::MagicTheGathering, slug: "mtg", name: "Magic: The Gathering", category: GameCategory::TradingCardGame, default_players: 2 },
    GameSpec { id: GameId::PokemonTcg, slug: "pokemon", name: "Pokémon TCG", category: GameCategory::TradingCardGame, default_players: 2 },
    GameSpec { id: GameId::YuGiOh, slug: "yugioh", name: "Yu-Gi-Oh!", category: GameCategory::TradingCardGame, default_players: 2 },
    GameSpec { id: GameId::Hearthstone, slug: "hearthstone", name: "Hearthstone", category: GameCategory::TradingCardGame, default_players: 2 },
    GameSpec { id: GameId::MarvelSnap, slug: "snap", name: "Marvel Snap", category: GameCategory::TradingCardGame, default_players: 2 },
];

pub fn find_by_slug(slug: &str) -> Option<GameSpec> {
    ALL_GAMES
        .iter()
        .copied()
        .find(|g| g.slug.eq_ignore_ascii_case(slug))
}

/// Factory method to instantiate any supported game behind `Box<dyn CardGame>`.
pub fn create_game(id: GameId, players: Option<usize>, seed: u64) -> Box<dyn CardGame> {
    let p = players.unwrap_or_else(|| {
        ALL_GAMES
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.default_players)
            .unwrap_or(2)
    });

    match id {
        // 1. Casino
        GameId::TexasHoldEm => Box::new(PokerGame::new(PokerVariant::TexasHoldEm, p, seed)),
        GameId::Omaha => Box::new(PokerGame::new(PokerVariant::Omaha, p, seed)),
        GameId::SevenCardStud => Box::new(PokerGame::new(PokerVariant::SevenCardStud, p, seed)),
        GameId::Blackjack => Box::new(BlackjackGame::new(6, 50, seed)),
        GameId::Baccarat => Box::new(BaccaratGame::new(seed)),
        GameId::Bridge => Box::new(BridgeGame::new(seed)),
        // 2. Rummy & Meld
        GameId::ClassicRummy => Box::new(RummyGame::new(RummyVariant::ClassicRummy, p, seed)),
        GameId::GinRummy => Box::new(RummyGame::new(RummyVariant::GinRummy, p, seed)),
        GameId::Canasta => Box::new(RummyGame::new(RummyVariant::Canasta, p, seed)),
        GameId::Rummi => Box::new(RummyGame::new(RummyVariant::Rummi, p, seed)),
        // 3. Trick-Taking
        GameId::Spades => Box::new(TrickTakingGame::new(TrickVariant::Spades, seed)),
        GameId::Hearts => Box::new(TrickTakingGame::new(TrickVariant::Hearts, seed)),
        GameId::Euchre => Box::new(TrickTakingGame::new(TrickVariant::Euchre, seed)),
        GameId::Belote => Box::new(TrickTakingGame::new(TrickVariant::Belote, seed)),
        GameId::Skat => Box::new(TrickTakingGame::new(TrickVariant::Skat, seed)),
        GameId::Pinochle => Box::new(TrickTakingGame::new(TrickVariant::Pinochle, seed)),
        GameId::Whist => Box::new(TrickTakingGame::new(TrickVariant::Whist, seed)),
        // 4. Solitaire
        GameId::Klondike => Box::new(KlondikeGame::new(seed)),
        GameId::SpiderSolitaire => Box::new(SpiderSolitaireGame::new(seed)),
        GameId::FreeCell => Box::new(FreeCellGame::new(seed)),
        GameId::Pyramid => Box::new(PyramidTriPeaksGame::new(EliminationSolitaireVariant::Pyramid, seed)),
        GameId::TriPeaks => Box::new(PyramidTriPeaksGame::new(EliminationSolitaireVariant::TriPeaks, seed)),
        // 5. Party
        GameId::Uno => Box::new(UnoGame::new(p, seed)),
        GameId::CrazyEights => Box::new(CrazyEightsGame::new(p, seed)),
        GameId::GoFish => Box::new(GoFishGame::new(p, seed)),
        GameId::Slapjack => Box::new(ReflexGame::new(ReflexVariant::Slapjack, p, seed)),
        GameId::EgyptianRatScrew => Box::new(ReflexGame::new(ReflexVariant::EgyptianRatScrew, p, seed)),
        GameId::War => Box::new(WarGame::new(seed)),
        GameId::Cheat => Box::new(CheatGame::new(p, seed)),
        GameId::ExplodingKittens => Box::new(ExplodingKittensGame::new(p, seed)),
        GameId::CardsAgainstHumanity => Box::new(CardsAgainstHumanityGame::new(p, 3, seed)),
        // 6. Shedding & Climbing
        GameId::President => Box::new(ClimbingGame::new(ClimbingVariant::President, p, seed)),
        GameId::BigTwo => Box::new(ClimbingGame::new(ClimbingVariant::BigTwo, p, seed)),
        GameId::Durak => Box::new(DurakGame::new(p, seed)),
        GameId::Phase10 => Box::new(Phase10Game::new(p, seed)),
        // 7. TCGs / CCGs
        GameId::MagicTheGathering => Box::new(MagicGame::new(seed)),
        GameId::PokemonTcg => Box::new(PokemonTcgGame::new(seed)),
        GameId::YuGiOh => Box::new(YuGiOhGame::new(seed)),
        GameId::Hearthstone => Box::new(HearthstoneGame::new(seed)),
        GameId::MarvelSnap => Box::new(MarvelSnapGame::new(seed)),
    }
}
