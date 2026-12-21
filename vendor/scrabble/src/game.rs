use crate::utils::trieguy::Dictionary;
use crate::utils::weighted_group::{FastRng, WeightedGroups};

pub const BOARD_SIZE: usize = 15;
pub const RACK_SIZE: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bonus {
    None,
    DL,
    TL,
    DW,
    TW,
    Center,
}

impl Bonus {
    pub fn code(self) -> &'static str {
        match self {
            Bonus::None => "",
            Bonus::DL => "DL",
            Bonus::TL => "TL",
            Bonus::DW => "DW",
            Bonus::TW => "TW",
            Bonus::Center => "ST",
        }
    }
}

pub fn bonus_at(r: usize, c: usize) -> Bonus {
    if r == 7 && c == 7 {
        return Bonus::Center;
    }
    // Triple Word
    if (r == 0 || r == 7 || r == 14) && (c == 0 || c == 7 || c == 14) {
        return Bonus::TW;
    }
    // Double Word
    if (r == c || r + c == 14) && ((1..=4).contains(&r) || (10..=13).contains(&r)) {
        return Bonus::DW;
    }
    // Triple Letter
    if matches!(
        (r, c),
        (1, 5)
            | (1, 9)
            | (5, 1)
            | (5, 5)
            | (5, 9)
            | (5, 13)
            | (9, 1)
            | (9, 5)
            | (9, 9)
            | (9, 13)
            | (13, 5)
            | (13, 9)
    ) {
        return Bonus::TL;
    }
    // Double Letter
    if matches!(
        (r, c),
        (0, 3)
            | (0, 11)
            | (2, 6)
            | (2, 8)
            | (3, 0)
            | (3, 7)
            | (3, 14)
            | (6, 2)
            | (6, 6)
            | (6, 8)
            | (6, 12)
            | (7, 3)
            | (7, 11)
            | (8, 2)
            | (8, 6)
            | (8, 8)
            | (8, 12)
            | (11, 0)
            | (11, 7)
            | (11, 14)
            | (12, 6)
            | (12, 8)
            | (14, 3)
            | (14, 11)
    ) {
        return Bonus::DL;
    }
    Bonus::None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    /// For normal tiles: 'A'..'Z'. For blank in rack/bag: '_'. For placed blank: assigned 'A'..'Z'.
    pub letter: char,
    pub is_blank: bool,
    pub points: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub row: usize,
    pub col: usize,
    pub rack_index: usize,
    pub assigned_letter: char,
}

#[derive(Clone, Debug)]
pub struct MoveEval {
    pub primary_word: String,
    pub all_words: Vec<String>,
    pub score: u32,
    pub is_bingo: bool,
}

#[derive(Clone, Debug)]
pub struct MoveRecord {
    pub player: usize,
    pub word: String,
    pub score: u32,
    pub action: String, // "play", "pass", "swap"
}

#[derive(Clone, Debug)]
pub struct CandidateMove {
    pub placements: Vec<Placement>,
    pub eval: MoveEval,
}

pub struct ScrabbleGame {
    pub board: [[Option<Tile>; BOARD_SIZE]; BOARD_SIZE],
    pub bag: Vec<Tile>,
    pub racks: [Vec<Tile>; 2],
    pub scores: [u32; 2],
    pub current_player: usize,
    pub vs_ai: bool,
    pub ai_difficulty: u8, // 0 = Casual, 1 = Standard, 2 = Master
    pub consecutive_passes: u32,
    pub game_over: bool,
    pub winner: Option<usize>,
    pub last_move_cells: Vec<(usize, usize)>,
    pub history: Vec<MoveRecord>,
    pub status_message: String,
}

impl ScrabbleGame {
    pub fn new(vs_ai: bool, ai_difficulty: u8) -> Self {
        let wg = WeightedGroups::new();
        let mut bag = Vec::with_capacity(100);
        for group in &wg.frequency_groups {
            for &ch in &group.letters {
                let pts = wg.get_score(ch);
                for _ in 0..group.weight {
                    bag.push(Tile {
                        letter: ch,
                        is_blank: ch == '_',
                        points: pts,
                    });
                }
            }
        }
        let mut rng = FastRng::from_entropy();
        rng.shuffle(&mut bag);

        let mut game = ScrabbleGame {
            board: [[None; BOARD_SIZE]; BOARD_SIZE],
            bag,
            racks: [Vec::with_capacity(RACK_SIZE), Vec::with_capacity(RACK_SIZE)],
            scores: [0, 0],
            current_player: 0,
            vs_ai,
            ai_difficulty: ai_difficulty.min(2),
            consecutive_passes: 0,
            game_over: false,
            winner: None,
            last_move_cells: Vec::new(),
            history: Vec::new(),
            status_message: "Place tiles across the center star ★ to start!".to_string(),
        };
        game.refill_rack(0);
        game.refill_rack(1);
        // Warm up dictionary
        let _ = Dictionary::global();
        game
    }

