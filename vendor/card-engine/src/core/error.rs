use std::fmt;

use super::card::{CardId, ContainerId, PlayerId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    CardNotFound(CardId),
    ContainerNotFound(ContainerId),
    ContainerFull {
        container: ContainerId,
        capacity: usize,
    },
    CardNotInContainer {
        card: CardId,
        container: ContainerId,
    },
    InvalidDrop {
        card: CardId,
        target: ContainerId,
        reason: String,
    },
    InvalidAction(String),
    NotPlayersTurn {
        expected: Option<PlayerId>,
        got: PlayerId,
    },
    GameFinished,
    NothingToUndo,
    NothingToRedo,
    InsufficientResources(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CardNotFound(id) => write!(f, "card {} not found", id.0),
            Self::ContainerNotFound(id) => write!(f, "container {} not found", id.0),
            Self::ContainerFull {
                container,
                capacity,
            } => write!(f, "container {} is full (max {})", container.0, capacity),
            Self::CardNotInContainer { card, container } => {
                write!(f, "card {} is not in container {}", card.0, container.0)
            }
            Self::InvalidDrop {
                card,
                target,
                reason,
            } => write!(
                f,
                "cannot drop card {} onto container {}: {}",
                card.0, target.0, reason
            ),
            Self::InvalidAction(msg) => write!(f, "invalid action: {}", msg),
            Self::NotPlayersTurn { expected, got } => {
                write!(f, "not player {}'s turn (expected {:?})", got.0, expected)
            }
            Self::GameFinished => write!(f, "game is already finished"),
            Self::NothingToUndo => write!(f, "nothing to undo"),
            Self::NothingToRedo => write!(f, "nothing to redo"),
            Self::InsufficientResources(msg) => write!(f, "insufficient resources: {}", msg),
        }
    }
}

impl std::error::Error for EngineError {}
