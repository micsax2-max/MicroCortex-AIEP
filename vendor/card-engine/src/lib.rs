//! Universal Rust Card Playing Engine
//!
//! Ported and extended from the Godot `card-framework` addon (`Card`, `CardContainer`,
//! `Hand`, `Pile`, `HistoryElement`, `CardManager`) into a zero-dependency Rust crate
//! covering all 7 major card game families (40 playable game modes).

pub mod android_jni;
pub mod casino_session;
pub mod core;
pub mod games;
pub mod mechanics;
pub mod registry;
pub mod solitaire_session;
pub mod universal_session;

pub use core::{
    AssetCatalog, Card, CardColor, CardContainer, CardId, CardKind, CardManager, CardTransform,
    ContainerId, ContainerKind, EngineError, HandAnchor, HandLayout, HistoryElement, PileDirection,
    PileLayout, PlayerId, Rank, Rng, Suit, Visibility,
};
pub use mechanics::{CardGame, GameAction, GameCategory, GameEvent, GameId, GameStatus};
pub use registry::{create_game, find_by_slug, GameSpec, ALL_GAMES};
