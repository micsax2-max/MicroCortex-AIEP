use crate::core::{CardId, CardManager, ContainerId, EngineError, PlayerId, Rank, Suit, Visibility};
use crate::mechanics::{
    evaluate_best, evaluate_omaha, resolve_trick_winner, BaccaratSide, BettingState, CardGame,
    GameAction, GameCategory, GameEvent, GameId, GameStatus, TrickRuleSet,
};

// ============================================================================
// 1. POKER (Texas Hold'em, Omaha, Seven-Card Stud)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PokerVariant {
    TexasHoldEm,
    Omaha,
    SevenCardStud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PokerStreet {
    PreflopOrThird,
    FlopOrFourth,
    TurnOrFifth,
    RiverOrSixth,
    Seventh,
    Showdown,
}

#[derive(Debug, Clone)]
pub struct PokerGame {
    variant: PokerVariant,
    manager: CardManager,
    deck: ContainerId,
    board: ContainerId,
    hands: Vec<ContainerId>,
    betting: BettingState,
    street: PokerStreet,
    turn: usize,
    acted_this_street: Vec<bool>,
    status: GameStatus,
}

impl PokerGame {
    pub fn new(variant: PokerVariant, num_players: usize, seed: u64) -> Self {
        let players = num_players.clamp(2, 8);
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let board = manager.add_board_zone("Community Board", 5, None);
        let _ = manager.spawn_standard_decks(deck, 1, 0);
        let _ = manager.shuffle_container(deck);

        let mut hands = Vec::with_capacity(players);
        let initial_deal = match variant {
            PokerVariant::TexasHoldEm => 2,
            PokerVariant::Omaha => 4,
            PokerVariant::SevenCardStud => 3,
        };
        for p in 0..players {
            let h = manager.add_hand(format!("Player {} Hand", p), PlayerId(p), 7);
            let _ = manager.draw(deck, h, initial_deal, Some(false));
            hands.push(h);
        }

        let mut betting = BettingState::new(players, 1000, 20);
        match variant {
            PokerVariant::SevenCardStud => {
                for p in 0..players {
                    betting.post(p, 10); // ante
                }
            }
            _ => {
                betting.post(0, 10); // small blind
                betting.post(1 % players, 20); // big blind
            }
        }

        let start_turn = match variant {
            PokerVariant::SevenCardStud => 0,
            _ => 2 % players,
        };

        Self {
            variant,
            manager,
            deck,
            board,
            hands,
            betting,
            street: PokerStreet::PreflopOrThird,
            turn: start_turn,
            acted_this_street: vec![false; players],
            status: GameStatus::InProgress,
        }
    }

    fn advance_turn_or_street(&mut self, events: &mut Vec<GameEvent>) {
        let active = self.betting.active_players();
        if active.len() == 1 {
            let winner = active[0];
            self.betting.award_pot(&[winner]);
            self.status = GameStatus::Finished {
                winners: vec![PlayerId(winner)],
                scores: self.betting.stacks.iter().map(|&s| s as i64).collect(),
                reason: format!("Player {} wins uncontested pot", winner),
            };
            events.push(GameEvent::new("win", "All opponents folded"));
            return;
        }

        // Check if street betting is complete
        let street_done = active.iter().all(|&p| {
            self.betting.all_in[p]
                || (self.acted_this_street[p]
                    && self.betting.current_bets[p] == self.betting.highest_bet)
        });

        if street_done {
            self.advance_street(events);
        } else {
            let n = self.hands.len();
            for offset in 1..=n {
                let next = (self.turn + offset) % n;
                if !self.betting.folded[next] && !self.betting.all_in[next] {
                    self.turn = next;
                    return;
                }
            }
            self.advance_street(events);
        }
    }