    fn refill_rack(&mut self, player: usize) {
        while self.racks[player].len() < RACK_SIZE {
            if let Some(tile) = self.bag.pop() {
                self.racks[player].push(tile);
            } else {
                break;
            }
        }
    }

    pub fn is_board_empty(&self) -> bool {
        self.board.iter().all(|row| row.iter().all(|c| c.is_none()))
    }

    pub fn shuffle_current_rack(&mut self) {
        if self.game_over {
            return;
        }
        let mut rng = FastRng::from_entropy();
        rng.shuffle(&mut self.racks[self.current_player]);
    }

    /// Evaluate a set of pending placements for the given player without mutating game state.
    pub fn evaluate_placements(
        &self,
        player: usize,
        placements: &[Placement],
    ) -> Result<MoveEval, String> {
        if self.game_over {
            return Err("Game is already over.".to_string());
        }
        if placements.is_empty() {
            return Err("Place at least one tile on the board.".to_string());
        }

        let rack = &self.racks[player];
        let mut used_rack = vec![false; rack.len()];
        let mut temp_board = self.board;
        let mut placed_mask = [[false; BOARD_SIZE]; BOARD_SIZE];

        for p in placements {
            if p.row >= BOARD_SIZE || p.col >= BOARD_SIZE {
                return Err("Tile is out of board bounds.".to_string());
            }
            if temp_board[p.row][p.col].is_some() {
                return Err("Cannot place a tile on an occupied square.".to_string());
            }
            if p.rack_index >= rack.len() || used_rack[p.rack_index] {
                return Err("Invalid or duplicate rack tile.".to_string());
            }
            used_rack[p.rack_index] = true;
            let mut tile = rack[p.rack_index];
            if tile.is_blank {
                let assigned = p.assigned_letter.to_ascii_uppercase();
                if !assigned.is_ascii_uppercase() {
                    return Err("Choose a letter A-Z for the blank tile.".to_string());
                }
                tile.letter = assigned;
                tile.points = 0;
            }
            temp_board[p.row][p.col] = Some(tile);
            placed_mask[p.row][p.col] = true;
        }

        // Check collinearity
        let all_same_row = placements.iter().all(|p| p.row == placements[0].row);
        let all_same_col = placements.iter().all(|p| p.col == placements[0].col);
        if !all_same_row && !all_same_col {
            return Err("Tiles must be placed in a single row or column.".to_string());
        }

        let board_empty = self.is_board_empty();
        if board_empty {
            if placements.len() < 2 {
                return Err("First word must be at least 2 letters long.".to_string());
            }
            if !placed_mask[7][7] {
                return Err("First word must cover the center star ★.".to_string());
            }
        }

        // Determine primary direction
        let horizontal = if placements.len() == 1 {
            let r = placements[0].row;
            let c = placements[0].col;
            let has_h = (c > 0 && temp_board[r][c - 1].is_some())
                || (c + 1 < BOARD_SIZE && temp_board[r][c + 1].is_some());
            let has_v = (r > 0 && temp_board[r - 1][c].is_some())
                || (r + 1 < BOARD_SIZE && temp_board[r + 1][c].is_some());
            if has_h {
                true
            } else if has_v {
                false
            } else {
                true
            }
        } else {
            all_same_row
        };

        // Check contiguity along primary axis
        if horizontal {
            let r = placements[0].row;
            let min_c = placements.iter().map(|p| p.col).min().unwrap();
            let max_c = placements.iter().map(|p| p.col).max().unwrap();
            for c in min_c..=max_c {
                if temp_board[r][c].is_none() {
                    return Err("Tiles must form a continuous line with no gaps.".to_string());
                }
            }
        } else {
            let c = placements[0].col;
            let min_r = placements.iter().map(|p| p.row).min().unwrap();
            let max_r = placements.iter().map(|p| p.row).max().unwrap();
            for r in min_r..=max_r {
                if temp_board[r][c].is_none() {
                    return Err("Tiles must form a continuous line with no gaps.".to_string());
                }
            }
        }

        // Check connectivity to existing tiles (when not first move)
        if !board_empty {
            let touches_existing = placements.iter().any(|p| {
                let dirs: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
                dirs.iter().any(|&(dr, dc)| {
                    let nr = p.row as isize + dr;
                    let nc = p.col as isize + dc;
                    if nr >= 0 && nr < BOARD_SIZE as isize && nc >= 0 && nc < BOARD_SIZE as isize {
                        self.board[nr as usize][nc as usize].is_some()
                    } else {
                        false
                    }
                })
            });
            if !touches_existing {
                return Err("New tiles must connect to an existing word.".to_string());
            }
        }

        let dict = Dictionary::global();
        let mut all_words: Vec<String> = Vec::new();
        let mut total_score: u32 = 0;

        // Extract and score primary word
        let (p_word, p_score) = extract_and_score_word(
            &temp_board,
            &placed_mask,
            placements[0].row,
            placements[0].col,
            horizontal,
        );

        let mut primary_word = String::new();
        if p_word.len() >= 2 {
            if !dict.contains(&p_word) {
                return Err(format!("\"{}\" is not in the Scrabble dictionary.", p_word));
            }
            primary_word = p_word.clone();
            all_words.push(p_word);
            total_score += p_score;
        }

        // Extract and score perpendicular cross-words for each newly placed tile
        for p in placements {
            let (cw, cs) =
                extract_and_score_word(&temp_board, &placed_mask, p.row, p.col, !horizontal);
            if cw.len() >= 2 {
                if !dict.contains(&cw) {
                    return Err(format!("\"{}\" is not in the Scrabble dictionary.", cw));
                }
                if primary_word.is_empty() {
                    primary_word = cw.clone();
                }
                all_words.push(cw);
                total_score += cs;
            }
        }

        if all_words.is_empty() {
            return Err("Move must form at least one 2+ letter word.".to_string());
        }

        let is_bingo = placements.len() == RACK_SIZE;
        if is_bingo {
            total_score += 50;
        }

        Ok(MoveEval {
            primary_word,
            all_words,
            score: total_score,
            is_bingo,
        })
    }

