use crate::core::{Card, CardId, CardKind, PlayerId, UnoColor};
use crate::mechanics::{CardGame, GameAction, GameStatus};
use crate::registry::{create_game, find_by_slug};
use crate::Rng;

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
}

fn card_style_and_text(card: &Card) -> (&'static str, String, String, String, String) {
    // Returns (style, title, subtitle, color_hex, asset_path)
    match &card.kind {
        CardKind::Standard { suit, rank } => (
            "standard",
            format!("{}{}", rank.label(), suit.symbol()),
            "".into(),
            if suit.color() == crate::core::CardColor::Red {
                "#C81C24".into()
            } else {
                "#18181C".into()
            },
            card.front_asset.clone().unwrap_or_default(),
        ),
        CardKind::Joker { colored } => (
            "special",
            "JOKER".into(),
            if *colored { "Red".into() } else { "Black".into() },
            if *colored { "#C81C24".into() } else { "#222228".into() },
            "".into(),
        ),
        CardKind::Uno { color, value } => {
            let bg = match color {
                UnoColor::Red => "#D32F2F",
                UnoColor::Yellow => "#F9A825",
                UnoColor::Green => "#2E7D32",
                UnoColor::Blue => "#1565C0",
                UnoColor::Wild => "#212121",
            };
            let title = match value {
                crate::core::UnoValue::Number(n) => n.to_string(),
                crate::core::UnoValue::Skip => "SKIP".into(),
                crate::core::UnoValue::Reverse => "REV".into(),
                crate::core::UnoValue::DrawTwo => "+2".into(),
                crate::core::UnoValue::Wild => "WILD".into(),
                crate::core::UnoValue::WildDrawFour => "+4".into(),
            };
            ("uno", title, format!("{:?}", color), bg.into(), "".into())
        }
        CardKind::Phase10 { color, value } => {
            let bg = match color {
                crate::core::Phase10Color::Red => "#C62828",
                crate::core::Phase10Color::Blue => "#1565C0",
                crate::core::Phase10Color::Green => "#2E7D32",
                crate::core::Phase10Color::Yellow => "#EF6C00",
                crate::core::Phase10Color::Wild => "#4A148C",
            };
            let title = match value {
                crate::core::Phase10Value::Number(n) => n.to_string(),
                crate::core::Phase10Value::Skip => "SKIP".into(),
                crate::core::Phase10Value::Wild => "WILD".into(),
            };
            ("phase10", title, "Phase 10".into(), bg.into(), "".into())
        }
        CardKind::RummiTile { color, number } => {
            let fg = match color {
                crate::core::TileColor::Red => "#D32F2F",
                crate::core::TileColor::Blue => "#1565C0",
                crate::core::TileColor::Black => "#1C1C1C",
                crate::core::TileColor::Orange => "#EF6C00",
                crate::core::TileColor::Joker => "#6A1B9A",
            };
            let title = if *color == crate::core::TileColor::Joker {
                "★".into()
            } else {
                number.to_string()
            };
            ("tile", title, format!("{:?}", color), fg.into(), "".into())
        }
        CardKind::ExplodingKittens(k) => {
            let (bg, title) = match k {
                crate::core::ExplodingKittenKind::ExplodingKitten => ("#B71C1C", "BOOM!"),
                crate::core::ExplodingKittenKind::Defuse => ("#2E7D32", "DEFUSE"),
                crate::core::ExplodingKittenKind::Attack => ("#E65100", "ATTACK"),
                crate::core::ExplodingKittenKind::Skip => ("#1565C0", "SKIP"),
                crate::core::ExplodingKittenKind::Nope => ("#880E4F", "NOPE"),
                crate::core::ExplodingKittenKind::Favor => ("#4527A0", "FAVOR"),
                crate::core::ExplodingKittenKind::Shuffle => ("#00695C", "SHUFFLE"),
                crate::core::ExplodingKittenKind::SeeTheFuture => ("#AD1457", "PEEK 3"),
                crate::core::ExplodingKittenKind::CatCard(n) => ("#5D4037", match n {
                    1 => "TACO CAT",
                    2 => "BEARD CAT",
                    3 => "MELON CAT",
                    4 => "POTATO CAT",
                    _ => "RAINBOW CAT",
                }),
            };
            ("party", title.into(), "Kittens".into(), bg.into(), "".into())
        }
        CardKind::PromptResponse {
            is_prompt,
            text,
            blanks,
        } => (
            if *is_prompt { "cah_black" } else { "cah_white" },
            text.clone(),
            if *is_prompt {
                format!("Pick {}", blanks)
            } else {
                "Response".into()
            },
            if *is_prompt {
                "#111111".into()
            } else {
                "#FAFAFA".into()
            },
            "".into(),
        ),
        CardKind::Collectible(t) => {
            let bg = match t.system {
                crate::core::TcgSystem::Magic => "#5D2A18",
                crate::core::TcgSystem::Pokemon => "#1B4F72",
                crate::core::TcgSystem::YuGiOh => "#4A235A",
                crate::core::TcgSystem::Hearthstone => "#1F4E3D",
                crate::core::TcgSystem::MarvelSnap => "#283593",
            };
            let stats = if t.toughness_or_hp > 0 {
                format!("Cost {} • {}/{}", t.cost, t.power, t.toughness_or_hp)
            } else if t.power > 0 {
                format!("Cost {} • Pow {}", t.cost, t.power)
            } else {
                format!("Cost {} • {:?}", t.cost, t.card_type)
            };
            (
                "tcg",
                card.name.split('_').next().unwrap_or(&card.name).to_string(),
                stats,
                bg.into(),
                "".into(),
            )
        }
    }
}