    fn advance_street(&mut self, events: &mut Vec<GameEvent>) {
        self.betting.reset_street();
        self.acted_this_street.fill(false);

        let next_street = match (self.variant, self.street) {
            (PokerVariant::SevenCardStud, PokerStreet::PreflopOrThird) => {
                self.deal_stud_card(true);
                PokerStreet::FlopOrFourth
            }
            (PokerVariant::SevenCardStud, PokerStreet::FlopOrFourth) => {
                self.deal_stud_card(true);
                PokerStreet::TurnOrFifth
            }
            (PokerVariant::SevenCardStud, PokerStreet::TurnOrFifth) => {
                self.deal_stud_card(true);
                PokerStreet::RiverOrSixth
            }
            (PokerVariant::SevenCardStud, PokerStreet::RiverOrSixth) => {
                self.deal_stud_card(false);
                PokerStreet::Seventh
            }
            (PokerVariant::SevenCardStud, PokerStreet::Seventh) => PokerStreet::Showdown,
            (_, PokerStreet::PreflopOrThird) => {
                let _ = self.manager.draw(self.deck, self.board, 3, Some(true));
                PokerStreet::FlopOrFourth
            }
            (_, PokerStreet::FlopOrFourth) => {
                let _ = self.manager.draw(self.deck, self.board, 1, Some(true));
                PokerStreet::TurnOrFifth
            }
            (_, PokerStreet::TurnOrFifth) => {
                let _ = self.manager.draw(self.deck, self.board, 1, Some(true));
                PokerStreet::RiverOrSixth
            }
            _ => PokerStreet::Showdown,
        };

        self.street = next_street;
        events.push(GameEvent::new("street", format!("Advanced to {:?}", next_street)));

        if self.street == PokerStreet::Showdown {
            self.resolve_showdown(events);
        } else {
            if let Some(&first_active) = self.betting.active_players().first() {
                self.turn = first_active;
            }
        }
    }

    fn deal_stud_card(&mut self, face_up: bool) {
        for p in 0..self.hands.len() {
            if !self.betting.folded[p] {
                let _ = self
                    .manager
                    .draw(self.deck, self.hands[p], 1, Some(face_up));
            }
        }
    }

    fn cards_in_standard(&self, cid: ContainerId) -> Vec<(Suit, Rank)> {
        self.manager
            .cards_in(cid)
            .iter()
            .filter_map(|&id| self.manager.card(id).and_then(|c| c.kind.standard()))
            .collect()
    }

    fn resolve_showdown(&mut self, events: &mut Vec<GameEvent>) {
        let board_cards = self.cards_in_standard(self.board);
        let active = self.betting.active_players();
        let mut best_rank = None;
        let mut winners = Vec::new();

        for &p in &active {
            let hole = self.cards_in_standard(self.hands[p]);
            let rank = match self.variant {
                PokerVariant::Omaha => evaluate_omaha(&hole, &board_cards),
                PokerVariant::TexasHoldEm => {
                    let mut all = hole;
                    all.extend_from_slice(&board_cards);
                    evaluate_best(&all)
                }
                PokerVariant::SevenCardStud => evaluate_best(&hole),
            };
            if let Some(r) = rank {
                match best_rank {
                    None => {
                        best_rank = Some(r);
                        winners = vec![p];
                    }
                    Some(cur) if r > cur => {
                        best_rank = Some(r);
                        winners = vec![p];
                    }
                    Some(cur) if r == cur => winners.push(p),
                    _ => {}
                }
            }
        }

        if winners.is_empty() && !active.is_empty() {
            winners.push(active[0]);
        }
        self.betting.award_pot(&winners);
        let desc = best_rank
            .map(|r| format!("{:?}", r.category))
            .unwrap_or_else(|| "HighCard".into());
        events.push(GameEvent::new(
            "showdown",
            format!("Winners {:?} with {}", winners, desc),
        ));
        self.status = GameStatus::Finished {
            winners: winners.into_iter().map(PlayerId).collect(),
            scores: self.betting.stacks.iter().map(|&s| s as i64).collect(),
            reason: format!("Showdown won with {}", desc),
        };
    }
}

impl CardGame for PokerGame {
    fn id(&self) -> GameId {
        match self.variant {
            PokerVariant::TexasHoldEm => GameId::TexasHoldEm,
            PokerVariant::Omaha => GameId::Omaha,
            PokerVariant::SevenCardStud => GameId::SevenCardStud,
        }
    }