    /// Commit validated placements for the current player.
    pub fn play_placements(&mut self, placements: &[Placement]) -> Result<MoveEval, String> {
        let player = self.current_player;
        let eval = self.evaluate_placements(player, placements)?;

        // Place tiles onto board
        let mut used_indices: Vec<usize> = placements.iter().map(|p| p.rack_index).collect();
        self.last_move_cells.clear();
        for p in placements {
            let mut tile = self.racks[player][p.rack_index];
            if tile.is_blank {
                tile.letter = p.assigned_letter.to_ascii_uppercase();
                tile.points = 0;
            }
            self.board[p.row][p.col] = Some(tile);
            self.last_move_cells.push((p.row, p.col));
        }

        // Remove used tiles from rack (descending index order)
        used_indices.sort_unstable_by(|a, b| b.cmp(a));
        for idx in used_indices {
            self.racks[player].remove(idx);
        }

        self.scores[player] += eval.score;
        self.consecutive_passes = 0;
        self.refill_rack(player);

        let who = self.player_name(player);
        let bingo_tag = if eval.is_bingo { " BINGO +50!" } else { "" };
        self.status_message = format!(
            "{} played {} for +{} pts{}",
            who, eval.primary_word, eval.score, bingo_tag
        );
        self.history.push(MoveRecord {
            player,
            word: eval.primary_word.clone(),
            score: eval.score,
            action: "play".to_string(),
        });

        // Check end of game (player emptied rack and bag is empty)
        if self.racks[player].is_empty() && self.bag.is_empty() {
            self.finish_game(Some(player));
        } else {
            self.current_player = 1 - self.current_player;
        }

        Ok(eval)
    }

    pub fn pass_turn(&mut self) -> Result<(), String> {
        if self.game_over {
            return Err("Game is already over.".to_string());
        }
        let player = self.current_player;
        let who = self.player_name(player);
        self.consecutive_passes += 1;
        self.history.push(MoveRecord {
            player,
            word: "PASS".to_string(),
            score: 0,
            action: "pass".to_string(),
        });
        self.status_message = format!("{} passed.", who);
        if self.consecutive_passes >= 4 {
            self.finish_game(None);
        } else {
            self.current_player = 1 - self.current_player;
        }
        Ok(())
    }