fn describe_action(game: &dyn CardGame, action: &GameAction) -> (String, Option<CardId>) {
    let mgr = game.manager();
    let card_lbl = |cid: CardId| -> String {
        mgr.card(cid)
            .map(|c| {
                if let CardKind::Collectible(_) = c.kind {
                    c.name.split('_').next().unwrap_or(&c.name).to_string()
                } else {
                    c.kind.short_label()
                }
            })
            .unwrap_or_else(|| format!("#{}", cid.0))
    };

    match action {
        GameAction::Pass => ("Pass".into(), None),
        GameAction::EndTurn => ("End Turn".into(), None),
        GameAction::DrawCard => ("Draw Card".into(), None),
        GameAction::DrawFromDiscard => ("Draw Discard".into(), None),
        GameAction::PlayCard(cid) => (format!("Play {}", card_lbl(*cid)), Some(*cid)),
        GameAction::PlayCards(cards) => {
            let first = cards.first().copied();
            if cards.len() == 1 {
                (format!("Play {}", card_lbl(cards[0])), first)
            } else {
                (format!("Play {}x {}", cards.len(), card_lbl(cards[0])), first)
            }
        }
        GameAction::Discard(cid) => (format!("Discard {}", card_lbl(*cid)), Some(*cid)),
        GameAction::Meld(cards) => (format!("Meld ({} cards)", cards.len()), cards.first().copied()),
        GameAction::Knock(cid) => (format!("Knock (drop {})", card_lbl(*cid)), Some(*cid)),
        GameAction::GoGin(cid) => (format!("GO GIN! (drop {})", card_lbl(*cid)), Some(*cid)),
        GameAction::Bid { amount, trump } => (
            format!(
                "Bid {} {}",
                amount,
                trump.map(|s| s.symbol()).unwrap_or("")
            ),
            None,
        ),
        GameAction::OrderUpTrump(yes) => (
            if *yes { "Order Up Trump" } else { "Pass Trump" }.into(),
            None,
        ),
        GameAction::ChooseSuit(s) => (format!("Suit {}", s.symbol()), None),
        GameAction::ChooseUnoColor(c) => (format!("Color {:?}", c), None),
        GameAction::AskRank { target, rank } => (format!("Ask P{} for {}s", target.0, rank), None),
        GameAction::Slap(_) => ("SLAP PILE!".into(), None),
        GameAction::PlayClaim { cards, claimed_rank } => (
            format!("Claim {} ({} card)", claimed_rank, cards.len()),
            cards.first().copied(),
        ),
        GameAction::CallBluff(_) => ("CALL BLUFF!".into(), None),
        GameAction::SubmitPromptCards(cards) => (
            format!("Submit {} Card(s)", cards.len()),
            cards.first().copied(),
        ),
        GameAction::PickWinner(idx) => (format!("Pick Entry #{}", idx + 1), None),
        GameAction::ReinsertKitten(pos) => (format!("Hide Kitten at #{}", pos), None),
        GameAction::Attack(cid) => (format!("Attack {}", card_lbl(*cid)), Some(*cid)),
        GameAction::Defend { card, .. } => (format!("Defend {}", card_lbl(*card)), Some(*card)),
        GameAction::TakeTable => ("Take Cards".into(), None),
        GameAction::PlayToSlot { card, slot, .. } => (
            format!("Play {} -> Loc {}", card_lbl(*card), slot + 1),
            Some(*card),
        ),
        GameAction::AttachEnergy { energy, .. } => (
            format!("Attach {}", card_lbl(*energy)),
            Some(*energy),
        ),
        GameAction::AttackTarget { attacker, defender } => (
            match defender {
                Some(d) => format!("Attack {} -> {}", card_lbl(*attacker), card_lbl(*d)),
                None => format!("Attack Face w/ {}", card_lbl(*attacker)),
            },
            Some(*attacker),
        ),
        GameAction::UseHeroPower => ("Hero Power (2 Mana)".into(), None),
        GameAction::Snap => ("SNAP! (Double Cubes)".into(), None),
        other => (format!("{:?}", other), None),
    }
}

