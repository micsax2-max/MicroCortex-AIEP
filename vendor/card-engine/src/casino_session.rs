use crate::core::{CardId, CardManager, ContainerId, PlayerId, Rank, Suit, Visibility};
use crate::mechanics::{
    evaluate_best, evaluate_omaha, resolve_trick_winner, BettingState, TrickRuleSet,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CasinoMode {
    TexasHoldEm,
    Omaha,
    SevenCardStud,
    Blackjack,
    Baccarat,
    Bridge,
}

impl CasinoMode {
    pub fn from_slug(slug: &str) -> Self {
        match slug.to_ascii_lowercase().as_str() {
            "omaha" => Self::Omaha,
            "stud" => Self::SevenCardStud,
            "blackjack" => Self::Blackjack,
            "baccarat" => Self::Baccarat,
            "bridge" => Self::Bridge,
            _ => Self::TexasHoldEm,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::TexasHoldEm => "holdem",
            Self::Omaha => "omaha",
            Self::SevenCardStud => "stud",
            Self::Blackjack => "blackjack",
            Self::Baccarat => "baccarat",
            Self::Bridge => "bridge",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::TexasHoldEm => "Texas Hold'em",
            Self::Omaha => "Omaha Poker",
            Self::SevenCardStud => "Seven-Card Stud",
            Self::Blackjack => "Blackjack (21)",
            Self::Baccarat => "Baccarat (Punto Banco)",
            Self::Bridge => "Contract Bridge",
        }
    }
}

fn push_card_json(manager: &CardManager, out: &mut String, cid: CardId, force_hidden: bool) {
    if let Some(c) = manager.card(cid) {
        let face_up = c.face_up && !force_hidden;
        let (suit_str, rank_str, rank_num, color_str) = match c.kind.standard() {
            Some((s, r)) => (
                s.asset_slug(),
                r.label(),
                r.value_ace_high(),
                match s.color() {
                    crate::core::CardColor::Red => "red",
                    crate::core::CardColor::Black => "black",
                },
            ),
            None => ("spades", "A", 14, "black"),
        };
        let asset = c.front_asset.as_deref().unwrap_or("");
        out.push_str(&format!(
            "{{\"id\":{},\"suit\":\"{}\",\"rank\":\"{}\",\"value\":{},\"color\":\"{}\",\"faceUp\":{},\"asset\":\"{}\"}}",
            cid.0, suit_str, rank_str, rank_num, color_str, face_up, asset
        ));
    }
}

fn push_pile_json(manager: &CardManager, out: &mut String, container_id: ContainerId, force_hidden: bool) {
    out.push('[');
    let cards = manager.cards_in(container_id);
    for (i, &cid) in cards.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        push_card_json(manager, out, cid, force_hidden);
    }
    out.push(']');
}