    fn name(&self) -> &'static str {
        match self.variant {
            PokerVariant::TexasHoldEm => "Poker (Texas Hold'em)",
            PokerVariant::Omaha => "Poker (Omaha)",
            PokerVariant::SevenCardStud => "Poker (Seven-Card Stud)",
        }
    }

    fn category(&self) -> GameCategory {
        GameCategory::TraditionalCasino
    }

    fn status(&self) -> GameStatus {
        self.status.clone()
    }

    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(self.turn))
    }

    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        let mut acts = vec![GameAction::Fold];
        let to_call = self
            .betting
            .highest_bet
            .saturating_sub(self.betting.current_bets[self.turn]);
        if to_call == 0 {
            acts.push(GameAction::Check);
        } else {
            acts.push(GameAction::Call);
        }
        if self.betting.stacks[self.turn] > to_call {
            acts.push(GameAction::Raise(self.betting.min_raise));
            acts.push(GameAction::AllIn);
        }
        acts
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let p = self.turn;
        let mut events = Vec::new();
        match action {
            GameAction::Fold => {
                self.betting.fold(p);
                events.push(GameEvent::new("fold", format!("Player {} folds", p)));
            }
            GameAction::Check => {
                if self.betting.current_bets[p] < self.betting.highest_bet {
                    return Err(EngineError::InvalidAction("cannot check facing a bet".into()));
                }
                events.push(GameEvent::new("check", format!("Player {} checks", p)));
            }
            GameAction::Call => {
                let paid = self.betting.call(p);
                events.push(GameEvent::new("call", format!("Player {} calls {}", p, paid)));
            }
            GameAction::Bet(amt) | GameAction::Raise(amt) => {
                let paid = self.betting.raise_by(p, amt)?;
                self.acted_this_street.fill(false);
                events.push(GameEvent::new(
                    "raise",
                    format!("Player {} puts in {}", p, paid),
                ));
            }
            GameAction::AllIn => {
                let rem = self.betting.stacks[p];
                self.betting.post(p, rem);
                self.acted_this_street.fill(false);
                events.push(GameEvent::new("all_in", format!("Player {} all-in {}", p, rem)));
            }
            _ => return Err(EngineError::InvalidAction("unsupported poker action".into())),
        }
        self.acted_this_street[p] = true;
        self.advance_turn_or_street(&mut events);
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }

    fn summary(&self) -> String {
        format!(
            "{} | Street: {:?} | Pot: {} | Board: {} cards",
            self.name(),
            self.street,
            self.betting.pot,
            self.manager.cards_in(self.board).len()
        )
    }
}

// ============================================================================
// 2. BLACKJACK (Twenty-One)
// ============================================================================

#[derive(Debug, Clone)]
pub struct BlackjackGame {
    manager: CardManager,
    shoe: ContainerId,
    dealer_hand: ContainerId,
    player_hands: Vec<ContainerId>,
    active_hand: usize,
    wagers: Vec<u64>,
    bankroll: i64,
    status: GameStatus,
}

impl BlackjackGame {
    pub fn new(num_decks: usize, wager: u64, seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let shoe = manager.add_pile("Shoe", Visibility::Hidden, None);
        let dealer_hand = manager.add_hand("Dealer", PlayerId(1), 12);
        let player_hand = manager.add_hand("Player", PlayerId(0), 12);
        let _ = manager.spawn_standard_decks(shoe, num_decks.max(1), 0);
        let _ = manager.shuffle_container(shoe);

        let _ = manager.draw(shoe, player_hand, 2, Some(true));
        let _ = manager.draw(shoe, dealer_hand, 2, Some(true));

        let mut game = Self {
            manager,
            shoe,
            dealer_hand,
            player_hands: vec![player_hand],
            active_hand: 0,
            wagers: vec![wager],
            bankroll: 1000 - wager as i64,
            status: GameStatus::InProgress,
        };

        // Check immediate natural 21
        if game.hand_value(player_hand).0 == 21 {
            game.finish_dealer_and_settle();
        }
        game
    }

    /// Returns `(best_total, is_soft)`.
    pub fn hand_value(&self, cid: ContainerId) -> (u8, bool) {
        let mut total: u8 = 0;
        let mut aces: u8 = 0;
        for &id in self.manager.cards_in(cid) {
            if let Some((_, rank)) = self.manager.card(id).and_then(|c| c.kind.standard()) {
                total += rank.blackjack_value();
                if rank == Rank::Ace {
                    aces += 1;
                }
            }
        }
        while total > 21 && aces > 0 {
            total -= 10;
            aces -= 1;
        }
        (total, aces > 0)
    }

