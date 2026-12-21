use std::path::{Path, PathBuf};

use super::card::{Rank, Suit};

/// Maps engine entities (standard cards, card backs, chips, tables, shoe) to the
/// image assets bundled in `/Cards/cards`, `/Cards/chips`, and `/Cards/card_table`.
#[derive(Debug, Clone)]
pub struct AssetCatalog {
    pub root: PathBuf,
}

impl AssetCatalog {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn default_local() -> Self {
        Self::new(".")
    }

    /// Resolves the front texture path for a standard 52-card playing card (all PNG).
    pub fn standard_card_front(&self, suit: Suit, rank: Rank) -> String {
        format!("cards/{}_{}.png", rank.label(), suit.asset_slug())
    }

    /// Returns one of the bundled card back images (`Card0.png`..`Card9.png`).
    pub fn card_back(&self, style_index: usize) -> String {
        const BACKS: [&str; 10] = [
            "cards/Card0.png",
            "cards/Card1.png",
            "cards/Card2.png",
            "cards/Card3.jpeg",
            "cards/Card4.png",
            "cards/Card5.png",
            "cards/Card6.png",
            "cards/Card7.png",
            "cards/Card8.png",
            "cards/Card9.png",
        ];
        BACKS[style_index % BACKS.len()].to_string()
    }

    /// Returns a Monaco casino chip sprite for a denomination index (1..=11).
    pub fn monaco_chip(&self, index: usize) -> String {
        let clamped = (index % 11) + 1;
        format!("chips/monaco_25c-100000_chips_{:02}.png", clamped)
    }

    /// Returns one of the table felt backgrounds.
    pub fn table_surface(&self, variant: usize) -> String {
        match variant % 2 {
            0 => "card_table/card_table1.png".to_string(),
            _ => "card_table/card_table2.png".to_string(),
        }
    }

    pub fn card_shoe(&self) -> String {
        "card_table/Card-shoe.png".to_string()
    }

    /// Checks how many of the 52 standard card assets exist on disk under `self.root`.
    pub fn verify_standard_deck_assets(&self) -> (usize, Vec<String>) {
        let mut found = 0;
        let mut missing = Vec::new();
        for suit in Suit::ALL {
            for rank in Rank::ALL {
                let rel = self.standard_card_front(suit, rank);
                if Path::new(&self.root).join(&rel).exists() {
                    found += 1;
                } else {
                    missing.push(rel);
                }
            }
        }
        (found, missing)
    }
}