fn cards_standard(manager: &CardManager, cid: ContainerId) -> Vec<(Suit, Rank)> {
    manager
        .cards_in(cid)
        .iter()
        .filter_map(|&id| manager.card(id).and_then(|c| c.kind.standard()))
        .collect()
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

// ============================================================================
// 1. POKER TABLE SESSION (Hold'em, Omaha, 7-Card Stud — 6 seats w/ AI)
// ============================================================================

#[derive(Debug, Clone)]
pub struct PokerTable {
    mode: CasinoMode,
    manager: CardManager,
    deck: ContainerId,
    board: ContainerId,
    hands: Vec<ContainerId>,
    names: Vec<&'static str>,
    betting: BettingState,
    dealer_btn: usize,
    street: u8, // 0=Pre/3rd, 1=Flop/4th, 2=Turn/5th, 3=River/6th, 4=7th(Stud), 5=Showdown
    acted: Vec<bool>,
    hand_over: bool,
    status_msg: String,
    last_actions: Vec<String>,
    seed: u64,
}

impl PokerTable {
    pub fn new(mode: CasinoMode, bankroll: i64, seed: u64) -> Self {
        let mut t = Self {
            mode,
            manager: CardManager::new(seed),
            deck: ContainerId(0),
            board: ContainerId(0),
            hands: Vec::new(),
            names: vec!["You", "Elena", "Marcus", "Sora", "Viktor", "Chloe"],
            betting: BettingState::new(6, 2500, 50),
            dealer_btn: 0,
            street: 0,
            acted: vec![false; 6],
            hand_over: false,
            status_msg: String::new(),
            last_actions: vec!["".into(); 6],
            seed,
        };
        t.betting.stacks[0] = bankroll.max(100) as u64;
        t.start_new_hand();
        t
    }

    pub fn bankroll(&self) -> i64 {
        self.betting.stacks[0] as i64
    }

    pub fn start_new_hand(&mut self) {
        self.seed = self.seed.wrapping_add(0x9E37_79B9);
        self.manager = CardManager::new(self.seed);
        self.deck = self.manager.add_pile("Deck", Visibility::Hidden, None);
        self.board = self.manager.add_board_zone("Board", 5, None);
        let _ = self.manager.spawn_standard_decks(self.deck, 1, 0);
        let _ = self.manager.shuffle_container(self.deck);

        self.hands.clear();
        let initial = match self.mode {
            CasinoMode::TexasHoldEm => 2,
            CasinoMode::Omaha => 4,
            CasinoMode::SevenCardStud => 3,
            _ => 2,
        };
        for p in 0..6 {
            let h = self.manager.add_hand(format!("Seat {}", p), PlayerId(p), 7);
            if self.mode == CasinoMode::SevenCardStud {
                // 2 down + 1 up on 3rd street
                let _ = self.manager.draw(self.deck, h, 2, Some(p == 0));
                let _ = self.manager.draw(self.deck, h, 1, Some(true));
            } else {
                let _ = self.manager.draw(self.deck, h, initial, Some(p == 0));
            }
            self.hands.push(h);
            if p > 0 && self.betting.stacks[p] < 200 {
                self.betting.stacks[p] = 2500;
            }
        }
        if self.betting.stacks[0] < 50 {
            self.betting.stacks[0] = 1000;
        }

        self.dealer_btn = (self.dealer_btn + 1) % 6;
        self.betting.folded.fill(false);
        self.betting.all_in.fill(false);
        self.betting.reset_street();
        self.betting.pot = 0;
        self.acted.fill(false);
        self.last_actions = vec!["".into(); 6];
        self.street = 0;
        self.hand_over = false;

        if self.mode == CasinoMode::SevenCardStud {
            for p in 0..6 {
                self.betting.post(p, 15);
            }
            let bring_in = (self.dealer_btn + 1) % 6;
            self.betting.post(bring_in, 25);
            self.last_actions[bring_in] = "Bring-In $25".into();
            self.status_msg = "3rd Street — Your turn to act".into();
        } else {
            let sb = (self.dealer_btn + 1) % 6;
            let bb = (self.dealer_btn + 2) % 6;
            self.betting.post(sb, 25);
            self.betting.post(bb, 50);
            self.last_actions[sb] = "SB $25".into();
            self.last_actions[bb] = "BB $50".into();
            self.status_msg = "Preflop — Your turn to act".into();
        }
    }

    fn street_label(&self) -> &'static str {
        match (self.mode, self.street) {
            (CasinoMode::SevenCardStud, 0) => "3rd Street",
            (CasinoMode::SevenCardStud, 1) => "4th Street",
            (CasinoMode::SevenCardStud, 2) => "5th Street",
            (CasinoMode::SevenCardStud, 3) => "6th Street",
            (CasinoMode::SevenCardStud, 4) => "7th Street",
            (_, 0) => "Pre-Flop",
            (_, 1) => "Flop",
            (_, 2) => "Turn",
            (_, 3) => "River",
            _ => "Showdown",
        }
    }

    fn user_hand_hint(&self) -> String {
        let hole = cards_standard(&self.manager, self.hands[0]);
        let board = cards_standard(&self.manager, self.board);
        let eval = match self.mode {
            CasinoMode::Omaha => evaluate_omaha(&hole, &board),
            CasinoMode::SevenCardStud => evaluate_best(&hole),
            _ => {
                let mut all = hole.clone();
                all.extend_from_slice(&board);
                evaluate_best(&all)
            }
        };
        if let Some(r) = eval {
            format!("{:?}", r.category)
        } else if hole.len() >= 2 && hole[0].1 == hole[1].1 {
            format!("Pocket {}s", hole[0].1)
        } else {
            "High Card".into()
        }
    }

    fn run_ai_turns(&mut self) {
        let mut rng_val = self.seed.wrapping_add(self.betting.pot * 31 + self.street as u64 * 17);
        for p in 1..6 {
            if self.betting.folded[p] || self.betting.all_in[p] {
                continue;
            }
            rng_val = rng_val.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let roll = (rng_val >> 32) % 100;
            let to_call = self.betting.highest_bet.saturating_sub(self.betting.current_bets[p]);

            if to_call == 0 {
                if roll < 22 && self.betting.stacks[p] >= 50 {
                    let _ = self.betting.raise_by(p, 50);
                    self.last_actions[p] = "Bet $50".into();
                } else {
                    self.last_actions[p] = "Check".into();
                }
            } else if to_call > 300 && roll < 45 {
                self.betting.fold(p);
                self.last_actions[p] = "Fold".into();
            } else if roll < 18 {
                self.betting.fold(p);
                self.last_actions[p] = "Fold".into();
            } else if roll > 86 && self.betting.stacks[p] > to_call + 50 {
                let _ = self.betting.raise_by(p, 50);
                self.last_actions[p] = "Raise +$50".into();
            } else {
                let paid = self.betting.call(p);
                self.last_actions[p] = format!("Call ${}", paid);
            }
            self.acted[p] = true;
        }
    }

    fn advance_street(&mut self) {
        let active = self.betting.active_players();
        if active.len() == 1 {
            let w = active[0];
            let pot = self.betting.pot;
            self.betting.award_pot(&[w]);
            self.hand_over = true;
            self.status_msg = format!("{} wins ${} (everyone else folded)", self.names[w], pot);
            return;
        }

        self.betting.reset_street();
        self.acted.fill(false);
        self.street += 1;

        let max_street = if self.mode == CasinoMode::SevenCardStud { 4 } else { 3 };
        if self.street > max_street {
            self.resolve_showdown();
            return;
        }

        match self.mode {
            CasinoMode::SevenCardStud => {
                let face_up = self.street < 4; // 7th street down
                for p in 0..6 {
                    if !self.betting.folded[p] {
                        let _ = self.manager.draw(self.deck, self.hands[p], 1, Some(face_up || p == 0));
                    }
                }
            }
            _ => {
                let deal_n = if self.street == 1 { 3 } else { 1 };
                let _ = self.manager.draw(self.deck, self.board, deal_n, Some(true));
            }
        }

        if self.betting.folded[0] || self.betting.all_in[0] {
            self.run_ai_turns();
            self.advance_street();
        } else {
            self.status_msg = format!("{} — Your turn to act", self.street_label());
        }
    }

    fn resolve_showdown(&mut self) {
        // Reveal all active players' cards
        for p in 0..6 {
            if !self.betting.folded[p] {
                let ids: Vec<CardId> = self.manager.cards_in(self.hands[p]).to_vec();
                for id in ids {
                    if let Some(c) = self.manager.card_mut(id) {
                        c.face_up = true;
                    }
                }
            }
        }
        let board_cards = cards_standard(&self.manager, self.board);
        let active = self.betting.active_players();
        let mut best = None;
        let mut winners = Vec::new();
        for &p in &active {
            let hole = cards_standard(&self.manager, self.hands[p]);
            let r = match self.mode {
                CasinoMode::Omaha => evaluate_omaha(&hole, &board_cards),
                CasinoMode::SevenCardStud => evaluate_best(&hole),
                _ => {
                    let mut all = hole;
                    all.extend_from_slice(&board_cards);
                    evaluate_best(&all)
                }
            };
            if let Some(rank) = r {
                match best {
                    None => {
                        best = Some(rank);
                        winners = vec![p];
                    }
                    Some(cur) if rank > cur => {
                        best = Some(rank);
                        winners = vec![p];
                    }
                    Some(cur) if rank == cur => winners.push(p),
                    _ => {}
                }
            }
        }
        if winners.is_empty() && !active.is_empty() {
            winners.push(active[0]);
        }
        let pot = self.betting.pot;
        self.betting.award_pot(&winners);
        self.hand_over = true;
        let win_names: Vec<&str> = winners.iter().map(|&i| self.names[i]).collect();
        let cat = best.map(|b| format!("{:?}", b.category)).unwrap_or_else(|| "HighCard".into());
        self.status_msg = format!("{} wins ${} with {}!", win_names.join(" & "), pot, cat);
    }

    pub fn apply(&mut self, action: &str, arg1: i64) -> bool {
        if action == "new_hand" {
            self.start_new_hand();
            return true;
        }
        if self.hand_over {
            return false;
        }
        match action {
            "fold" => {
                self.betting.fold(0);
                self.last_actions[0] = "Fold".into();
                self.run_ai_turns();
                self.advance_street();
                true
            }
            "check_call" => {
                let to_call = self.betting.highest_bet.saturating_sub(self.betting.current_bets[0]);
                if to_call == 0 {
                    self.last_actions[0] = "Check".into();
                } else {
                    let paid = self.betting.call(0);
                    self.last_actions[0] = format!("Call ${}", paid);
                }
                self.acted[0] = true;
                self.run_ai_turns();
                // If an AI raised above user, user gets to respond; otherwise advance street
                if self.betting.current_bets[0] < self.betting.highest_bet && !self.betting.all_in[0] {
                    self.status_msg = format!(
                        "Opponent raised! ${} to call",
                        self.betting.highest_bet - self.betting.current_bets[0]
                    );
                } else {
                    self.advance_street();
                }
                true
            }
            "raise" => {
                let extra = (arg1.max(25)) as u64;
                let paid = self.betting.raise_by(0, extra).unwrap_or(0);
                self.last_actions[0] = format!("Raise ${}", paid);
                self.acted[0] = true;
                self.run_ai_turns();
                self.advance_street();
                true
            }
            "all_in" => {
                let rem = self.betting.stacks[0];
                self.betting.post(0, rem);
                self.last_actions[0] = format!("ALL IN ${}", rem);
                self.acted[0] = true;
                self.run_ai_turns();
                self.advance_street();
                true
            }
            _ => false,
        }
    }

    pub fn to_json(&self) -> String {
        let to_call = self.betting.highest_bet.saturating_sub(self.betting.current_bets[0]);
        let mut out = String::with_capacity(4096);
        out.push_str(&format!(
            "{{\"game\":\"{}\",\"title\":\"{}\",\"bankroll\":{},\"pot\":{},\"toCall\":{},\"street\":\"{}\",\"handOver\":{},\"dealerBtn\":{},\"handHint\":\"{}\",\"status\":\"{}\",\"board\":",
            self.mode.slug(),
            self.mode.title(),
            self.betting.stacks[0],
            self.betting.pot,
            to_call,
            self.street_label(),
            self.hand_over,
            self.dealer_btn,
            escape_json(&self.user_hand_hint()),
            escape_json(&self.status_msg),
        ));
        push_pile_json(&self.manager, &mut out, self.board, false);
        out.push_str(",\"seats\":[");
        for p in 0..6 {
            if p > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                "{{\"seat\":{},\"name\":\"{}\",\"stack\":{},\"bet\":{},\"folded\":{},\"lastAction\":\"{}\",\"cards\":",
                p,
                self.names[p],
                self.betting.stacks[p],
                self.betting.current_bets[p],
                self.betting.folded[p],
                escape_json(&self.last_actions[p])
            ));
            push_pile_json(&self.manager, &mut out, self.hands[p], false);
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

// ============================================================================
// 2. BLACKJACK TABLE (6-Deck Shoe, up to 3 simultaneous hands, Split/Double/Insurance)
// ============================================================================

#[derive(Debug, Clone)]
pub struct BlackjackTable {
    manager: CardManager,
    shoe: ContainerId,
    dealer: ContainerId,
    spot_hands: Vec<ContainerId>, // up to 3 initial spots + splits
    spot_bets: Vec<u64>,
    spot_results: Vec<String>,
    active_spot: usize,
    phase: String, // "betting" | "playing" | "settled"
    bankroll: i64,
    insurance_bet: u64,
    status_msg: String,
    seed: u64,
}

impl BlackjackTable {
    pub fn new(bankroll: i64, seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let shoe = manager.add_pile("6-Deck Shoe", Visibility::Hidden, None);
        let _ = manager.spawn_standard_decks(shoe, 6, 0);
        let _ = manager.shuffle_container(shoe);
        let dealer = manager.add_hand("Dealer", PlayerId(9), 12);
        let mut spot_hands = Vec::new();
        for i in 0..3 {
            spot_hands.push(manager.add_hand(format!("Spot {}", i + 1), PlayerId(i), 12));
        }
        Self {
            manager,
            shoe,
            dealer,
            spot_hands,
            spot_bets: vec![25, 0, 0],
            spot_results: vec!["".into(); 3],
            active_spot: 0,
            phase: "betting".into(),
            bankroll: bankroll.max(100) - 25,
            insurance_bet: 0,
            status_msg: "Place chips on Spots 1–3, then tap DEAL".into(),
            seed,
        }
    }

    pub fn bankroll(&self) -> i64 {
        self.bankroll
    }

    fn ensure_shoe(&mut self) {
        if self.manager.cards_in(self.shoe).len() < 52 {
            self.seed = self.seed.wrapping_add(0x55AA);
            let old_bank = self.bankroll;
            let bets = self.spot_bets.clone();
            *self = Self::new(old_bank + bets.iter().sum::<u64>() as i64, self.seed);
        }
    }

    fn hand_val(&self, cid: ContainerId) -> (u8, bool) {
        let mut total = 0u8;
        let mut aces = 0u8;
        for &id in self.manager.cards_in(cid) {
            if let Some(c) = self.manager.card(id) {
                if !c.face_up {
                    continue;
                }
                if let Some((_, r)) = c.kind.standard() {
                    total += r.blackjack_value();
                    if r == Rank::Ace {
                        aces += 1;
                    }
                }
            }
        }
        while total > 21 && aces > 0 {
            total -= 10;
            aces -= 1;
        }
        (total, aces > 0)
    }

    fn can_split_active(&self) -> bool {
        if self.phase != "playing" || self.spot_hands.len() >= 4 {
            return false;
        }
        let cid = self.spot_hands[self.active_spot];
        let cards = self.manager.cards_in(cid);
        if cards.len() != 2 || self.bankroll < self.spot_bets[self.active_spot] as i64 {
            return false;
        }
        let v0 = self.manager.card(cards[0]).and_then(|c| c.kind.standard()).map(|(_, r)| r.blackjack_value());
        let v1 = self.manager.card(cards[1]).and_then(|c| c.kind.standard()).map(|(_, r)| r.blackjack_value());
        v0.is_some() && v0 == v1
    }

    fn can_insurance(&self) -> bool {
        if self.phase != "playing" || self.insurance_bet > 0 {
            return false;
        }
        let d_cards = self.manager.cards_in(self.dealer);
        if let Some(&first) = d_cards.first() {
            return self.manager.card(first).and_then(|c| c.kind.standard()).map(|(_, r)| r == Rank::Ace).unwrap_or(false);
        }
        false
    }

    fn advance_or_dealer(&mut self) {
        for next in (self.active_spot + 1)..self.spot_hands.len() {
            if self.spot_bets[next] > 0 && self.hand_val(self.spot_hands[next]).0 < 21 {
                self.active_spot = next;
                self.status_msg = format!("Spot {}'s turn — Hit, Stand, or Double", next + 1);
                return;
            }
        }
        // Reveal dealer hole card & run Dealer AI (hits soft 17, stands hard 17)
        let d_ids: Vec<CardId> = self.manager.cards_in(self.dealer).to_vec();
        for id in d_ids {
            if let Some(c) = self.manager.card_mut(id) {
                c.face_up = true;
            }
        }
        loop {
            let (dv, soft) = self.hand_val(self.dealer);
            if dv < 17 || (dv == 17 && soft) {
                let _ = self.manager.draw(self.shoe, self.dealer, 1, Some(true));
            } else {
                break;
            }
        }
        let dealer_val = self.hand_val(self.dealer).0;
        let dealer_bj = dealer_val == 21 && self.manager.cards_in(self.dealer).len() == 2;
        if self.insurance_bet > 0 && dealer_bj {
            self.bankroll += (self.insurance_bet * 3) as i64;
        }

        let mut total_won: i64 = 0;
        for i in 0..self.spot_hands.len() {
            let w = self.spot_bets[i] as i64;
            if w == 0 {
                continue;
            }
            let pv = self.hand_val(self.spot_hands[i]).0;
            let nat = pv == 21 && self.manager.cards_in(self.spot_hands[i]).len() == 2;
            if pv > 21 {
                self.spot_results[i] = "BUST".into();
            } else if nat && !dealer_bj {
                let pay = w + (w * 3) / 2;
                self.bankroll += pay;
                total_won += pay - w;
                self.spot_results[i] = format!("BLACKJACK +${}", (w * 3) / 2);
            } else if dealer_val > 21 || pv > dealer_val {
                self.bankroll += w * 2;
                total_won += w;
                self.spot_results[i] = format!("WIN +${}", w);
            } else if pv == dealer_val {
                self.bankroll += w;
                self.spot_results[i] = "PUSH".into();
            } else {
                self.spot_results[i] = "DEALER WINS".into();
            }
        }
        self.phase = "settled".into();
        self.status_msg = format!(
            "Dealer has {} • Net {}",
            dealer_val,
            if total_won > 0 { format!("+${}", total_won) } else { "Round complete".into() }
        );
    }

    pub fn apply(&mut self, action: &str, arg1: i64, arg2: i64) -> bool {
        match action {
            "add_chip" if self.phase == "betting" => {
                let spot = (arg1 as usize).min(2);
                let amt = arg2.max(1) as u64;
                if self.bankroll >= amt as i64 {
                    self.bankroll -= amt as i64;
                    self.spot_bets[spot] += amt;
                    return true;
                }
                false
            }
            "clear_bets" if self.phase == "betting" => {
                let sum: u64 = self.spot_bets.iter().sum();
                self.bankroll += sum as i64;
                self.spot_bets.fill(0);
                true
            }
            "deal" if self.phase == "betting" => {
                if self.spot_bets.iter().sum::<u64>() == 0 {
                    if self.bankroll >= 25 {
                        self.bankroll -= 25;
                        self.spot_bets[0] = 25;
                    } else {
                        return false;
                    }
                }
                self.ensure_shoe();
                // Clear old cards
                let discard = self.manager.add_pile("Discard", Visibility::Hidden, None);
                let d_old: Vec<CardId> = self.manager.cards_in(self.dealer).to_vec();
                let _ = self.manager.move_cards(&d_old, discard, Some(false));
                for &h in &self.spot_hands {
                    let old: Vec<CardId> = self.manager.cards_in(h).to_vec();
                    let _ = self.manager.move_cards(&old, discard, Some(false));
                }
                self.spot_hands.truncate(3);
                self.spot_bets.truncate(3);
                self.spot_results = vec!["".into(); 3];
                self.insurance_bet = 0;

                // Deal 2 cards to every bet spot + dealer (1 up, 1 hole down)
                for i in 0..3 {
                    if self.spot_bets[i] > 0 {
                        let _ = self.manager.draw(self.shoe, self.spot_hands[i], 2, Some(true));
                    }
                }
                let _ = self.manager.draw(self.shoe, self.dealer, 1, Some(true));
                let _ = self.manager.draw(self.shoe, self.dealer, 1, Some(false));

                self.phase = "playing".into();
                if let Some(first_active) = (0..3).find(|&i| self.spot_bets[i] > 0 && self.hand_val(self.spot_hands[i]).0 < 21) {
                    self.active_spot = first_active;
                    self.status_msg = format!("Spot {}'s turn — Hit, Stand, or Double", first_active + 1);
                } else {
                    self.active_spot = 0;
                    self.advance_or_dealer();
                }
                true
            }
            "hit" if self.phase == "playing" => {
                let h = self.spot_hands[self.active_spot];
                let _ = self.manager.draw(self.shoe, h, 1, Some(true));
                if self.hand_val(h).0 >= 21 {
                    self.advance_or_dealer();
                }
                true
            }
            "stand" if self.phase == "playing" => {
                self.advance_or_dealer();
                true
            }
            "double" if self.phase == "playing" => {
                let w = self.spot_bets[self.active_spot];
                if self.bankroll >= w as i64 {
                    self.bankroll -= w as i64;
                    self.spot_bets[self.active_spot] += w;
                    let h = self.spot_hands[self.active_spot];
                    let _ = self.manager.draw(self.shoe, h, 1, Some(true));
                    self.advance_or_dealer();
                    return true;
                }
                false
            }
            "split" if self.can_split_active() => {
                let src = self.spot_hands[self.active_spot];
                let w = self.spot_bets[self.active_spot];
                let second = self.manager.cards_in(src)[1];
                let new_h = self.manager.add_hand("Split Hand", PlayerId(self.spot_hands.len()), 12);
                let _ = self.manager.move_card(second, new_h, Some(true));
                let _ = self.manager.draw(self.shoe, src, 1, Some(true));
                let _ = self.manager.draw(self.shoe, new_h, 1, Some(true));
                self.bankroll -= w as i64;
                self.spot_hands.push(new_h);
                self.spot_bets.push(w);
                self.spot_results.push("".into());
                true
            }
            "insurance" if self.can_insurance() => {
                let ins = (self.spot_bets[self.active_spot] / 2).max(5);
                if self.bankroll >= ins as i64 {
                    self.bankroll -= ins as i64;
                    self.insurance_bet = ins;
                    self.status_msg = format!("Insurance placed (${})", ins);
                    return true;
                }
                false
            }
            "new_round" if self.phase == "settled" => {
                self.spot_hands.truncate(3);
                self.spot_bets = vec![0, 0, 0];
                self.spot_results = vec!["".into(); 3];
                self.phase = "betting".into();
                self.status_msg = "Tap or drag chips onto Spots 1–3, then tap DEAL".into();
                true
            }
            _ => false,
        }
    }

    pub fn to_json(&self) -> String {
        let (dv, dsoft) = self.hand_val(self.dealer);
        let mut out = String::with_capacity(4096);
        out.push_str(&format!(
            "{{\"game\":\"blackjack\",\"title\":\"Blackjack (21)\",\"bankroll\":{},\"phase\":\"{}\",\"activeSpot\":{},\"shoeCount\":{},\"dealerValue\":{},\"dealerSoft\":{},\"canSplit\":{},\"canInsurance\":{},\"status\":\"{}\",\"dealerCards\":",
            self.bankroll,
            self.phase,
            self.active_spot,
            self.manager.cards_in(self.shoe).len(),
            dv,
            dsoft,
            self.can_split_active(),
            self.can_insurance(),
            escape_json(&self.status_msg),
        ));
        push_pile_json(&self.manager, &mut out, self.dealer, false);
        out.push_str(",\"spots\":[");
        for i in 0..self.spot_hands.len() {
            if i > 0 {
                out.push(',');
            }
            let (pv, psoft) = self.hand_val(self.spot_hands[i]);
            out.push_str(&format!(
                "{{\"index\":{},\"bet\":{},\"value\":{},\"soft\":{},\"result\":\"{}\",\"cards\":",
                i,
                self.spot_bets[i],
                pv,
                psoft,
                escape_json(&self.spot_results[i])
            ));
            push_pile_json(&self.manager, &mut out, self.spot_hands[i], false);
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

// ============================================================================
// 3. BACCARAT (Punto Banco — 8-deck shoe, Side Bets, Official 3rd-Card Tableau, Bead Plate)
// ============================================================================

#[derive(Debug, Clone)]
pub struct BaccaratTable {
    manager: CardManager,
    shoe: ContainerId,
    player_hand: ContainerId,
    banker_hand: ContainerId,
    // 0=Player, 1=Banker, 2=Tie, 3=PlayerPair, 4=BankerPair
    bets: [u64; 5],
    bankroll: i64,
    bead_plate: Vec<&'static str>, // "P", "B", "T"
    last_outcome: String,
    status_msg: String,
}

impl BaccaratTable {
    pub fn new(bankroll: i64, seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let shoe = manager.add_pile("8-Deck Shoe", Visibility::Hidden, None);
        let _ = manager.spawn_standard_decks(shoe, 8, 0);
        let _ = manager.shuffle_container(shoe);
        let player_hand = manager.add_hand("Player", PlayerId(0), 3);
        let banker_hand = manager.add_hand("Banker", PlayerId(1), 3);
        Self {
            manager,
            shoe,
            player_hand,
            banker_hand,
            bets: [0; 5],
            bankroll: bankroll.max(100),
            bead_plate: Vec::new(),
            last_outcome: String::new(),
            status_msg: "Place chips on Player, Banker, Tie, or Pairs, then tap DEAL".into(),
        }
    }

    pub fn bankroll(&self) -> i64 {
        self.bankroll
    }

    fn points(&self, cid: ContainerId) -> u8 {
        let sum: u8 = self
            .manager
            .cards_in(cid)
            .iter()
            .filter_map(|&id| self.manager.card(id).and_then(|c| c.kind.standard()))
            .map(|(_, r)| r.baccarat_value())
            .sum();
        sum % 10
    }

    fn is_pair(&self, cid: ContainerId) -> bool {
        let cards = self.manager.cards_in(cid);
        if cards.len() < 2 {
            return false;
        }
        let r0 = self.manager.card(cards[0]).and_then(|c| c.kind.standard()).map(|(_, r)| r);
        let r1 = self.manager.card(cards[1]).and_then(|c| c.kind.standard()).map(|(_, r)| r);
        r0.is_some() && r0 == r1
    }

    pub fn apply(&mut self, action: &str, arg1: i64, arg2: i64) -> bool {
        match action {
            "add_chip" => {
                let zone = (arg1 as usize).min(4);
                let amt = arg2.max(1) as u64;
                if self.bankroll >= amt as i64 {
                    self.bankroll -= amt as i64;
                    self.bets[zone] += amt;
                    return true;
                }
                false
            }
            "clear_bets" => {
                let sum: u64 = self.bets.iter().sum();
                self.bankroll += sum as i64;
                self.bets = [0; 5];
                true
            }
            "deal" => {
                if self.bets.iter().sum::<u64>() == 0 {
                    if self.bankroll >= 25 {
                        self.bankroll -= 25;
                        self.bets[1] = 25; // default Banker bet
                    } else {
                        return false;
                    }
                }
                let disc = self.manager.add_pile("Disc", Visibility::Hidden, None);
                let p_old: Vec<CardId> = self.manager.cards_in(self.player_hand).to_vec();
                let b_old: Vec<CardId> = self.manager.cards_in(self.banker_hand).to_vec();
                let _ = self.manager.move_cards(&p_old, disc, Some(false));
                let _ = self.manager.move_cards(&b_old, disc, Some(false));

                let _ = self.manager.draw(self.shoe, self.player_hand, 2, Some(true));
                let _ = self.manager.draw(self.shoe, self.banker_hand, 2, Some(true));

                let p_pair = self.is_pair(self.player_hand);
                let b_pair = self.is_pair(self.banker_hand);
                let mut p_pts = self.points(self.player_hand);
                let mut b_pts = self.points(self.banker_hand);

                // Official Punto Banco 3rd-card tableau
                if p_pts < 8 && b_pts < 8 {
                    let mut p3_val: Option<u8> = None;
                    if p_pts <= 5 {
                        if let Ok(drawn) = self.manager.draw(self.shoe, self.player_hand, 1, Some(true)) {
                            if let Some(&cid) = drawn.first() {
                                p3_val = self.manager.card(cid).and_then(|c| c.kind.standard()).map(|(_, r)| r.baccarat_value());
                            }
                        }
                    }
                    let banker_draws = match p3_val {
                        None => b_pts <= 5,
                        Some(p3) => match b_pts {
                            0..=2 => true,
                            3 => p3 != 8,
                            4 => (2..=7).contains(&p3),
                            5 => (4..=7).contains(&p3),
                            6 => (6..=7).contains(&p3),
                            _ => false,
                        },
                    };
                    if banker_draws {
                        let _ = self.manager.draw(self.shoe, self.banker_hand, 1, Some(true));
                    }
                    p_pts = self.points(self.player_hand);
                    b_pts = self.points(self.banker_hand);
                }

                let mut payout: i64 = 0;
                let code = if p_pts > b_pts {
                    payout += (self.bets[0] * 2) as i64;
                    self.last_outcome = format!("PLAYER WINS ({} vs {})", p_pts, b_pts);
                    "P"
                } else if b_pts > p_pts {
                    payout += self.bets[1] as i64 + (self.bets[1] * 95 / 100) as i64;
                    self.last_outcome = format!("BANKER WINS ({} vs {})", b_pts, p_pts);
                    "B"
                } else {
                    payout += (self.bets[0] + self.bets[1]) as i64; // push
                    payout += (self.bets[2] * 9) as i64; // 8:1 Tie
                    self.last_outcome = format!("TIE ({} - {})", p_pts, b_pts);
                    "T"
                };
                if p_pair && self.bets[3] > 0 {
                    payout += (self.bets[3] * 12) as i64; // 11:1 Pair
                }
                if b_pair && self.bets[4] > 0 {
                    payout += (self.bets[4] * 12) as i64;
                }
                self.bankroll += payout;
                self.bead_plate.push(code);
                if self.bead_plate.len() > 24 {
                    self.bead_plate.remove(0);
                }
                self.status_msg = format!("{} • Payout ${}", self.last_outcome, payout);
                self.bets = [0; 5];
                true
            }
            _ => false,
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(4096);
        out.push_str(&format!(
            "{{\"game\":\"baccarat\",\"title\":\"Baccarat (Punto Banco)\",\"bankroll\":{},\"shoeCount\":{},\"playerPoints\":{},\"bankerPoints\":{},\"bets\":[{},{},{},{},{}],\"status\":\"{}\",\"playerCards\":",
            self.bankroll,
            self.manager.cards_in(self.shoe).len(),
            self.points(self.player_hand),
            self.points(self.banker_hand),
            self.bets[0],
            self.bets[1],
            self.bets[2],
            self.bets[3],
            self.bets[4],
            escape_json(&self.status_msg),
        ));
        push_pile_json(&self.manager, &mut out, self.player_hand, false);
        out.push_str(",\"bankerCards\":");
        push_pile_json(&self.manager, &mut out, self.banker_hand, false);
        out.push_str(",\"beadPlate\":[");
        for (i, b) in self.bead_plate.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!("\"{}\"", b));
        }
        out.push_str("]}");
        out
    }
}

// ============================================================================
// 4. CONTRACT BRIDGE TABLE (4-Seat Square Table: South=User, W/N/E=AI, Bidding Box + HCP)
// ============================================================================

#[derive(Debug, Clone)]
pub struct BridgeTable {
    manager: CardManager,
    hands: [ContainerId; 4], // 0=South(User), 1=West, 2=North(Partner), 3=East
    trick_zone: ContainerId,
    phase: String, // "bidding" | "playing" | "finished"
    contract_level: u8,
    contract_suit: Option<Suit>, // None = NoTrump
    declarer: usize,
    doubled: u8, // 0=none, 1=X, 2=XX
    current_trick: Vec<(usize, CardId, Suit, Rank)>,
    turn: usize,
    tricks_ns: u8,
    tricks_ew: u8,
    status_msg: String,
    seed: u64,
}

impl BridgeTable {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let trick_zone = manager.add_board_zone("Trick", 4, None);
        let _ = manager.spawn_standard_decks(deck, 1, 0);
        let _ = manager.shuffle_container(deck);

        let mut hands = [ContainerId(0); 4];
        for p in 0..4 {
            let h = manager.add_hand(format!("Seat {}", p), PlayerId(p), 13);
            let _ = manager.draw(deck, h, 13, Some(p == 0));
            hands[p] = h;
        }
        let mut t = Self {
            manager,
            hands,
            trick_zone,
            phase: "bidding".into(),
            contract_level: 0,
            contract_suit: None,
            declarer: 0,
            doubled: 0,
            current_trick: Vec::new(),
            turn: 0,
            tricks_ns: 0,
            tricks_ew: 0,
            status_msg: "Bidding Phase — Choose your contract or Pass".into(),
            seed,
        };
        t.sort_hand(0);
        t.sort_hand(2);
        t
    }

    fn sort_hand(&mut self, seat: usize) {
        let hid = self.hands[seat];
        let mut cards: Vec<CardId> = self.manager.cards_in(hid).to_vec();
        cards.sort_by_key(|&id| {
            self.manager
                .card(id)
                .and_then(|c| c.kind.standard())
                .map(|(s, r)| (s as u8, std::cmp::Reverse(r as u8)))
                .unwrap_or((0, std::cmp::Reverse(0)))
        });
        if let Some(c) = self.manager.container_mut(hid) {
            c.cards = cards;
        }
    }

    fn hcp(&self, seat: usize) -> u8 {
        self.manager
            .cards_in(self.hands[seat])
            .iter()
            .filter_map(|&id| self.manager.card(id).and_then(|c| c.kind.standard()))
            .map(|(_, r)| match r {
                Rank::Ace => 4,
                Rank::King => 3,
                Rank::Queen => 2,
                Rank::Jack => 1,
                _ => 0,
            })
            .sum()
    }

    fn legal_cards(&self, seat: usize) -> Vec<CardId> {
        let hand = self.manager.cards_in(self.hands[seat]);
        if let Some(&(_, _, led, _)) = self.current_trick.first() {
            let follow: Vec<CardId> = hand
                .iter()
                .copied()
                .filter(|&id| {
                    self.manager
                        .card(id)
                        .and_then(|c| c.kind.standard())
                        .map(|(s, _)| s == led)
                        .unwrap_or(false)
                })
                .collect();
            if !follow.is_empty() {
                return follow;
            }
        }
        hand.to_vec()
    }

    fn play_card_internal(&mut self, seat: usize, cid: CardId) {
        let (s, r) = match self.manager.card(cid).and_then(|c| c.kind.standard()) {
            Some(x) => x,
            None => return,
        };
        let _ = self.manager.move_card(cid, self.trick_zone, Some(true));
        self.current_trick.push((seat, cid, s, r));

        if self.current_trick.len() == 4 {
            let plays: Vec<(PlayerId, Suit, Rank)> = self
                .current_trick
                .iter()
                .map(|&(p, _, s, r)| (PlayerId(p), s, r))
                .collect();
            let winner = resolve_trick_winner(&plays, self.contract_suit, TrickRuleSet::StandardAceHigh)
                .unwrap_or(PlayerId(0))
                .0;
            if winner % 2 == 0 {
                self.tricks_ns += 1;
            } else {
                self.tricks_ew += 1;
            }
            self.current_trick.clear();
            self.turn = winner;
            let names = ["South (You)", "West", "North (Partner)", "East"];
            self.status_msg = format!("{} won the trick (NS {} – EW {})", names[winner], self.tricks_ns, self.tricks_ew);

            if self.tricks_ns + self.tricks_ew == 13 {
                let target = 6 + self.contract_level;
                let decl_tricks = if self.declarer % 2 == 0 { self.tricks_ns } else { self.tricks_ew };
                self.phase = "finished".into();
                self.status_msg = format!(
                    "Contract {}! (Needed {}, took {} — NS {} vs EW {})",
                    if decl_tricks >= target { "MADE" } else { "SET" },
                    target,
                    decl_tricks,
                    self.tricks_ns,
                    self.tricks_ew
                );
            }
        } else {
            self.turn = (seat + 1) % 4;
        }
    }

    fn run_ai_until_user(&mut self) {
        while self.phase == "playing" && self.turn != 0 {
            let seat = self.turn;
            let legal = self.legal_cards(seat);
            if let Some(&pick) = legal.first() {
                self.play_card_internal(seat, pick);
            } else {
                break;
            }
        }
    }

    pub fn apply(&mut self, action: &str, arg1: i64, arg2: i64) -> bool {
        match action {
            "new_hand" => {
                self.seed = self.seed.wrapping_add(0x7F4A);
                *self = Self::new(self.seed);
                true
            }
            "bid" if self.phase == "bidding" => {
                // arg1 = level (0 = Pass, 1..=7 = bid, 8 = Double, 9 = Redouble)
                // arg2 = suit (0=Clubs, 1=Diamonds, 2=Hearts, 3=Spades, 4=NT)
                if arg1 == 0 {
                    // Partner North bids 1NT or 2S based on combined HCP
                    self.contract_level = 1;
                    self.contract_suit = None;
                    self.declarer = 2; // Partner declares -> User sees dummy!
                } else if arg1 == 8 {
                    self.doubled = 1;
                    return true;
                } else if arg1 == 9 {
                    self.doubled = 2;
                    return true;
                } else {
                    self.contract_level = (arg1 as u8).clamp(1, 7);
                    self.contract_suit = match arg2 {
                        0 => Some(Suit::Clubs),
                        1 => Some(Suit::Diamonds),
                        2 => Some(Suit::Hearts),
                        3 => Some(Suit::Spades),
                        _ => None,
                    };
                    self.declarer = 0;
                }
                // Reveal North (Dummy) face up
                let n_ids: Vec<CardId> = self.manager.cards_in(self.hands[2]).to_vec();
                for id in n_ids {
                    if let Some(c) = self.manager.card_mut(id) {
                        c.face_up = true;
                    }
                }
                self.phase = "playing".into();
                self.turn = (self.declarer + 1) % 4;
                self.run_ai_until_user();
                if self.phase == "playing" {
                    self.status_msg = format!(
                        "Contract {}{} — Your turn to play",
                        self.contract_level,
                        self.contract_suit.map(|s| s.symbol()).unwrap_or("NT")
                    );
                }
                true
            }
            "play_card" if self.phase == "playing" && self.turn == 0 => {
                let cid = CardId(arg1 as u64);
                if !self.legal_cards(0).contains(&cid) {
                    return false;
                }
                self.play_card_internal(0, cid);
                self.run_ai_until_user();
                true
            }
            _ => false,
        }
    }

    pub fn to_json(&self) -> String {
        let legal = self.legal_cards(0);
        let contract_str = if self.contract_level == 0 {
            "Bidding".into()
        } else {
            let dbl = match self.doubled {
                1 => " X",
                2 => " XX",
                _ => "",
            };
            format!(
                "{}{}{}",
                self.contract_level,
                self.contract_suit.map(|s| s.symbol()).unwrap_or("NT"),
                dbl
            )
        };
        let mut out = String::with_capacity(4096);
        out.push_str(&format!(
            "{{\"game\":\"bridge\",\"title\":\"Contract Bridge\",\"phase\":\"{}\",\"contract\":\"{}\",\"hcp\":{},\"tricksNS\":{},\"tricksEW\":{},\"westCount\":{},\"eastCount\":{},\"status\":\"{}\",\"southHand\":",
            self.phase,
            contract_str,
            self.hcp(0),
            self.tricks_ns,
            self.tricks_ew,
            self.manager.cards_in(self.hands[1]).len(),
            self.manager.cards_in(self.hands[3]).len(),
            escape_json(&self.status_msg),
        ));
        push_pile_json(&self.manager, &mut out, self.hands[0], false);
        out.push_str(",\"northDummy\":");
        push_pile_json(&self.manager, &mut out, self.hands[2], self.phase == "bidding");
        out.push_str(",\"legalIds\":[");
        for (i, cid) in legal.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&cid.0.to_string());
        }
        out.push_str("],\"trick\":[");
        for (i, &(seat, cid, _, _)) in self.current_trick.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!("{{\"seat\":{},\"card\":", seat));
            push_card_json(&self.manager, &mut out, cid, false);
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

// ============================================================================
// UNIFIED CASINO SESSION WRAPPER
// ============================================================================

#[derive(Debug, Clone)]
pub enum CasinoSession {
    Poker(PokerTable),
    Blackjack(BlackjackTable),
    Baccarat(BaccaratTable),
    Bridge(BridgeTable),
}

impl CasinoSession {
    pub fn new(slug: &str, bankroll: i64, seed: u64) -> Self {
        match CasinoMode::from_slug(slug) {
            m @ (CasinoMode::TexasHoldEm | CasinoMode::Omaha | CasinoMode::SevenCardStud) => {
                Self::Poker(PokerTable::new(m, bankroll, seed))
            }
            CasinoMode::Blackjack => Self::Blackjack(BlackjackTable::new(bankroll, seed)),
            CasinoMode::Baccarat => Self::Baccarat(BaccaratTable::new(bankroll, seed)),
            CasinoMode::Bridge => Self::Bridge(BridgeTable::new(seed)),
        }
    }

    pub fn apply(&mut self, action: &str, arg1: i64, arg2: i64) -> bool {
        match self {
            Self::Poker(p) => p.apply(action, arg1),
            Self::Blackjack(b) => b.apply(action, arg1, arg2),
            Self::Baccarat(b) => b.apply(action, arg1, arg2),
            Self::Bridge(b) => b.apply(action, arg1, arg2),
        }
    }

    pub fn state_json(&self) -> String {
        match self {
            Self::Poker(p) => p.to_json(),
            Self::Blackjack(b) => b.to_json(),
            Self::Baccarat(b) => b.to_json(),
            Self::Bridge(b) => b.to_json(),
        }
    }
}