    fn can_split(&self) -> bool {
        let cid = self.player_hands[self.active_hand];
        let cards = self.manager.cards_in(cid);
        if cards.len() != 2 || self.player_hands.len() >= 4 {
            return false;
        }
        let r0 = self.manager.card(cards[0]).and_then(|c| c.kind.standard()).map(|x| x.1.blackjack_value());
        let r1 = self.manager.card(cards[1]).and_then(|c| c.kind.standard()).map(|x| x.1.blackjack_value());
        r0.is_some() && r0 == r1
    }

    fn finish_dealer_and_settle(&mut self) {
        // Dealer hits until 17+
        while self.hand_value(self.dealer_hand).0 < 17 {
            let _ = self.manager.draw(self.shoe, self.dealer_hand, 1, Some(true));
        }
        let dealer_val = self.hand_value(self.dealer_hand).0;
        let mut net_payout: i64 = 0;
        let mut player_won_any = false;

        for (i, &hid) in self.player_hands.iter().enumerate() {
            let pval = self.hand_value(hid).0;
            let w = self.wagers[i] as i64;
            let natural = pval == 21 && self.manager.cards_in(hid).len() == 2 && self.player_hands.len() == 1;
            if pval > 21 {
                // Bust: lose wager
            } else if natural && dealer_val != 21 {
                net_payout += w + (w * 3) / 2;
                player_won_any = true;
            } else if dealer_val > 21 || pval > dealer_val {
                net_payout += w * 2;
                player_won_any = true;
            } else if pval == dealer_val {
                net_payout += w; // Push
            }
        }

        self.bankroll += net_payout;
        let winners = if player_won_any {
            vec![PlayerId(0)]
        } else {
            vec![PlayerId(1)]
        };
        self.status = GameStatus::Finished {
            winners,
            scores: vec![self.bankroll, dealer_val as i64],
            reason: format!("Dealer has {}; bankroll {}", dealer_val, self.bankroll),
        };
    }

    fn advance_hand(&mut self) {
        if self.active_hand + 1 < self.player_hands.len() {
            self.active_hand += 1;
        } else {
            self.finish_dealer_and_settle();
        }
    }
}

impl CardGame for BlackjackGame {
    fn id(&self) -> GameId {
        GameId::Blackjack
    }
    fn name(&self) -> &'static str {
        "Blackjack (Twenty-One)"
    }
    fn category(&self) -> GameCategory {
        GameCategory::TraditionalCasino
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(0))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        let mut acts = vec![GameAction::Hit, GameAction::Stand];
        let cid = self.player_hands[self.active_hand];
        if self.manager.cards_in(cid).len() == 2 {
            acts.push(GameAction::DoubleDown);
        }
        if self.can_split() {
            acts.push(GameAction::Split);
        }
        acts
    }
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let cid = self.player_hands[self.active_hand];
        let mut events = Vec::new();
        match action {
            GameAction::Hit => {
                let _ = self.manager.draw(self.shoe, cid, 1, Some(true))?;
                let val = self.hand_value(cid).0;
                events.push(GameEvent::new("hit", format!("Hand total now {}", val)));
                if val >= 21 {
                    self.advance_hand();
                }
            }
            GameAction::Stand => {
                events.push(GameEvent::new("stand", "Player stands"));
                self.advance_hand();
            }
            GameAction::DoubleDown => {
                let extra = self.wagers[self.active_hand];
                self.wagers[self.active_hand] += extra;
                self.bankroll -= extra as i64;
                let _ = self.manager.draw(self.shoe, cid, 1, Some(true))?;
                events.push(GameEvent::new("double", "Player doubles down"));
                self.advance_hand();
            }
            GameAction::Split => {
                if !self.can_split() {
                    return Err(EngineError::InvalidAction("cannot split this hand".into()));
                }
                let second_card = self.manager.cards_in(cid)[1];
                let new_hand = self
                    .manager
                    .add_hand("Player Split", PlayerId(0), 12);
                self.manager.move_card(second_card, new_hand, Some(true))?;
                let _ = self.manager.draw(self.shoe, cid, 1, Some(true))?;
                let _ = self.manager.draw(self.shoe, new_hand, 1, Some(true))?;
                let w = self.wagers[self.active_hand];
                self.bankroll -= w as i64;
                self.player_hands.push(new_hand);
                self.wagers.push(w);
                events.push(GameEvent::new("split", "Hand split into two"));
            }
            _ => return Err(EngineError::InvalidAction("unsupported blackjack action".into())),
        }
        Ok(events)
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        let pval = self.hand_value(self.player_hands[self.active_hand]).0;
        let dval = self.hand_value(self.dealer_hand).0;
        format!("Blackjack | Player: {} | Dealer: {} | Bankroll: {}", pval, dval, self.bankroll)
    }
}