    pub fn swap_tiles(&mut self, rack_indices: &[usize]) -> Result<(), String> {
        if self.game_over {
            return Err("Game is already over.".to_string());
        }
        if rack_indices.is_empty() {
            return Err("Select at least one tile to swap.".to_string());
        }
        if self.bag.len() < RACK_SIZE {
            return Err("Need at least 7 tiles in the bag to swap.".to_string());
        }
        let player = self.current_player;
        let mut unique = rack_indices.to_vec();
        unique.sort_unstable();
        unique.dedup();
        if unique.iter().any(|&i| i >= self.racks[player].len()) {
            return Err("Invalid tile selection for swap.".to_string());
        }

        let mut returned = Vec::with_capacity(unique.len());
        for &idx in unique.iter().rev() {
            returned.push(self.racks[player].remove(idx));
        }
        // Draw new tiles before putting old ones back
        self.refill_rack(player);
        self.bag.extend(returned);
        let mut rng = FastRng::from_entropy();
        rng.shuffle(&mut self.bag);

        let who = self.player_name(player);
        self.consecutive_passes = 0;
        self.history.push(MoveRecord {
            player,
            word: format!("SWAP {}", unique.len()),
            score: 0,
            action: "swap".to_string(),
        });
        self.status_message = format!("{} swapped {} tile(s).", who, unique.len());
        self.current_player = 1 - self.current_player;
        Ok(())
    }

    fn finish_game(&mut self, emptied_player: Option<usize>) {
        self.game_over = true;
        // Standard Scrabble end-game rack adjustments
        let rem0: u32 = self.racks[0].iter().map(|t| t.points).sum();
        let rem1: u32 = self.racks[1].iter().map(|t| t.points).sum();
        match emptied_player {
            Some(0) => {
                self.scores[0] += rem1;
                self.scores[1] = self.scores[1].saturating_sub(rem1);
            }
            Some(1) => {
                self.scores[1] += rem0;
                self.scores[0] = self.scores[0].saturating_sub(rem0);
            }
            _ => {
                self.scores[0] = self.scores[0].saturating_sub(rem0);
                self.scores[1] = self.scores[1].saturating_sub(rem1);
            }
        }
        if self.scores[0] > self.scores[1] {
            self.winner = Some(0);
            self.status_message = format!(
                "Game Over! {} wins ({} – {})!",
                self.player_name(0),
                self.scores[0],
                self.scores[1]
            );
        } else if self.scores[1] > self.scores[0] {
            self.winner = Some(1);
            self.status_message = format!(
                "Game Over! {} wins ({} – {})!",
                self.player_name(1),
                self.scores[1],
                self.scores[0]
            );
        } else {
            self.winner = None;
            self.status_message = format!("Game Over! Tie game ({} – {})!", self.scores[0], self.scores[1]);
        }
    }

    pub fn set_ai_difficulty(&mut self, difficulty: u8) {
        self.ai_difficulty = difficulty.min(2);
        let label = match self.ai_difficulty {
            0 => "Easy",
            1 => "Medium",
            _ => "Hard",
        };
        self.status_message = format!("AI difficulty set to {}.", label);
    }