/// Interactive tablet session wrapping ANY of the 40 `CardGame` implementations,
/// driving AI opponents automatically and exposing live board zones & clickable actions.
pub struct UniversalSession {
    pub slug: String,
    pub game: Box<dyn CardGame>,
    pub cached_actions: Vec<GameAction>,
    pub feed: Vec<String>,
    rng: Rng,
}

impl UniversalSession {
    pub fn new(slug: &str, seed: u64) -> Self {
        let spec = find_by_slug(slug).unwrap_or_else(|| find_by_slug("spades").unwrap());
        let game = create_game(spec.id, None, seed);
        let mut s = Self {
            slug: spec.slug.to_string(),
            game,
            cached_actions: Vec::new(),
            feed: vec![format!("Started {}", spec.name)],
            rng: Rng::from_seed(seed ^ 0xBEEF_CAFE),
        };
        s.run_ai_turns();
        s.refresh_actions();
        s
    }

    fn push_feed(&mut self, msg: String) {
        self.feed.push(msg);
        if self.feed.len() > 6 {
            self.feed.remove(0);
        }
    }

    fn run_ai_turns(&mut self) {
        let mut guard = 0;
        while matches!(self.game.status(), GameStatus::InProgress) && guard < 40 {
            match self.game.current_player() {
                Some(PlayerId(0)) | None => break,
                Some(PlayerId(ai_p)) => {
                    let acts = self.game.legal_actions();
                    if acts.is_empty() {
                        break;
                    }
                    // Prefer proactive actions (non-Pass, non-EndTurn) when available
                    let proactive: Vec<usize> = acts
                        .iter()
                        .enumerate()
                        .filter(|(_, a)| !matches!(a, GameAction::EndTurn | GameAction::Pass))
                        .map(|(i, _)| i)
                        .collect();
                    let chosen_idx = if !proactive.is_empty() && (guard % 3 != 2) {
                        proactive[self.rng.gen_range(proactive.len())]
                    } else {
                        self.rng.gen_range(acts.len())
                    };
                    let act = acts[chosen_idx].clone();
                    let (label, _) = describe_action(self.game.as_ref(), &act);
                    if self.game.apply_action(act).is_ok() {
                        self.push_feed(format!("AI P{}: {}", ai_p, label));
                    } else {
                        break;
                    }
                    guard += 1;
                }
            }
        }
    }

    fn refresh_actions(&mut self) {
        self.cached_actions = if matches!(self.game.status(), GameStatus::InProgress) {
            self.game.legal_actions()
        } else {
            Vec::new()
        };
    }

    pub fn apply_action_index(&mut self, idx: usize) -> bool {
        if let Some(act) = self.cached_actions.get(idx).cloned() {
            let (label, _) = describe_action(self.game.as_ref(), &act);
            if self.game.apply_action(act).is_ok() {
                self.push_feed(format!("You: {}", label));
                self.run_ai_turns();
                self.refresh_actions();
                return true;
            }
        }
        false
    }

    pub fn apply_card_tap(&mut self, card_id: u64) -> bool {
        let target = CardId(card_id);
        let matching = self.cached_actions.iter().position(|act| {
            let (_, cid) = describe_action(self.game.as_ref(), act);
            cid == Some(target)
        });
        if let Some(idx) = matching {
            return self.apply_action_index(idx);
        }
        false
    }