// ============================================================================
// 3. BACCARAT (Punto Banco with official 3rd-card tableau)
// ============================================================================

#[derive(Debug, Clone)]
pub struct BaccaratGame {
    manager: CardManager,
    shoe: ContainerId,
    player_hand: ContainerId,
    banker_hand: ContainerId,
    bankroll: i64,
    status: GameStatus,
}

impl BaccaratGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let shoe = manager.add_pile("Baccarat Shoe", Visibility::Hidden, None);
        let player_hand = manager.add_hand("Punto (Player)", PlayerId(0), 3);
        let banker_hand = manager.add_hand("Banco (Banker)", PlayerId(1), 3);
        let _ = manager.spawn_standard_decks(shoe, 8, 0);
        let _ = manager.shuffle_container(shoe);
        Self {
            manager,
            shoe,
            player_hand,
            banker_hand,
            bankroll: 1000,
            status: GameStatus::InProgress,
        }
    }

    fn hand_points(&self, cid: ContainerId) -> u8 {
        let sum: u8 = self
            .manager
            .cards_in(cid)
            .iter()
            .filter_map(|&id| self.manager.card(id).and_then(|c| c.kind.standard()))
            .map(|(_, r)| r.baccarat_value())
            .sum();
        sum % 10
    }
}

impl CardGame for BaccaratGame {
    fn id(&self) -> GameId {
        GameId::Baccarat
    }
    fn name(&self) -> &'static str {
        "Baccarat (Punto Banco)"
    }
    fn category(&self) -> GameCategory {
        GameCategory::TraditionalCasino
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(0))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        vec![
            GameAction::BaccaratBet(BaccaratSide::Player, 100),
            GameAction::BaccaratBet(BaccaratSide::Banker, 100),
            GameAction::BaccaratBet(BaccaratSide::Tie, 100),
        ]
    }
    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let (side, wager) = match action {
            GameAction::BaccaratBet(s, w) => (s, w),
            _ => return Err(EngineError::InvalidAction("expected BaccaratBet".into())),
        };
        self.bankroll -= wager as i64;

        let _ = self.manager.draw(self.shoe, self.player_hand, 2, Some(true))?;
        let _ = self.manager.draw(self.shoe, self.banker_hand, 2, Some(true))?;

        let mut p_pts = self.hand_points(self.player_hand);
        let mut b_pts = self.hand_points(self.banker_hand);

        // Official Punto Banco 3rd-card rules
        if p_pts < 8 && b_pts < 8 {
            let mut player_third_val: Option<u8> = None;
            if p_pts <= 5 {
                let drawn = self.manager.draw(self.shoe, self.player_hand, 1, Some(true))?;
                if let Some(&cid) = drawn.first() {
                    player_third_val = self
                        .manager
                        .card(cid)
                        .and_then(|c| c.kind.standard())
                        .map(|(_, r)| r.baccarat_value());
                }
            }
            let banker_draws = match player_third_val {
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
                let _ = self.manager.draw(self.shoe, self.banker_hand, 1, Some(true))?;
            }
            p_pts = self.hand_points(self.player_hand);
            b_pts = self.hand_points(self.banker_hand);
        }

        let outcome = if p_pts > b_pts {
            BaccaratSide::Player
        } else if b_pts > p_pts {
            BaccaratSide::Banker
        } else {
            BaccaratSide::Tie
        };

        let payout: i64 = match (side, outcome) {
            (BaccaratSide::Player, BaccaratSide::Player) => (wager * 2) as i64,
            (BaccaratSide::Banker, BaccaratSide::Banker) => wager as i64 + (wager * 95 / 100) as i64,
            (BaccaratSide::Tie, BaccaratSide::Tie) => (wager * 9) as i64,
            (_, BaccaratSide::Tie) => wager as i64, // Push on tie
            _ => 0,
        };
        self.bankroll += payout;

        let winner = if side == outcome {
            vec![PlayerId(0)]
        } else {
            vec![PlayerId(1)]
        };
        let msg = format!(
            "Player {} vs Banker {} -> {:?} wins (payout {})",
            p_pts, b_pts, outcome, payout
        );
        self.status = GameStatus::Finished {
            winners: winner,
            scores: vec![self.bankroll, p_pts as i64, b_pts as i64],
            reason: msg.clone(),
        };
        Ok(vec![GameEvent::new("baccarat_result", msg)])
    }
    fn manager(&self) -> &CardManager {
        &self.manager
    }
    fn summary(&self) -> String {
        format!(
            "Baccarat | Punto: {} | Banco: {} | Bankroll: {}",
            self.hand_points(self.player_hand),
            self.hand_points(self.banker_hand),
            self.bankroll
        )
    }
}

