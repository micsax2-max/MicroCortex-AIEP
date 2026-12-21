use super::card::{CardId, ContainerId};

/// Ported from Godot `card-framework/history_element.gd` with added flip tracking
/// and redo support for exact card-state restoration.
#[derive(Debug, Clone)]
pub struct HistoryElement {
    pub from: Option<ContainerId>,
    pub to: ContainerId,
    pub cards: Vec<CardId>,
    pub from_indices: Vec<usize>,
    pub prev_face_up: Vec<bool>,
    pub new_face_up: Vec<bool>,
}

impl HistoryElement {
    pub fn describe(&self) -> String {
        let from_str = self
            .from
            .map(|c| format!("Container({})", c.0))
            .unwrap_or_else(|| "None".to_string());
        format!(
            "from: {}, to: Container({}), cards: {:?}, indices: {:?}",
            from_str, self.to.0, self.cards, self.from_indices
        )
    }
}
