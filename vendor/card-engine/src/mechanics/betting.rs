use crate::core::EngineError;

/// Shared chip/pot/betting state for Poker, Blackjack, and Baccarat.
#[derive(Debug, Clone)]
pub struct BettingState {
    pub stacks: Vec<u64>,
    pub current_bets: Vec<u64>,
    pub folded: Vec<bool>,
    pub all_in: Vec<bool>,
    pub pot: u64,
    pub highest_bet: u64,
    pub min_raise: u64,
}

impl BettingState {
    pub fn new(num_players: usize, starting_stack: u64, min_raise: u64) -> Self {
        Self {
            stacks: vec![starting_stack; num_players],
            current_bets: vec![0; num_players],
            folded: vec![false; num_players],
            all_in: vec![false; num_players],
            pot: 0,
            highest_bet: 0,
            min_raise,
        }
    }

    pub fn post(&mut self, player: usize, amount: u64) -> u64 {
        let actual = amount.min(self.stacks[player]);
        self.stacks[player] -= actual;
        self.current_bets[player] += actual;
        self.pot += actual;
        if self.stacks[player] == 0 {
            self.all_in[player] = true;
        }
        if self.current_bets[player] > self.highest_bet {
            self.highest_bet = self.current_bets[player];
        }
        actual
    }

    pub fn call(&mut self, player: usize) -> u64 {
        let needed = self.highest_bet.saturating_sub(self.current_bets[player]);
        self.post(player, needed)
    }

    pub fn raise_by(&mut self, player: usize, extra: u64) -> Result<u64, EngineError> {
        let needed = self.highest_bet.saturating_sub(self.current_bets[player]) + extra;
        if needed == 0 {
            return Err(EngineError::InvalidAction("raise must be > 0".into()));
        }
        if self.stacks[player] == 0 {
            return Err(EngineError::InsufficientResources("stack is empty".into()));
        }
        Ok(self.post(player, needed))
    }

    pub fn fold(&mut self, player: usize) {
        self.folded[player] = true;
    }

    pub fn active_players(&self) -> Vec<usize> {
        (0..self.stacks.len()).filter(|&i| !self.folded[i]).collect()
    }

    pub fn reset_street(&mut self) {
        for b in &mut self.current_bets {
            *b = 0;
        }
        self.highest_bet = 0;
    }

    pub fn award_pot(&mut self, winners: &[usize]) {
        if winners.is_empty() || self.pot == 0 {
            return;
        }
        let share = self.pot / winners.len() as u64;
        let rem = self.pot % winners.len() as u64;
        for (i, &w) in winners.iter().enumerate() {
            self.stacks[w] += share + if i == 0 { rem } else { 0 };
        }
        self.pot = 0;
    }
}