// ============================================================================
// 4. BRIDGE (4-Player Partnership Contract Bridge)
// ============================================================================

#[derive(Debug, Clone)]
pub struct BridgeGame {
    manager: CardManager,
    hands: [ContainerId; 4],
    trick_pile: ContainerId,
    bidding: bool,
    consecutive_passes: usize,
    highest_bid: Option<(PlayerId, u8, Option<Suit>)>, // level 1..=7, trump (None = NoTrump)
    turn: usize,
    current_trick: Vec<(PlayerId, CardId, Suit, Rank)>,
    tricks_won: [u8; 2], // Team 0 (P0+P2) vs Team 1 (P1+P3)
    status: GameStatus,
}

impl BridgeGame {
    pub fn new(seed: u64) -> Self {
        let mut manager = CardManager::new(seed);
        let deck = manager.add_pile("Deck", Visibility::Hidden, None);
        let trick_pile = manager.add_board_zone("Trick", 4, None);
        let _ = manager.spawn_standard_decks(deck, 1, 0);
        let _ = manager.shuffle_container(deck);

        let mut hands = [ContainerId(0); 4];
        for p in 0..4 {
            let h = manager.add_hand(format!("Seat {}", p), PlayerId(p), 13);
            let _ = manager.draw(deck, h, 13, Some(false));
            hands[p] = h;
        }

        Self {
            manager,
            hands,
            trick_pile,
            bidding: true,
            consecutive_passes: 0,
            highest_bid: None,
            turn: 0,
            current_trick: Vec::new(),
            tricks_won: [0, 0],
            status: GameStatus::InProgress,
        }
    }

    fn legal_plays_for(&self, p: usize) -> Vec<CardId> {
        let cards = self.manager.cards_in(self.hands[p]);
        if let Some(&(_, _, led_suit, _)) = self.current_trick.first() {
            let matching: Vec<CardId> = cards
                .iter()
                .copied()
                .filter(|&id| {
                    self.manager
                        .card(id)
                        .and_then(|c| c.kind.standard())
                        .map(|(s, _)| s == led_suit)
                        .unwrap_or(false)
                })
                .collect();
            if !matching.is_empty() {
                return matching;
            }
        }
        cards.to_vec()
    }
}