    pub fn state_json(&self) -> String {
        let mgr = self.game.manager();
        let (finished, reason, scores_str) = match self.game.status() {
            GameStatus::InProgress => (false, String::new(), "[]".to_string()),
            GameStatus::Finished {
                scores, reason, ..
            } => {
                let sc: Vec<String> = scores.iter().map(|s| s.to_string()).collect();
                (true, reason, format!("[{}]", sc.join(",")))
            }
        };

        // Partition containers by role: User Hand (owner=P0, Hand), Opponents (owner!=P0, Hand), Table/Board/Discard
        let mut containers: Vec<_> = mgr.containers.values().collect();
        containers.sort_by_key(|c| c.id.0);

        let mut user_hand_cards: Vec<&Card> = Vec::new();
        let mut opponent_summaries: Vec<(String, usize)> = Vec::new();
        let mut table_zones: Vec<(String, Vec<&Card>)> = Vec::new();

        for c in containers {
            let is_hand = matches!(c.kind, crate::core::ContainerKind::Hand(_));
            if is_hand && c.owner == Some(PlayerId(0)) {
                for &cid in &c.cards {
                    if let Some(card) = mgr.card(cid) {
                        user_hand_cards.push(card);
                    }
                }
            } else if is_hand && c.owner.is_some() {
                opponent_summaries.push((c.name.clone(), c.cards.len()));
            } else if !c.cards.is_empty() {
                // Show top cards of public/board/discard zones, or pile count if hidden deck
                let cards: Vec<&Card> = if c.visibility == crate::core::Visibility::Hidden {
                    Vec::new()
                } else {
                    c.cards
                        .iter()
                        .rev()
                        .take(6)
                        .rev()
                        .filter_map(|&cid| mgr.card(cid))
                        .collect()
                };
                if !cards.is_empty() || c.name.contains("Deck") || c.name.contains("Stock") || c.name.contains("Draw") || c.name.contains("Ocean") {
                    table_zones.push((format!("{} ({})", c.name, c.cards.len()), cards));
                }
            }
        }

        let mut out = String::with_capacity(8192);
        out.push_str(&format!(
            "{{\"slug\":\"{}\",\"name\":\"{}\",\"category\":\"{}\",\"summary\":\"{}\",\"finished\":{},\"reason\":\"{}\",\"scores\":{},",
            self.slug,
            escape_json(self.game.name()),
            escape_json(self.game.category().label()),
            escape_json(&self.game.summary()),
            finished,
            escape_json(&reason),
            scores_str,
        ));

        // Feed
        out.push_str("\"feed\":[");
        for (i, line) in self.feed.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!("\"{}\"", escape_json(line)));
        }

        // Opponents
        out.push_str("],\"opponents\":[");
        for (i, (name, count)) in opponent_summaries.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                "{{\"name\":\"{}\",\"count\":{}}}",
                escape_json(name),
                count
            ));
        }

        // Table zones
        out.push_str("],\"zones\":[");
        for (i, (zname, cards)) in table_zones.iter().take(6).enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!("{{\"name\":\"{}\",\"cards\":[", escape_json(zname)));
            for (j, card) in cards.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                let (style, title, sub, color, asset) = card_style_and_text(card);
                out.push_str(&format!(
                    "{{\"id\":{},\"style\":\"{}\",\"title\":\"{}\",\"sub\":\"{}\",\"color\":\"{}\",\"asset\":\"{}\"}}",
                    card.id.0, style, escape_json(&title), escape_json(&sub), color, escape_json(&asset)
                ));
            }
            out.push_str("]}");
        }

        // User hand
        out.push_str("],\"hand\":[");
        for (i, card) in user_hand_cards.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let (style, title, sub, color, asset) = card_style_and_text(card);
            let playable = self.cached_actions.iter().any(|a| {
                describe_action(self.game.as_ref(), a).1 == Some(card.id)
            });
            out.push_str(&format!(
                "{{\"id\":{},\"style\":\"{}\",\"title\":\"{}\",\"sub\":\"{}\",\"color\":\"{}\",\"asset\":\"{}\",\"playable\":{}}}",
                card.id.0, style, escape_json(&title), escape_json(&sub), color, escape_json(&asset), playable
            ));
        }

        // Actions (cap to 14 distinct buttons for clean tablet HUD)
        out.push_str("],\"actions\":[");
        for (i, act) in self.cached_actions.iter().take(14).enumerate() {
            if i > 0 {
                out.push(',');
            }
            let (label, cid) = describe_action(self.game.as_ref(), act);
            out.push_str(&format!(
                "{{\"index\":{},\"label\":\"{}\",\"cardId\":{}}}",
                i,
                escape_json(&label),
                cid.map(|c| c.0.to_string()).unwrap_or_else(|| "null".into())
            ));
        }
        out.push_str("]}");
        out
    }
}