    pub fn player_name(&self, player: usize) -> &'static str {
        if player == 0 {
            "Player 1"
        } else if self.vs_ai {
            match self.ai_difficulty {
                0 => "AI (Easy)",
                1 => "AI (Medium)",
                _ => "AI (Hard)",
            }
        } else {
            "Player 2"
        }
    }

    /// Execute an AI turn (when it's AI's turn in vs_ai mode).
    pub fn play_ai_turn(&mut self) -> Result<Option<MoveEval>, String> {
        if self.game_over {
            return Ok(None);
        }
        let player = self.current_player;
        let budget = match self.ai_difficulty {
            0 => 10_000,
            1 => 16_000,
            _ => 26_000,
        };
        let candidates = self.find_candidate_moves(player, budget);
        if candidates.is_empty() {
            // If bag has >= 7 tiles, swap up to 4 tiles; otherwise pass
            if self.bag.len() >= RACK_SIZE && !self.racks[player].is_empty() {
                let swap_count = self.racks[player].len().min(4);
                let idxs: Vec<usize> = (0..swap_count).collect();
                self.swap_tiles(&idxs)?;
            } else {
                self.pass_turn()?;
            }
            return Ok(None);
        }

        let mut rng = FastRng::from_entropy();
        let top_score = candidates[0].eval.score;

        let chosen_idx = match self.ai_difficulty {
            0 => {
                // EASY: Friendly & very beatable.
                // Prefer short words (<= 4 letters) with modest scores (<= 14 pts or <= 45% of max).
                let score_cap = (top_score * 45 / 100).clamp(6, 14);
                let mut pool: Vec<usize> = candidates
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| {
                        !c.eval.is_bingo
                            && c.eval.primary_word.len() <= 4
                            && c.eval.score <= score_cap
                    })
                    .map(|(i, _)| i)
                    .collect();
                if pool.is_empty() {
                    // Fallback: bottom 35% of candidate moves
                    let start = (candidates.len() * 65 / 100).min(candidates.len() - 1);
                    pool = (start..candidates.len()).collect();
                }
                pool[(rng.next_u64() as usize) % pool.len()]
            }
            1 => {
                // MEDIUM: Balanced & fun — solid everyday words around 45%–72% of best score,
                // capped below huge 30+ point bombs unless unavoidable.
                let min_s = (top_score * 40 / 100).max(8);
                let max_s = (top_score * 72 / 100).clamp(min_s, 26);
                let mut pool: Vec<usize> = candidates
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| {
                        !c.eval.is_bingo && c.eval.score >= min_s && c.eval.score <= max_s
                    })
                    .map(|(i, _)| i)
                    .collect();
                if pool.is_empty() {
                    // Fallback: middle slice of candidates
                    let lo = candidates.len() / 4;
                    let hi = ((candidates.len() * 3) / 4).max(lo + 1).min(candidates.len());
                    pool = (lo..hi).collect();
                }
                pool[(rng.next_u64() as usize) % pool.len()]
            }
            _ => {
                // HARD: Competitive — plays the strongest move (or top-2 within 2 pts).
                let mut pool: Vec<usize> = candidates
                    .iter()
                    .enumerate()
                    .take(2)
                    .filter(|(_, c)| c.eval.score + 2 >= top_score)
                    .map(|(i, _)| i)
                    .collect();
                if pool.is_empty() {
                    pool.push(0);
                }
                pool[(rng.next_u64() as usize) % pool.len()]
            }
        };

        let placements = candidates[chosen_idx].placements.clone();
        let eval = self.play_placements(&placements)?;
        Ok(Some(eval))
    }

    /// Compute the best legal hint move for the current player without playing it.
    pub fn compute_hint(&self) -> Option<CandidateMove> {
        if self.game_over {
            return None;
        }
        let candidates = self.find_candidate_moves(self.current_player, 20000);
        candidates.into_iter().next()
    }

    /// Anchor-based 15x15 move generator with cross-word bitmask pruning and prefix search.
    pub fn find_candidate_moves(&self, player: usize, node_budget: usize) -> Vec<CandidateMove> {
        let dict = Dictionary::global();
        let rack = &self.racks[player];
        if rack.is_empty() {
            return Vec::new();
        }

        let mut results: Vec<CandidateMove> = Vec::new();
        let mut nodes_visited: usize = 0;

        // Search both orientations: horizontal (transposed=false) and vertical (transposed=true)
        for &transposed in &[false, true] {
            let mut grid = [[None; BOARD_SIZE]; BOARD_SIZE];
            for r in 0..BOARD_SIZE {
                for c in 0..BOARD_SIZE {
                    grid[r][c] = if transposed {
                        self.board[c][r]
                    } else {
                        self.board[r][c]
                    };
                }
            }

            let empty_board = self.is_board_empty();
            // Compute vertical cross-check bitmasks for each empty square on `grid`
            let mut cross_mask = [[0x03FF_FFFFu32; BOARD_SIZE]; BOARD_SIZE];
            if !empty_board {
                for r in 0..BOARD_SIZE {
                    for c in 0..BOARD_SIZE {
                        if grid[r][c].is_some() {
                            continue;
                        }
                        let has_up = r > 0 && grid[r - 1][c].is_some();
                        let has_down = r + 1 < BOARD_SIZE && grid[r + 1][c].is_some();
                        if !has_up && !has_down {
                            continue;
                        }
                        let mut up_r = r;
                        while up_r > 0 && grid[up_r - 1][c].is_some() {
                            up_r -= 1;
                        }
                        let mut down_r = r;
                        while down_r + 1 < BOARD_SIZE && grid[down_r + 1][c].is_some() {
                            down_r += 1;
                        }
                        let mut prefix = String::new();
                        for rr in up_r..r {
                            prefix.push(grid[rr][c].unwrap().letter);
                        }
                        let mut suffix = String::new();
                        for rr in (r + 1)..=down_r {
                            suffix.push(grid[rr][c].unwrap().letter);
                        }
                        let mut mask = 0u32;
                        let mut probe = String::with_capacity(prefix.len() + 1 + suffix.len());
                        for b in 0..26u8 {
                            let ch = (b'A' + b) as char;
                            probe.clear();
                            probe.push_str(&prefix);
                            probe.push(ch);
                            probe.push_str(&suffix);
                            if dict.contains(&probe) {
                                mask |= 1u32 << b;
                            }
                        }
                        cross_mask[r][c] = mask;
                    }
                }
            }

            for r in 0..BOARD_SIZE {
                if nodes_visited >= node_budget {
                    break;
                }
                if empty_board && r != 7 {
                    continue;
                }
                // Identify anchor columns in row r
                let mut anchors = Vec::new();
                if empty_board {
                    anchors.push(7usize);
                } else {
                    for c in 0..BOARD_SIZE {
                        if grid[r][c].is_some() {
                            continue;
                        }
                        let adj = (r > 0 && grid[r - 1][c].is_some())
                            || (r + 1 < BOARD_SIZE && grid[r + 1][c].is_some())
                            || (c > 0 && grid[r][c - 1].is_some())
                            || (c + 1 < BOARD_SIZE && grid[r][c + 1].is_some());
                        if adj {
                            anchors.push(c);
                        }
                    }
                }

                let mut prev_anchor_plus1 = 0usize;
                for &anchor_c in &anchors {
                    if nodes_visited >= node_budget {
                        break;
                    }
                    // Determine candidate starting columns at or left of anchor_c
                    let mut start_cols = Vec::new();
                    if anchor_c > 0 && grid[r][anchor_c - 1].is_some() {
                        // Existing prefix immediately left of anchor: must start at beginning of that prefix
                        let mut sc = anchor_c - 1;
                        while sc > 0 && grid[r][sc - 1].is_some() {
                            sc -= 1;
                        }
                        start_cols.push(sc);
                    } else {
                        let max_left = anchor_c
                            .saturating_sub(prev_anchor_plus1)
                            .min(rack.len().saturating_sub(1));
                        for left in 0..=max_left {
                            let sc = anchor_c - left;
                            if sc > 0 && grid[r][sc - 1].is_some() {
                                continue;
                            }
                            start_cols.push(sc);
                        }
                    }

                    for start_c in start_cols {
                        if nodes_visited >= node_budget {
                            break;
                        }
                        let mut buf = String::with_capacity(15);
                        let mut used = [false; RACK_SIZE];
                        let mut placed: Vec<Placement> = Vec::with_capacity(RACK_SIZE);
                        self.dfs_row(
                            player,
                            &dict,
                            &grid,
                            &cross_mask,
                            transposed,
                            r,
                            start_c,
                            anchor_c,
                            &mut buf,
                            &mut used,
                            &mut placed,
                            &mut results,
                            &mut nodes_visited,
                            node_budget,
                        );
                    }
                    prev_anchor_plus1 = anchor_c + 1;
                }
            }
            // On empty board, horizontal and vertical are symmetric; horizontal suffices
            if empty_board {
                break;
            }
        }

        // Sort descending by score, deduplicating identical word + anchor position
        results.sort_by(|a, b| b.eval.score.cmp(&a.eval.score));
        let mut deduped: Vec<CandidateMove> = Vec::with_capacity(results.len().min(250));
        for cand in results {
            let first = cand.placements.first().map(|p| (p.row, p.col));
            let dup = deduped.iter().any(|existing| {
                existing.eval.score == cand.eval.score
                    && existing.eval.primary_word == cand.eval.primary_word
                    && existing.placements.first().map(|p| (p.row, p.col)) == first
            });
            if !dup {
                deduped.push(cand);
                if deduped.len() >= 250 {
                    break;
                }
            }
        }
        deduped
    }

    #[allow(clippy::too_many_arguments)]
    fn dfs_row(
        &self,
        player: usize,
        dict: &Dictionary,
        grid: &[[Option<Tile>; BOARD_SIZE]; BOARD_SIZE],
        cross_mask: &[[u32; BOARD_SIZE]; BOARD_SIZE],
        transposed: bool,
        row: usize,
        col: usize,
        anchor_c: usize,
        buf: &mut String,
        used: &mut [bool; RACK_SIZE],
        placed: &mut Vec<Placement>,
        results: &mut Vec<CandidateMove>,
        nodes: &mut usize,
        node_budget: usize,
    ) {
        if *nodes >= node_budget {
            return;
        }
        *nodes += 1;

        // If we are past the anchor and at an empty/edge boundary, check if `buf` is a complete word
        if col > anchor_c && !placed.is_empty() && (col == BOARD_SIZE || grid[row][col].is_none()) {
            if buf.len() >= 2 && dict.contains(buf) {
                if let Ok(eval) = self.evaluate_placements(player, placed) {
                    results.push(CandidateMove {
                        placements: placed.clone(),
                        eval,
                    });
                }
            }
        }

        if col >= BOARD_SIZE {
            return;
        }

        // If cell already has a tile, we must consume it
        if let Some(existing) = grid[row][col] {
            buf.push(existing.letter);
            if dict.has_prefix(buf) {
                self.dfs_row(
                    player,
                    dict,
                    grid,
                    cross_mask,
                    transposed,
                    row,
                    col + 1,
                    anchor_c,
                    buf,
                    used,
                    placed,
                    results,
                    nodes,
                    node_budget,
                );
            }
            buf.pop();
            return;
        }

        let mask = cross_mask[row][col];
        if mask == 0 {
            return;
        }

        let rack = &self.racks[player];
        let mut tried_letters = 0u32;
        let mut tried_blank = false;

        for (i, tile) in rack.iter().enumerate() {
            if used[i] {
                continue;
            }
            if tile.is_blank {
                if tried_blank {
                    continue;
                }
                tried_blank = true;
                // Prioritize high-utility letters for blank tiles to keep branching fast
                for ch in "EAIRSTONLCDUPMGHBYFVWKZXJQ".chars() {
                    let bit = 1u32 << (ch as u8 - b'A');
                    if (mask & bit) == 0 {
                        continue;
                    }
                    buf.push(ch);
                    if dict.has_prefix(buf) {
                        used[i] = true;
                        let (ar, ac) = if transposed { (col, row) } else { (row, col) };
                        placed.push(Placement {
                            row: ar,
                            col: ac,
                            rack_index: i,
                            assigned_letter: ch,
                        });
                        self.dfs_row(
                            player,
                            dict,
                            grid,
                            cross_mask,
                            transposed,
                            row,
                            col + 1,
                            anchor_c,
                            buf,
                            used,
                            placed,
                            results,
                            nodes,
                            node_budget,
                        );
                        placed.pop();
                        used[i] = false;
                    }
                    buf.pop();
                    if *nodes >= node_budget {
                        return;
                    }
                }
            } else {
                let bit = 1u32 << (tile.letter as u8 - b'A');
                if (tried_letters & bit) != 0 || (mask & bit) == 0 {
                    continue;
                }
                tried_letters |= bit;
                buf.push(tile.letter);
                if dict.has_prefix(buf) {
                    used[i] = true;
                    let (ar, ac) = if transposed { (col, row) } else { (row, col) };
                    placed.push(Placement {
                        row: ar,
                        col: ac,
                        rack_index: i,
                        assigned_letter: tile.letter,
                    });
                    self.dfs_row(
                        player,
                        dict,
                        grid,
                        cross_mask,
                        transposed,
                        row,
                        col + 1,
                        anchor_c,
                        buf,
                        used,
                        placed,
                        results,
                        nodes,
                        node_budget,
                    );
                    placed.pop();
                    used[i] = false;
                }
                buf.pop();
            }
        }
    }

    /// Serialize full game state to compact JSON for Kotlin/Compose UI.
    pub fn to_json(&self) -> String {
        let mut s = String::with_capacity(4096);
        s.push('{');
        s.push_str(&format!("\"vsAi\":{},", self.vs_ai));
        s.push_str(&format!("\"aiDifficulty\":{},", self.ai_difficulty));
        s.push_str(&format!("\"currentPlayer\":{},", self.current_player));
        s.push_str(&format!("\"scores\":[{},{}],", self.scores[0], self.scores[1]));
        s.push_str(&format!("\"bagCount\":{},", self.bag.len()));
        s.push_str(&format!("\"gameOver\":{},", self.game_over));
        match self.winner {
            Some(w) => s.push_str(&format!("\"winner\":{},", w)),
            None => s.push_str("\"winner\":-1,"),
        }
        s.push_str(&format!(
            "\"status\":\"{}\",",
            escape_json(&self.status_message)
        ));

        // Board: 225 cells
        s.push_str("\"board\":[");
        for r in 0..BOARD_SIZE {
            for c in 0..BOARD_SIZE {
                if r > 0 || c > 0 {
                    s.push(',');
                }
                let bcode = bonus_at(r, c).code();
                if let Some(t) = self.board[r][c] {
                    s.push_str(&format!(
                        "{{\"l\":\"{}\",\"b\":{},\"p\":{},\"m\":\"{}\"}}",
                        t.letter, t.is_blank, t.points, bcode
                    ));
                } else {
                    s.push_str(&format!("{{\"l\":\"\",\"b\":false,\"p\":0,\"m\":\"{}\"}}", bcode));
                }
            }
        }
        s.push_str("],");

        // Racks for both players
        s.push_str("\"racks\":[");
        for p in 0..2 {
            if p > 0 {
                s.push(',');
            }
            s.push('[');
            for (i, t) in self.racks[p].iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&format!(
                    "{{\"l\":\"{}\",\"b\":{},\"p\":{}}}",
                    t.letter, t.is_blank, t.points
                ));
            }
            s.push(']');
        }
        s.push_str("],");

        // Last move cells
        s.push_str("\"lastMove\":[");
        for (i, &(r, c)) in self.last_move_cells.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!("[{},{}]", r, c));
        }
        s.push_str("],");

        // Recent history (last 20 moves)
        s.push_str("\"history\":[");
        let start = self.history.len().saturating_sub(20);
        for (i, h) in self.history[start..].iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "{{\"p\":{},\"w\":\"{}\",\"s\":{},\"a\":\"{}\"}}",
                h.player,
                escape_json(&h.word),
                h.score,
                h.action
            ));
        }
        s.push_str("]}");
        s
    }
}

