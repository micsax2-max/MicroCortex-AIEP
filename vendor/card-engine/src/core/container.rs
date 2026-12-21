use super::card::{CardId, CardTransform, ContainerId, PlayerId};

/// Visibility rules for cards in a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// Every player can see all cards.
    Public,
    /// Only the owning player can see the cards.
    OwnerOnly,
    /// Nobody can see card faces (e.g., face-down deck).
    Hidden,
    /// Only the top card is visible (e.g., discard pile / waste).
    TopOnly,
}

/// Anchor for fan-shaped hands (ported from Godot `hand.gd` `HandAnchor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandAnchor {
    Center,
    Left,
    Right,
}

/// Direction for stacked piles (ported from Godot `pile.gd` `PileDirection`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PileDirection {
    Up,
    Down,
    Left,
    Right,
    Stacked,
}

/// Layout parameters for fan-shaped hands (ported from Godot `hand.gd`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandLayout {
    pub max_hand_size: usize,
    pub max_hand_spread: f32,
    pub anchor: HandAnchor,
    pub max_rotation_rad: f32,
    pub vertical_arc_height: f32,
    pub swap_only_on_reorder: bool,
}

impl Default for HandLayout {
    fn default() -> Self {
        Self {
            max_hand_size: 13,
            max_hand_spread: 600.0,
            anchor: HandAnchor::Center,
            max_rotation_rad: 0.22,
            vertical_arc_height: 36.0,
            swap_only_on_reorder: false,
        }
    }
}

/// Layout parameters for piles / stacks / cascades (ported from Godot `pile.gd`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PileLayout {
    pub direction: PileDirection,
    pub offset_px: f32,
    pub face_down_offset_px: f32,
    pub max_stack_display: usize,
}

impl Default for PileLayout {
    fn default() -> Self {
        Self {
            direction: PileDirection::Stacked,
            offset_px: 2.0,
            face_down_offset_px: 1.5,
            max_stack_display: 52,
        }
    }
}

/// Structural container category (ported and extended from Godot `CardContainer`).
#[derive(Debug, Clone, PartialEq)]
pub enum ContainerKind {
    Pile(PileLayout),
    Hand(HandLayout),
    Tableau(PileLayout),
    BoardZone {
        columns: usize,
        slot_spacing_x: f32,
        slot_spacing_y: f32,
    },
}

/// A container holding an ordered list of `CardId`s (Pile, Hand, Tableau, or BoardZone).
#[derive(Debug, Clone)]
pub struct CardContainer {
    pub id: ContainerId,
    pub name: String,
    pub kind: ContainerKind,
    pub owner: Option<PlayerId>,
    pub visibility: Visibility,
    pub face_up_default: bool,
    pub max_capacity: Option<usize>,
    pub origin_x: f32,
    pub origin_y: f32,
    pub cards: Vec<CardId>,
}

impl CardContainer {
    pub fn new(
        id: ContainerId,
        name: impl Into<String>,
        kind: ContainerKind,
        visibility: Visibility,
    ) -> Self {
        let face_up_default = matches!(visibility, Visibility::Public | Visibility::TopOnly);
        Self {
            id,
            name: name.into(),
            kind,
            owner: None,
            visibility,
            face_up_default,
            max_capacity: None,
            origin_x: 0.0,
            origin_y: 0.0,
            cards: Vec::new(),
        }
    }

    pub fn with_owner(mut self, owner: PlayerId) -> Self {
        self.owner = Some(owner);
        self
    }

    pub fn with_capacity(mut self, cap: usize) -> Self {
        self.max_capacity = Some(cap);
        self
    }

    pub fn with_origin(mut self, x: f32, y: f32) -> Self {
        self.origin_x = x;
        self.origin_y = y;
        self
    }

    pub fn len(&self) -> usize {
        self.cards.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    pub fn top(&self) -> Option<CardId> {
        self.cards.last().copied()
    }

    pub fn bottom(&self) -> Option<CardId> {
        self.cards.first().copied()
    }

    pub fn can_accept(&self, additional_count: usize) -> bool {
        if let Some(cap) = self.max_capacity {
            if self.cards.len() + additional_count > cap {
                return false;
            }
        }
        if let ContainerKind::Hand(layout) = &self.kind {
            if self.cards.len() + additional_count > layout.max_hand_size {
                return false;
            }
        }
        true
    }

    /// Computes 2D layout transforms for all cards in this container, matching
    /// Godot `Hand` curve distribution and `Pile` directional stacking.
    pub fn compute_transforms(&self, card_w: f32, card_h: f32) -> Vec<(CardId, CardTransform)> {
        let n = self.cards.len();
        if n == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(n);

        match &self.kind {
            ContainerKind::Hand(layout) => {
                let total_w = layout.max_hand_spread + card_w;
                let box_left = match layout.anchor {
                    HandAnchor::Center => self.origin_x - total_w / 2.0,
                    HandAnchor::Left => self.origin_x,
                    HandAnchor::Right => self.origin_x - total_w,
                };
                let step = if n <= 1 {
                    0.0
                } else {
                    (layout.max_hand_spread / (n - 1) as f32).min(card_w * 0.72)
                };
                let used_spread = step * (n.saturating_sub(1) as f32);
                let start_x = box_left + (total_w - (used_spread + card_w)) / 2.0;

                for (i, &cid) in self.cards.iter().enumerate() {
                    let t = if n <= 1 {
                        0.5
                    } else {
                        i as f32 / (n - 1) as f32
                    };
                    // Linear rotation curve (-max .. +max)
                    let rot = (t * 2.0 - 1.0) * layout.max_rotation_rad;
                    // Parabolic arc peaking at center (0 -> height -> 0)
                    let arc = 4.0 * t * (1.0 - t) * layout.vertical_arc_height;
                    out.push((
                        cid,
                        CardTransform {
                            x: start_x + i as f32 * step,
                            y: self.origin_y - arc,
                            rotation_rad: rot,
                            z_index: i as i32,
                            width: card_w,
                            height: card_h,
                        },
                    ));
                }
            }
            ContainerKind::Pile(layout) | ContainerKind::Tableau(layout) => {
                let (dx, dy) = match layout.direction {
                    PileDirection::Up => (0.0, -layout.offset_px),
                    PileDirection::Down => (0.0, layout.offset_px),
                    PileDirection::Left => (-layout.offset_px, 0.0),
                    PileDirection::Right => (layout.offset_px, 0.0),
                    PileDirection::Stacked => (0.0, -layout.offset_px.min(1.5)),
                };
                for (i, &cid) in self.cards.iter().enumerate() {
                    let step_i = i.min(layout.max_stack_display) as f32;
                    out.push((
                        cid,
                        CardTransform {
                            x: self.origin_x + dx * step_i,
                            y: self.origin_y + dy * step_i,
                            rotation_rad: 0.0,
                            z_index: i as i32,
                            width: card_w,
                            height: card_h,
                        },
                    ));
                }
            }
            ContainerKind::BoardZone {
                columns,
                slot_spacing_x,
                slot_spacing_y,
            } => {
                let cols = (*columns).max(1);
                for (i, &cid) in self.cards.iter().enumerate() {
                    let col = (i % cols) as f32;
                    let row = (i / cols) as f32;
                    out.push((
                        cid,
                        CardTransform {
                            x: self.origin_x + col * slot_spacing_x,
                            y: self.origin_y + row * slot_spacing_y,
                            rotation_rad: 0.0,
                            z_index: i as i32,
                            width: card_w,
                            height: card_h,
                        },
                    ));
                }
            }
        }
        out
    }
}