impl CardGame for BridgeGame {
    fn id(&self) -> GameId {
        GameId::Bridge
    }
    fn name(&self) -> &'static str {
        "Contract Bridge"
    }
    fn category(&self) -> GameCategory {
        GameCategory::TraditionalCasino
    }
    fn status(&self) -> GameStatus {
        self.status.clone()
    }
    fn current_player(&self) -> Option<PlayerId> {
        matches!(self.status, GameStatus::InProgress).then_some(PlayerId(self.turn))
    }
    fn legal_actions(&self) -> Vec<GameAction> {
        if !matches!(self.status, GameStatus::InProgress) {
            return vec![];
        }
        if self.bidding {
            let mut acts = vec![GameAction::Pass];
            let next_level = self.highest_bid.map(|(_, l, _)| l + 1).unwrap_or(1);
            if next_level <= 7 {
                for suit in [
                    Some(Suit::Clubs),
                    Some(Suit::Diamonds),
                    Some(Suit::Hearts),
                    Some(Suit::Spades),
                    None,
                ] {
                    acts.push(GameAction::Bid {
                        amount: next_level,
                        trump: suit,
                    });
                }
            }
            acts
        } else {
            self.legal_plays_for(self.turn)
                .into_iter()
                .map(GameAction::PlayCard)
                .collect()
        }
    }

    fn apply_action(&mut self, action: GameAction) -> Result<Vec<GameEvent>, EngineError> {
        if !matches!(self.status, GameStatus::InProgress) {
            return Err(EngineError::GameFinished);
        }
        let mut events = Vec::new();
        if self.bidding {
            match action {
                GameAction::Pass => {
                    self.consecutive_passes += 1;
                    events.push(GameEvent::new("pass", format!("Seat {} passes", self.turn)));
                    let auction_over = (self.highest_bid.is_some() && self.consecutive_passes >= 3)
                        || (self.highest_bid.is_none() && self.consecutive_passes >= 4);
                    if auction_over {
                        if self.highest_bid.is_none() {
                            // Default 1NT contract by Seat 0 so play always proceeds
                            self.highest_bid = Some((PlayerId(0), 1, None));
                        }
                        self.bidding = false;
                        let declarer = self.highest_bid.unwrap().0 .0;
                        self.turn = (declarer + 1) % 4; // Opening lead left of declarer
                        events.push(GameEvent::new(
                            "contract",
                            format!("Contract set: {:?}", self.highest_bid),
                        ));
                    } else {
                        self.turn = (self.turn + 1) % 4;
                    }
                }
                GameAction::Bid { amount, trump } => {
                    if amount == 0 || amount > 7 {
                        return Err(EngineError::InvalidAction("bridge level must be 1..=7".into()));
                    }
                    self.highest_bid = Some((PlayerId(self.turn), amount, trump));
                    self.consecutive_passes = 0;
                    self.turn = (self.turn + 1) % 4;
                    events.push(GameEvent::new(
                        "bid",
                        format!("Bid {} {:?}", amount, trump),
                    ));
                }
                _ => return Err(EngineError::InvalidAction("expected Bid or Pass".into())),
            }
            return Ok(events);
        }

        let card_id = match action {
            GameAction::PlayCard(cid) => cid,
            _ => return Err(EngineError::InvalidAction("expected PlayCard".into())),
        };
        if !self.legal_plays_for(self.turn).contains(&card_id) {
            return Err(EngineError::InvalidAction("must follow suit".into()));
        }
        let (suit, rank) = self
            .manager
            .card(card_id)
            .and_then(|c| c.kind.standard())
            .ok_or(EngineError::CardNotFound(card_id))?;

        self.manager.move_card(card_id, self.trick_pile, Some(true))?;
        self.current_trick
            .push((PlayerId(self.turn), card_id, suit, rank));

        if self.current_trick.len() == 4 {
            let trump = self.highest_bid.and_then(|(_, _, t)| t);
            let plays: Vec<(PlayerId, Suit, Rank)> = self
                .current_trick
                .iter()
                .map(|&(p, _, s, r)| (p, s, r))
                .collect();
            let winner =
                resolve_trick_winner(&plays, trump, TrickRuleSet::StandardAceHigh).unwrap();
            self.tricks_won[winner.0 % 2] += 1;
            self.current_trick.clear();
            self.turn = winner.0;
            events.push(GameEvent::new(
                "trick",
                format!("Seat {} wins trick (NS {} - EW {})", winner.0, self.tricks_won[0], self.tricks_won[1]),
            ));

            if self.tricks_won[0] + self.tricks_won[1] == 13 {
                let (declarer, level, _) = self.highest_bid.unwrap();
                let decl_team = declarer.0 % 2;
                let target = 6 + level;
                let made = self.tricks_won[decl_team] >= target;
                let win_team = if made { decl_team } else { 1 - decl_team };
                let winners = vec![PlayerId(win_team), PlayerId(win_team + 2)];
                self.status = GameStatus::Finished {
                    winners,
                    scores: vec![self.tricks_won[0] as i64, self.tricks_won[1] as i64],
                    reason: format!(
                        "Contract {} ({} tricks needed): Team {} took {}",
                        if made { "MADE" } else { "SET" },
                        target,
                        decl_team,
                        self.tricks_won[decl_team]
                    ),
                };
            }
        } else {
            self.turn = (self.turn + 1) % 4;
        }
        Ok(events)
    }

    fn manager(&self) -> &CardManager {
        &self.manager
    }

    fn summary(&self) -> String {
        format!(
            "Bridge | Bidding: {} | Contract: {:?} | Tricks NS {} - EW {}",
            self.bidding, self.highest_bid, self.tricks_won[0], self.tricks_won[1]
        )
    }
}