fn extract_and_score_word(
    board: &[[Option<Tile>; BOARD_SIZE]; BOARD_SIZE],
    placed_mask: &[[bool; BOARD_SIZE]; BOARD_SIZE],
    row: usize,
    col: usize,
    horizontal: bool,
) -> (String, u32) {
    let mut r = row;
    let mut c = col;
    if horizontal {
        while c > 0 && board[r][c - 1].is_some() {
            c -= 1;
        }
    } else {
        while r > 0 && board[r - 1][c].is_some() {
            r -= 1;
        }
    }

    let mut word = String::new();
    let mut sum = 0u32;
    let mut word_mult = 1u32;

    while r < BOARD_SIZE && c < BOARD_SIZE {
        if let Some(tile) = board[r][c] {
            word.push(tile.letter);
            let mut letter_pts = if tile.is_blank { 0 } else { tile.points };
            if placed_mask[r][c] {
                match bonus_at(r, c) {
                    Bonus::DL => letter_pts *= 2,
                    Bonus::TL => letter_pts *= 3,
                    Bonus::DW | Bonus::Center => word_mult *= 2,
                    Bonus::TW => word_mult *= 3,
                    Bonus::None => {}
                }
            }
            sum += letter_pts;
            if horizontal {
                c += 1;
            } else {
                r += 1;
            }
        } else {
            break;
        }
    }

    (word, sum * word_mult)
}

pub fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_loads_and_finds_words() {
        let d = Dictionary::global();
        assert!(d.len() > 260_000);
        assert!(d.contains("SCRABBLE"));
        assert!(d.contains("QI"));
        assert!(!d.contains("ZZZZZZ"));
    }

    #[test]
    fn ai_plays_valid_opening_and_followup() {
        let mut game = ScrabbleGame::new(true, 2);
        let ev1 = game.play_ai_turn().expect("opening turn should succeed");
        assert!(ev1.is_some());
        assert!(!game.is_board_empty());
        assert!(game.board[7][7].is_some());

        let ev2 = game.play_ai_turn().expect("followup turn should succeed");
        assert!(ev2.is_some());
        assert!(game.scores[0] > 0);
        assert!(game.scores[1] > 0);
    }
}
