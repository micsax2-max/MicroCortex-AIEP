use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-play — AIEP v0.2 Play & Self-Play RL Gym ("The Crow's Playground")
Domain: play | Interactive games (Tic-Tac-Toe, Codebreaker, Nim) + autonomous self-play Q-learning gym.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:       { "cmd":"info" }
- stats:      { "cmd":"stats" }

Write:
- new_game:   { "cmd":"new_game", "game":"tictactoe|codebreaker|nim" }
- move_play:  { "cmd":"move_play", "game":"tictactoe|codebreaker|nim", "input":"5" }
- self_play:  { "cmd":"self_play", "game":"tictactoe|nim", "episodes":5000 }
- nl:         { "cmd":"nl", "text":"self play tictactoe 5000" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PlayScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_game() -> String {
    "tictactoe".to_string()
}

fn default_episodes() -> usize {
    5000
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum PlayCmd {
    Info,
    Stats,
    NewGame {
        #[serde(default = "default_game")]
        game: String,
    },
    MovePlay {
        #[serde(default)]
        game: Option<String>,
        input: String,
    },
    SelfPlay {
        #[serde(default = "default_game")]
        game: String,
        #[serde(default = "default_episodes")]
        episodes: usize,
    },
    Nl {
        text: String,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PlayMemory {
    /// Q-values for Tic-Tac-Toe: key = `"<9-char board>:<action 0..8>"` -> expected reward [-1..1]
    #[serde(default)]
    pub ttt_q: BTreeMap<String, f32>,
    /// Q-values for Nim: key = `"<stones>:<take 1..3>"` -> expected reward [-1..1]
    #[serde(default)]
    pub nim_q: BTreeMap<String, f32>,
    /// Q-values for Blackjack (via card-engine): key = `"<player_val>:<dealer_up>:<hit|stand>"`
    #[serde(default)]
    pub bj_q: BTreeMap<String, f32>,
    #[serde(default)]
    pub ttt_episodes: u64,
    #[serde(default)]
    pub nim_episodes: u64,
    #[serde(default)]
    pub bj_episodes: u64,
    #[serde(default)]
    pub scrabble_games: u64,
    #[serde(default)]
    pub scrabble_best_word: String,
    #[serde(default)]
    pub scrabble_best_score: u32,
    #[serde(default)]
    pub scrabble_top_words: Vec<String>,
    #[serde(default)]
    pub chess_games: u64,
    #[serde(default)]
    pub chess_moves: Vec<String>,
    #[serde(default)]
    pub human_games_played: u64,
    #[serde(default)]
    pub active_game: String,
    #[serde(default)]
    pub ttt_board: [char; 9],
    #[serde(default)]
    pub nim_stones: u32,
    #[serde(default)]
    pub code_secret: String,
    #[serde(default)]
    pub code_guesses: u32,
}

pub struct PlayEngine {
    memory_path: PathBuf,
    mem: PlayMemory,
    rng: u64,
}

impl Default for PlayEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl PlayEngine {
    pub fn from_env() -> Self {
        let root = std::env::var("AIEP_SWARM_ROOT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm")
            });
        Self::with_path(root.join("data/play_memory.json"))
    }

    pub fn with_path(memory_path: PathBuf) -> Self {
        let mut mem: PlayMemory = fs::read_to_string(&memory_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if mem.ttt_board == ['\0'; 9] {
            mem.ttt_board = [' '; 9];
        }
        if mem.nim_stones == 0 {
            mem.nim_stones = 15;
        }
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
            | 1;
        Self {
            memory_path,
            mem,
            rng: seed,
        }
    }

    fn save(&self) {
        if let Some(parent) = self.memory_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(body) = serde_json::to_string(&self.mem) {
            let _ = fs::write(&self.memory_path, body);
        }
    }

    fn reload(&mut self) {
        if let Ok(raw) = fs::read_to_string(&self.memory_path) {
            if let Ok(m) = serde_json::from_str::<PlayMemory>(&raw) {
                self.mem = m;
                if self.mem.ttt_board == ['\0'; 9] {
                    self.mem.ttt_board = [' '; 9];
                }
            }
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn exec_new_game(&mut self, game: &str) -> Value {
        self.reload();
        let g = normalize_game(game);
        self.mem.active_game = g.to_string();
        match g {
            "codebreaker" => {
                let mut code = String::with_capacity(4);
                for _ in 0..4 {
                    let d = (self.next_u64() % 6) as u8 + b'1';
                    code.push(d as char);
                }
                self.mem.code_secret = code;
                self.mem.code_guesses = 0;
                self.save();
                let msg = "New Codebreaker game started! Guess my 4-digit secret (digits 1-6), e.g. `guess 1234`.";
                json!({ "game": "codebreaker", "summary": msg, "corrected": msg })
            }
            "nim" => {
                self.mem.nim_stones = 15;
                self.save();
                let msg = "New Nim game started: 15 stones on the table. Take 1, 2, or 3 stones (last stone wins), e.g. `take 2`.";
                json!({ "game": "nim", "stones": 15, "summary": msg, "corrected": msg })
            }
            _ => {
                self.mem.ttt_board = [' '; 9];
                self.save();
                let board_str = render_ttt(&self.mem.ttt_board);
                let msg = format!(
                    "New Noughts & Crosses game! You are X, Crow Brain is O (trained on {} self-play games).\n{}\nPlay a square 1-9, e.g. `move 5`.",
                    self.mem.ttt_episodes, board_str
                );
                json!({
                    "game": "tictactoe",
                    "board": board_str,
                    "trained_episodes": self.mem.ttt_episodes,
                    "summary": msg,
                    "corrected": msg,
                })
            }
        }
    }

    fn exec_move(&mut self, game_opt: Option<&str>, input: &str) -> Result<Value, EngineError> {
        self.reload();
        let g = game_opt
            .map(normalize_game)
            .unwrap_or_else(|| {
                if self.mem.active_game.is_empty() {
                    "tictactoe"
                } else {
                    normalize_game(&self.mem.active_game)
                }
            });

        match g {
            "codebreaker" => self.play_codebreaker_guess(input),
            "nim" => self.play_nim_move(input),
            _ => self.play_ttt_move(input),
        }
    }

    fn play_ttt_move(&mut self, input: &str) -> Result<Value, EngineError> {
        let sq: usize = input
            .chars()
            .find(|c| ('1'..='9').contains(c))
            .and_then(|c| c.to_digit(10))
            .map(|d| d as usize)
            .ok_or_else(|| EngineError::invalid("pick a square from 1 to 9 (e.g. `move 5`)"))?;
        let idx = sq - 1;

        if ttt_winner(&self.mem.ttt_board).is_some()
            || !self.mem.ttt_board.contains(&' ')
        {
            self.mem.ttt_board = [' '; 9];
        }

        if self.mem.ttt_board[idx] != ' ' {
            return Err(EngineError::invalid(format!(
                "square {sq} is already occupied"
            )));
        }

        self.mem.ttt_board[idx] = 'X';
        self.mem.active_game = "tictactoe".to_string();

        if ttt_winner(&self.mem.ttt_board) == Some('X') {
            self.mem.human_games_played += 1;
            self.save();
            let b = render_ttt(&self.mem.ttt_board);
            let msg = format!("You win! Nicely played!\n{b}\nSay `play tictactoe` for a rematch.");
            return Ok(json!({ "game": "tictactoe", "status": "human_win", "board": b, "summary": msg, "corrected": msg }));
        }
        if !self.mem.ttt_board.contains(&' ') {
            self.mem.human_games_played += 1;
            self.save();
            let b = render_ttt(&self.mem.ttt_board);
            let msg = format!("It's a draw!\n{b}\nSay `play tictactoe` for another round.");
            return Ok(json!({ "game": "tictactoe", "status": "draw", "board": b, "summary": msg, "corrected": msg }));
        }

        // Crow Brain chooses O using its learned Q-table!
        let ai_idx = choose_ttt_action(&self.mem.ttt_q, &self.mem.ttt_board, 'O', 0.0, &mut self.rng);
        self.mem.ttt_board[ai_idx] = 'O';

        let status = if ttt_winner(&self.mem.ttt_board) == Some('O') {
            self.mem.human_games_played += 1;
            "brain_win"
        } else if !self.mem.ttt_board.contains(&' ') {
            self.mem.human_games_played += 1;
            "draw"
        } else {
            "in_progress"
        };
        self.save();

        let b = render_ttt(&self.mem.ttt_board);
        let headline = match status {
            "brain_win" => format!("Crow Brain played {} and won!", ai_idx + 1),
            "draw" => format!("Crow Brain played {} — it's a draw!", ai_idx + 1),
            _ => format!("You played {sq}, Crow Brain played {}. Your move (1-9):", ai_idx + 1),
        };
        let msg = format!("{headline}\n{b}");
        Ok(json!({
            "game": "tictactoe",
            "human_move": sq,
            "brain_move": ai_idx + 1,
            "status": status,
            "board": b,
            "summary": msg,
            "corrected": msg,
        }))
    }

    fn play_nim_move(&mut self, input: &str) -> Result<Value, EngineError> {
        let take: u32 = input
            .chars()
            .find(|c| ('1'..='3').contains(c))
            .and_then(|c| c.to_digit(10))
            .ok_or_else(|| EngineError::invalid("take 1, 2, or 3 stones (e.g. `take 2`)"))?;
        if self.mem.nim_stones == 0 {
            self.mem.nim_stones = 15;
        }
        if take > self.mem.nim_stones {
            return Err(EngineError::invalid(format!(
                "only {} stone(s) left",
                self.mem.nim_stones
            )));
        }
        self.mem.nim_stones -= take;
        self.mem.active_game = "nim".to_string();

        if self.mem.nim_stones == 0 {
            self.mem.human_games_played += 1;
            self.save();
            let msg = format!("You took the last {take} stone(s) — you win! Say `play nim` for a rematch.");
            return Ok(json!({ "game": "nim", "stones": 0, "status": "human_win", "summary": msg, "corrected": msg }));
        }

        let ai_take = choose_nim_action(&self.mem.nim_q, self.mem.nim_stones, 0.0, &mut self.rng);
        self.mem.nim_stones -= ai_take;
        let status = if self.mem.nim_stones == 0 {
            self.mem.human_games_played += 1;
            "brain_win"
        } else {
            "in_progress"
        };
        self.save();

        let msg = if status == "brain_win" {
            format!("You took {take}. Crow Brain took the final {ai_take} stone(s) and won!")
        } else {
            format!("You took {take}, Crow Brain took {ai_take}. Stones left: {}. Your move (`take 1-3`):", self.mem.nim_stones)
        };
        Ok(json!({
            "game": "nim",
            "human_take": take,
            "brain_take": ai_take,
            "stones": self.mem.nim_stones,
            "status": status,
            "summary": msg,
            "corrected": msg,
        }))
    }

    fn play_codebreaker_guess(&mut self, input: &str) -> Result<Value, EngineError> {
        if self.mem.code_secret.len() != 4 {
            let _ = self.exec_new_game("codebreaker");
        }
        let guess: String = input.chars().filter(|c| ('1'..='6').contains(c)).take(4).collect();
        if guess.len() != 4 {
            return Err(EngineError::invalid("provide a 4-digit guess using digits 1-6 (e.g. `guess 1234`)"));
        }
        self.mem.code_guesses += 1;
        let secret_bytes = self.mem.code_secret.as_bytes();
        let guess_bytes = guess.as_bytes();
        let mut bulls = 0u32;
        let mut s_counts = [0u32; 6];
        let mut g_counts = [0u32; 6];
        for i in 0..4 {
            if secret_bytes[i] == guess_bytes[i] {
                bulls += 1;
            } else {
                s_counts[(secret_bytes[i] - b'1') as usize] += 1;
                g_counts[(guess_bytes[i] - b'1') as usize] += 1;
            }
        }
        let cows: u32 = (0..6).map(|i| s_counts[i].min(g_counts[i])).sum();
        let solved = bulls == 4;
        if solved {
            self.mem.human_games_played += 1;
            self.mem.code_secret.clear();
        }
        self.save();

        let msg = if solved {
            format!("Cracked it! {guess} is the secret code in {} guess(es)!", self.mem.code_guesses)
        } else {
            format!("Guess #{}: {guess} -> {bulls} exact spot(s), {cows} right digit(s) wrong spot.", self.mem.code_guesses)
        };
        Ok(json!({
            "game": "codebreaker",
            "guess": guess,
            "bulls": bulls,
            "cows": cows,
            "guesses": self.mem.code_guesses,
            "solved": solved,
            "summary": msg,
            "corrected": msg,
        }))
    }

    /// Autonomous Self-Play Q-Learning Gym: plays thousands of games against itself in milliseconds!
    fn exec_self_play(&mut self, game: &str, episodes: usize) -> Value {
        self.reload();
        let g = normalize_game(game);
        let eps_count = episodes.clamp(50, 50_000);
        let t0 = Instant::now();

        if g == "chess" {
            return self.exec_self_play_chess(episodes.clamp(4, 30));
        }
        if g == "blackjack" {
            return self.exec_self_play_blackjack(eps_count);
        }
        if g == "scrabble" {
            return self.exec_self_play_scrabble(episodes.clamp(1, 20));
        }

        if g == "nim" {
            let before_win = eval_nim_vs_random(&self.mem.nim_q, 200, &mut self.rng);
            let alpha = 0.25f32;
            let gamma = 0.95f32;
            for ep in 0..eps_count {
                let epsilon = (0.35 * (1.0 - ep as f32 / eps_count as f32)).max(0.05);
                let mut stones = 15u32;
                let mut turn = 0usize;
                let mut hist: [Vec<(u32, u32)>; 2] = [Vec::new(), Vec::new()];
                while stones > 0 {
                    let act = choose_nim_action(&self.mem.nim_q, stones, epsilon, &mut self.rng);
                    hist[turn].push((stones, act));
                    stones -= act;
                    if stones == 0 {
                        // `turn` won, `1 - turn` lost
                        update_nim_q(&mut self.mem.nim_q, &hist[turn], 1.0, alpha, gamma);
                        update_nim_q(&mut self.mem.nim_q, &hist[1 - turn], -1.0, alpha, gamma);
                        break;
                    }
                    turn = 1 - turn;
                }
            }
            self.mem.nim_episodes += eps_count as u64;
            let after_win = eval_nim_vs_random(&self.mem.nim_q, 200, &mut self.rng);
            self.save();
            let elapsed_ms = t0.elapsed().as_millis();
            let msg = format!(
                "Self-played {eps_count} Nim games in {elapsed_ms} ms! Win rate vs random: {:.1}% -> {:.1}% ({} total episodes, {} Q-states).",
                before_win, after_win, self.mem.nim_episodes, self.mem.nim_q.len()
            );
            return json!({
                "game": "nim",
                "episodes_run": eps_count,
                "total_episodes": self.mem.nim_episodes,
                "q_states": self.mem.nim_q.len(),
                "win_rate_before_pct": (before_win * 10.0).round() / 10.0,
                "win_rate_after_pct": (after_win * 10.0).round() / 10.0,
                "elapsed_ms": elapsed_ms,
                "summary": msg,
                "corrected": msg,
            });
        }

        // Default: Tic-Tac-Toe Self-Play RL
        let before_unbeaten = eval_ttt_vs_random(&self.mem.ttt_q, 200, &mut self.rng);
        let alpha = 0.25f32;
        let gamma = 0.95f32;

        for ep in 0..eps_count {
            let epsilon = (0.45 * (1.0 - ep as f32 / eps_count as f32)).max(0.08);
            let random_x = ep % 2 == 1; // 50% self-play + 50% random-opening sparring for full state coverage
            let mut board = [' '; 9];
            let mut hist_x: Vec<(String, usize)> = Vec::new();
            let mut hist_o: Vec<(String, usize)> = Vec::new();
            let mut player = 'X';

            loop {
                let state = board_key(&board, player);
                let act = if player == 'X' && random_x {
                    let empties: Vec<usize> = (0..9).filter(|&i| board[i] == ' ').collect();
                    empties[(next_rand_u64(&mut self.rng) as usize) % empties.len()]
                } else {
                    choose_ttt_action(&self.mem.ttt_q, &board, player, epsilon, &mut self.rng)
                };
                if player == 'X' {
                    hist_x.push((state, act));
                } else {
                    hist_o.push((state, act));
                }
                board[act] = player;

                if let Some(w) = ttt_winner(&board) {
                    if w == 'X' {
                        update_ttt_q(&mut self.mem.ttt_q, &hist_x, 1.0, alpha, gamma);
                        update_ttt_q(&mut self.mem.ttt_q, &hist_o, -1.0, alpha, gamma);
                    } else {
                        update_ttt_q(&mut self.mem.ttt_q, &hist_x, -1.0, alpha, gamma);
                        update_ttt_q(&mut self.mem.ttt_q, &hist_o, 1.0, alpha, gamma);
                    }
                    break;
                }
                if !board.contains(&' ') {
                    update_ttt_q(&mut self.mem.ttt_q, &hist_x, 0.25, alpha, gamma);
                    update_ttt_q(&mut self.mem.ttt_q, &hist_o, 0.25, alpha, gamma);
                    break;
                }
                player = if player == 'X' { 'O' } else { 'X' };
            }
        }

        self.mem.ttt_episodes += eps_count as u64;
        let after_unbeaten = eval_ttt_vs_random(&self.mem.ttt_q, 200, &mut self.rng);
        self.save();
        let elapsed_ms = t0.elapsed().as_millis();
        let msg = format!(
            "Crow Brain self-played {eps_count} Tic-Tac-Toe games in {elapsed_ms} ms! Unbeaten rate vs random: {:.1}% -> {:.1}% ({} total episodes, {} learned board states).",
            before_unbeaten, after_unbeaten, self.mem.ttt_episodes, self.mem.ttt_q.len()
        );
        json!({
            "game": "tictactoe",
            "episodes_run": eps_count,
            "total_episodes": self.mem.ttt_episodes,
            "q_states": self.mem.ttt_q.len(),
            "unbeaten_before_pct": (before_unbeaten * 10.0).round() / 10.0,
            "unbeaten_after_pct": (after_unbeaten * 10.0).round() / 10.0,
            "elapsed_ms": elapsed_ms,
            "summary": msg,
            "corrected": msg,
        })
    }

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low == "play info" || low == "play stats" || low == "game stats" {
            return self.exec_command(PlayCmd::Stats);
        }
        if low.starts_with("self play") || low.starts_with("self-play") || low.starts_with("train game") {
            let game = if low.contains("chess") {
                "chess"
            } else if low.contains("blackjack") || low.contains("cards") {
                "blackjack"
            } else if low.contains("scrabble") {
                "scrabble"
            } else if low.contains("nim") {
                "nim"
            } else {
                "tictactoe"
            };
            let default_n = if game == "chess" {
                12
            } else if game == "scrabble" {
                2
            } else if game == "blackjack" {
                2000
            } else {
                default_episodes()
            };
            let episodes = trimmed
                .split_whitespace()
                .find_map(|t| t.parse::<usize>().ok())
                .unwrap_or(default_n);
            return Ok(self.exec_self_play(game, episodes));
        }
        if low.starts_with("chess move ") {
            let mv = trimmed[11..].trim();
            return self.exec_chess_move(mv);
        }
        if low.starts_with("guess ") {
            return self.exec_move(Some("codebreaker"), trimmed);
        }
        if low.starts_with("take ") {
            return self.exec_move(Some("nim"), trimmed);
        }
        if low.starts_with("move ") {
            return self.exec_move(Some("tictactoe"), trimmed);
        }
        if low.starts_with("play ") || low.starts_with("new game") || low == "open chess" {
            if low.contains("chess") {
                return self.exec_play_chess();
            }
            if low.contains("blackjack") || low.contains("cards") {
                return Ok(self.exec_play_blackjack_demo());
            }
            if low.contains("scrabble") {
                return Ok(self.exec_self_play_scrabble(1));
            }
            if low.contains("codebreaker") || low.contains("mastermind") {
                return Ok(self.exec_new_game("codebreaker"));
            }
            if low.contains("nim") {
                return Ok(self.exec_new_game("nim"));
            }
            if trimmed.chars().any(|c| ('1'..='9').contains(&c)) && !low.contains("new") {
                return self.exec_move(Some("tictactoe"), trimmed);
            }
            return Ok(self.exec_new_game("tictactoe"));
        }
        Ok(self.exec_new_game("tictactoe"))
    }
    fn chess_binary(&self) -> Option<PathBuf> {
        let candidates = [
            PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/chess"),
            PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/RustChess-main/target/release/chess"),
        ];
        candidates.into_iter().find(|p| p.exists())
    }

    fn uci_bestmove(&self, bin: &PathBuf, moves: &[String], movetime_ms: u64) -> Result<String, EngineError> {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let mut child = Command::new(bin)
            .arg("uci")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| EngineError::io(format!("failed to start chess uci: {e}")))?;

        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "uci");
            let _ = writeln!(stdin, "isready");
            if moves.is_empty() {
                let _ = writeln!(stdin, "position startpos");
            } else {
                let _ = writeln!(stdin, "position startpos moves {}", moves.join(" "));
            }
            let _ = writeln!(stdin, "go movetime {movetime_ms}");
            let _ = writeln!(stdin, "quit");
        }

        let out = child
            .wait_with_output()
            .map_err(|e| EngineError::io(format!("chess uci failed: {e}")))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some(rest) = line.strip_prefix("bestmove ") {
                if let Some(mv) = rest.split_whitespace().next() {
                    return Ok(mv.to_string());
                }
            }
        }
        Err(EngineError::io("chess uci did not return a bestmove"))
    }

    fn exec_play_chess(&mut self) -> Result<Value, EngineError> {
        self.reload();
        let Some(bin) = self.chess_binary() else {
            return Err(EngineError::not_found(
                "RustChess binary not built yet (build RustChess-main in --release)",
            ));
        };
        self.mem.chess_moves.clear();
        self.mem.active_game = "chess".to_string();
        self.save();

        // Launch custom-asset MiCrowCortex Chess Web UI on port 7425 (Vs Crow Brain, Vs Opponent, Brain vs Brain)
        let _ = std::process::Command::new(&bin)
            .args(["web", "--port", "7425", "--color", "white"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();

        let url = "http://127.0.0.1:7425/";
        let msg = format!(
            "Launched MiCrowCortex Chess (custom assets + Vs Crow Brain / Vs Opponent / Brain vs Brain) at {url} — or play in HUD with `chess move e2e4`!"
        );
        Ok(json!({
            "game": "chess",
            "url": url,
            "binary": bin.to_string_lossy(),
            "modes": ["brain", "human", "watch"],
            "summary": msg,
            "corrected": msg,
        }))
    }

    fn exec_chess_move(&mut self, uci_move: &str) -> Result<Value, EngineError> {
        self.reload();
        let Some(bin) = self.chess_binary() else {
            return Err(EngineError::not_found("RustChess binary not found"));
        };
        let mv = uci_move.trim().to_ascii_lowercase();
        if mv.len() < 4 || mv.len() > 5 {
            return Err(EngineError::invalid("use UCI move format like `chess move e2e4`"));
        }
        self.mem.chess_moves.push(mv.clone());
        let reply = self.uci_bestmove(&bin, &self.mem.chess_moves, 150)?;
        if reply != "(none)" {
            self.mem.chess_moves.push(reply.clone());
        }
        self.save();
        let msg = format!(
            "Chess: you played {mv}, Crow Brain replied {reply} (ply {}).",
            self.mem.chess_moves.len()
        );
        Ok(json!({
            "game": "chess",
            "human_move": mv,
            "brain_move": reply,
            "plies": self.mem.chess_moves.len(),
            "moves": self.mem.chess_moves,
            "summary": msg,
            "corrected": msg,
        }))
    }

    fn exec_self_play_chess(&mut self, plies: usize) -> Value {
        let t0 = Instant::now();
        let Some(bin) = self.chess_binary() else {
            let msg = "RustChess binary not found; build RustChess-main first.";
            return json!({ "game": "chess", "ok": false, "summary": msg, "corrected": msg });
        };
        let mut moves: Vec<String> = Vec::new();
        for _ in 0..plies {
            match self.uci_bestmove(&bin, &moves, 40) {
                Ok(mv) if mv != "(none)" && !mv.is_empty() => moves.push(mv),
                _ => break,
            }
        }
        self.mem.chess_games += 1;
        self.save();
        let elapsed_ms = t0.elapsed().as_millis();
        let msg = format!(
            "Crow Brain self-played {} chess plies (via RustChess UCI) in {elapsed_ms} ms: {}",
            moves.len(),
            moves.join(" ")
        );
        json!({
            "game": "chess",
            "engine_source": "RustChess-main (UCI)",
            "plies_played": moves.len(),
            "total_chess_games": self.mem.chess_games,
            "moves": moves,
            "elapsed_ms": elapsed_ms,
            "summary": msg,
            "corrected": msg,
        })
    }

    fn exec_play_blackjack_demo(&mut self) -> Value {
        self.reload();
        let seed = self.next_u64();
        let mut table = card_engine::casino_session::BlackjackTable::new(1000, seed);
        table.apply("deal", 0, 0);
        let state: Value = serde_json::from_str(&table.to_json()).unwrap_or(json!({}));
        let p_val = state["spots"][0]["value"].as_u64().unwrap_or(0) as u32;
        let d_up = state["dealerValue"].as_u64().unwrap_or(0) as u32;
        let rec = if p_val >= 21 {
            "stand"
        } else {
            choose_bj_action(&self.mem.bj_q, p_val, d_up, 0.0, &mut self.rng)
        };
        let msg = format!(
            "Blackjack dealt (via card-engine): Player={p_val} vs Dealer upcard={d_up}. Crow Brain recommends: {} (trained on {} hands).",
            rec.to_uppercase(),
            self.mem.bj_episodes
        );
        json!({
            "game": "blackjack",
            "player_value": p_val,
            "dealer_upcard": d_up,
            "recommended_action": rec,
            "trained_episodes": self.mem.bj_episodes,
            "summary": msg,
            "corrected": msg,
        })
    }

    fn exec_self_play_blackjack(&mut self, episodes: usize) -> Value {
        let t0 = Instant::now();
        let before_wr = eval_bj_table(&self.mem.bj_q, 200, &mut self.rng);
        let alpha = 0.15f32;
        let gamma = 0.95f32;

        for ep in 0..episodes {
            let eps = (0.35 * (1.0 - ep as f32 / episodes as f32)).max(0.05);
            let seed = self.next_u64();
            let mut table = card_engine::casino_session::BlackjackTable::new(1000, seed);
            table.apply("deal", 0, 0);
            let mut hist: Vec<(u32, u32, &'static str)> = Vec::new();

            for _ in 0..8 {
                let st: Value = serde_json::from_str(&table.to_json()).unwrap_or(json!({}));
                if st["phase"].as_str() != Some("playing") {
                    break;
                }
                let p_val = st["spots"][0]["value"].as_u64().unwrap_or(0) as u32;
                let d_up = st["dealerValue"].as_u64().unwrap_or(0) as u32;
                let act = choose_bj_action(&self.mem.bj_q, p_val, d_up, eps, &mut self.rng);
                hist.push((p_val, d_up, act));
                table.apply(act, 0, 0);
                if act == "stand" {
                    break;
                }
            }

            let delta = table.bankroll() - 1000;
            let reward = if delta > 0 {
                1.0f32
            } else if delta < 0 {
                -1.0f32
            } else {
                0.0f32
            };
            let mut target = reward;
            for &(pv, du, act) in hist.iter().rev() {
                let key = format!("{pv}:{du}:{act}");
                let e = self.mem.bj_q.entry(key).or_insert(0.0);
                *e += alpha * (target - *e);
                target *= gamma;
            }
        }

        self.mem.bj_episodes += episodes as u64;
        let after_wr = eval_bj_table(&self.mem.bj_q, 200, &mut self.rng);
        self.save();
        let elapsed_ms = t0.elapsed().as_millis();
        let msg = format!(
            "Crow Brain self-played {episodes} Blackjack hands (via card-engine) in {elapsed_ms} ms! Non-loss rate: {:.1}% -> {:.1}% ({} total hands, {} learned states).",
            before_wr, after_wr, self.mem.bj_episodes, self.mem.bj_q.len()
        );
        json!({
            "game": "blackjack",
            "engine_source": "card-engine (/Cards)",
            "episodes_run": episodes,
            "total_episodes": self.mem.bj_episodes,
            "q_states": self.mem.bj_q.len(),
            "non_loss_before_pct": (before_wr * 10.0).round() / 10.0,
            "non_loss_after_pct": (after_wr * 10.0).round() / 10.0,
            "elapsed_ms": elapsed_ms,
            "summary": msg,
            "corrected": msg,
        })
    }

    fn exec_self_play_scrabble(&mut self, games: usize) -> Value {
        let t0 = Instant::now();
        let mut total_moves = 0usize;
        let mut total_score = 0u64;
        let mut best_word = self.mem.scrabble_best_word.clone();
        let mut best_score = self.mem.scrabble_best_score;
        let mut session_words: Vec<(u32, String)> = Vec::new();

        for _ in 0..games {
            let mut game = scrabble::game::ScrabbleGame::new(true, 2);
            for _turn in 0..40 {
                if game.game_over {
                    break;
                }
                let cands = game.find_candidate_moves(game.current_player, 4000);
                if let Some(best) = cands.first() {
                    match game.play_placements(&best.placements) {
                        Ok(mv) => {
                            total_moves += 1;
                            total_score += mv.score as u64;
                            if mv.score > best_score {
                                best_score = mv.score;
                                best_word = mv.primary_word.clone();
                            }
                            session_words.push((mv.score, mv.primary_word));
                        }
                        Err(_) => {
                            let _ = game.pass_turn();
                        }
                    }
                } else {
                    let _ = game.pass_turn();
                }
            }
            self.mem.scrabble_games += 1;
        }

        session_words.sort_by(|a, b| b.0.cmp(&a.0));
        let top_session: Vec<String> = session_words
            .iter()
            .take(6)
            .map(|(sc, w)| format!("{w} ({sc} pts)"))
            .collect();
        self.mem.scrabble_best_word = best_word.clone();
        self.mem.scrabble_best_score = best_score;
        if !top_session.is_empty() {
            self.mem.scrabble_top_words = top_session.clone();
        }
        self.save();

        let elapsed_ms = t0.elapsed().as_millis();
        let msg = format!(
            "Crow Brain self-played {games} Scrabble match(es) (via scrabble-rust) in {elapsed_ms} ms: {total_moves} words placed, {total_score} total pts! Best word: '{best_word}' ({best_score} pts). Top plays: {}",
            top_session.join(", ")
        );
        json!({
            "game": "scrabble",
            "engine_source": "scrabble (/scrabble-rust-master)",
            "games_run": games,
            "total_games": self.mem.scrabble_games,
            "moves_played": total_moves,
            "total_score": total_score,
            "best_word": best_word,
            "best_score": best_score,
            "top_words": top_session,
            "elapsed_ms": elapsed_ms,
            "summary": msg,
            "corrected": msg,
        })
    }
}

fn choose_bj_action(
    q: &BTreeMap<String, f32>,
    p_val: u32,
    d_up: u32,
    epsilon: f32,
    rng: &mut u64,
) -> &'static str {
    if p_val >= 20 {
        return "stand";
    }
    if p_val <= 11 {
        return "hit";
    }
    if next_rand_f32(rng) < epsilon {
        return if next_rand_u64(rng) % 2 == 0 { "hit" } else { "stand" };
    }
    let q_hit = *q.get(&format!("{p_val}:{d_up}:hit")).unwrap_or(&0.0);
    let q_stand = *q.get(&format!("{p_val}:{d_up}:stand")).unwrap_or(&0.0);
    if q_hit >= q_stand { "hit" } else { "stand" }
}

fn eval_bj_table(q: &BTreeMap<String, f32>, hands: usize, rng: &mut u64) -> f32 {
    let mut non_loss = 0usize;
    for _ in 0..hands {
        let seed = next_rand_u64(rng);
        let mut table = card_engine::casino_session::BlackjackTable::new(1000, seed);
        table.apply("deal", 0, 0);
        for _ in 0..8 {
            let st: Value = serde_json::from_str(&table.to_json()).unwrap_or(json!({}));
            if st["phase"].as_str() != Some("playing") {
                break;
            }
            let p_val = st["spots"][0]["value"].as_u64().unwrap_or(0) as u32;
            let d_up = st["dealerValue"].as_u64().unwrap_or(0) as u32;
            let act = choose_bj_action(q, p_val, d_up, 0.0, rng);
            table.apply(act, 0, 0);
            if act == "stand" {
                break;
            }
        }
        if table.bankroll() >= 1000 {
            non_loss += 1;
        }
    }
    (non_loss as f32 / hands as f32) * 100.0
}

fn normalize_game(raw: &str) -> &'static str {
    let low = raw.trim().to_ascii_lowercase();
    if low.contains("chess") {
        "chess"
    } else if low.contains("blackjack") || low.contains("cards") {
        "blackjack"
    } else if low.contains("scrabble") {
        "scrabble"
    } else if low.contains("code") || low.contains("master") {
        "codebreaker"
    } else if low.contains("nim") {
        "nim"
    } else {
        "tictactoe"
    }
}

fn board_key(board: &[char; 9], player: char) -> String {
    // Canonical perspective: 'M' = me (current player), 'E' = enemy, '.' = empty
    let mut s = String::with_capacity(9);
    for &c in board {
        if c == ' ' {
            s.push('.');
        } else if c == player {
            s.push('M');
        } else {
            s.push('E');
        }
    }
    s
}

fn ttt_winner(b: &[char; 9]) -> Option<char> {
    const LINES: [[usize; 3]; 8] = [
        [0, 1, 2], [3, 4, 5], [6, 7, 8],
        [0, 3, 6], [1, 4, 7], [2, 5, 8],
        [0, 4, 8], [2, 4, 6],
    ];
    for [a, c, d] in LINES {
        if b[a] != ' ' && b[a] == b[c] && b[c] == b[d] {
            return Some(b[a]);
        }
    }
    None
}

fn render_ttt(b: &[char; 9]) -> String {
    let cell = |i: usize| -> String {
        if b[i] == ' ' {
            (i + 1).to_string()
        } else {
            b[i].to_string()
        }
    };
    format!(
        " {} | {} | {}\n---+---+---\n {} | {} | {}\n---+---+---\n {} | {} | {}",
        cell(0), cell(1), cell(2),
        cell(3), cell(4), cell(5),
        cell(6), cell(7), cell(8)
    )
}

fn choose_ttt_action(
    q: &BTreeMap<String, f32>,
    board: &[char; 9],
    player: char,
    epsilon: f32,
    rng: &mut u64,
) -> usize {
    let empties: Vec<usize> = (0..9).filter(|&i| board[i] == ' ').collect();
    if empties.len() == 1 {
        return empties[0];
    }
    let r = next_rand_f32(rng);
    if r < epsilon {
        return empties[(next_rand_u64(rng) as usize) % empties.len()];
    }
    // 1-ply crow instinct: take an immediate winning move or block an immediate loss
    let opp = if player == 'X' { 'O' } else { 'X' };
    for &a in &empties {
        let mut b2 = *board;
        b2[a] = player;
        if ttt_winner(&b2) == Some(player) {
            return a;
        }
    }
    for &a in &empties {
        let mut b2 = *board;
        b2[a] = opp;
        if ttt_winner(&b2) == Some(opp) {
            return a;
        }
    }
    let state = board_key(board, player);
    let mut best_a = empties[0];
    let mut best_q = f32::NEG_INFINITY;
    for &a in &empties {
        let key = format!("{state}:{a}");
        let val = *q.get(&key).unwrap_or(&0.0);
        if val > best_q {
            best_q = val;
            best_a = a;
        }
    }
    best_a
}

fn update_ttt_q(
    q: &mut BTreeMap<String, f32>,
    hist: &[(String, usize)],
    final_reward: f32,
    alpha: f32,
    gamma: f32,
) {
    let mut target = final_reward;
    for (state, act) in hist.iter().rev() {
        let key = format!("{state}:{act}");
        let entry = q.entry(key).or_insert(0.0);
        *entry += alpha * (target - *entry);
        target *= gamma;
    }
}

fn eval_ttt_vs_random(q: &BTreeMap<String, f32>, games: usize, rng: &mut u64) -> f32 {
    let mut unbeaten = 0usize;
    for _ in 0..games {
        let mut board = [' '; 9];
        let mut player = 'X';
        loop {
            let act = if player == 'O' {
                choose_ttt_action(q, &board, 'O', 0.0, rng)
            } else {
                let empties: Vec<usize> = (0..9).filter(|&i| board[i] == ' ').collect();
                empties[(next_rand_u64(rng) as usize) % empties.len()]
            };
            board[act] = player;
            if let Some(w) = ttt_winner(&board) {
                if w == 'O' {
                    unbeaten += 1;
                }
                break;
            }
            if !board.contains(&' ') {
                unbeaten += 1;
                break;
            }
            player = if player == 'X' { 'O' } else { 'X' };
        }
    }
    (unbeaten as f32 / games as f32) * 100.0
}

fn choose_nim_action(q: &BTreeMap<String, f32>, stones: u32, epsilon: f32, rng: &mut u64) -> u32 {
    let max_take = stones.min(3);
    if max_take == 1 {
        return 1;
    }
    if next_rand_f32(rng) < epsilon {
        return (next_rand_u64(rng) as u32 % max_take) + 1;
    }
    let mut best_a = 1u32;
    let mut best_q = f32::NEG_INFINITY;
    for a in 1..=max_take {
        let key = format!("{stones}:{a}");
        let val = *q.get(&key).unwrap_or(&0.0);
        if val > best_q {
            best_q = val;
            best_a = a;
        }
    }
    best_a
}

fn update_nim_q(
    q: &mut BTreeMap<String, f32>,
    hist: &[(u32, u32)],
    final_reward: f32,
    alpha: f32,
    gamma: f32,
) {
    let mut target = final_reward;
    for &(stones, act) in hist.iter().rev() {
        let key = format!("{stones}:{act}");
        let entry = q.entry(key).or_insert(0.0);
        *entry += alpha * (target - *entry);
        target *= gamma;
    }
}

fn eval_nim_vs_random(q: &BTreeMap<String, f32>, games: usize, rng: &mut u64) -> f32 {
    let mut wins = 0usize;
    for _ in 0..games {
        let mut stones = 15u32;
        let mut ai_turn = true;
        while stones > 0 {
            let take = if ai_turn {
                choose_nim_action(q, stones, 0.0, rng)
            } else {
                (next_rand_u64(rng) as u32 % stones.min(3)) + 1
            };
            stones -= take;
            if stones == 0 {
                if ai_turn {
                    wins += 1;
                }
                break;
            }
            ai_turn = !ai_turn;
        }
    }
    (wins as f32 / games as f32) * 100.0
}

fn next_rand_u64(rng: &mut u64) -> u64 {
    let mut x = *rng;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *rng = x;
    x
}

fn next_rand_f32(rng: &mut u64) -> f32 {
    ((next_rand_u64(rng) >> 40) as f32) / ((1u32 << 24) as f32)
}

impl AiEngine for PlayEngine {
    type Scene = PlayScene;
    type Command = PlayCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-play",
            env!("CARGO_PKG_VERSION"),
            "play",
            "Play & Self-Play RL Gym Specialist: interactive Tic-Tac-Toe, Codebreaker, Nim & autonomous Q-learning",
        )
        .with_formats(&["json"])
    }

    fn schema(&self) -> &'static str {
        SCHEMA
    }

    fn render_scene(
        &mut self,
        _scene: Self::Scene,
        _opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError> {
        self.inspect(&InspectRequest::default())
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "play".to_string(),
            nodes: vec![NodeReport {
                id: "play".to_string(),
                kind: "rl_gym".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "ttt_episodes": self.mem.ttt_episodes,
                    "ttt_q_states": self.mem.ttt_q.len(),
                    "nim_episodes": self.mem.nim_episodes,
                    "human_games_played": self.mem.human_games_played,
                }),
            }],
            summary: json!({
                "ttt_episodes": self.mem.ttt_episodes,
                "nim_episodes": self.mem.nim_episodes,
                "human_games_played": self.mem.human_games_played,
            }),
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_string_pretty(&self.mem)
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len() }),
        })
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            PlayCmd::Info | PlayCmd::Stats => {
                self.reload();
                Ok(json!({
                    "engine": "aiep-play",
                    "games": ["tictactoe", "codebreaker", "nim"],
                    "ttt_self_play_episodes": self.mem.ttt_episodes,
                    "ttt_learned_states": self.mem.ttt_q.len(),
                    "nim_self_play_episodes": self.mem.nim_episodes,
                    "nim_learned_states": self.mem.nim_q.len(),
                    "human_games_played": self.mem.human_games_played,
                    "memory_file": self.memory_path.to_string_lossy(),
                    "summary": format!(
                        "Crow's Playground: {} Tic-Tac-Toe & {} Nim self-play episodes ({} learned states), {} human games.",
                        self.mem.ttt_episodes,
                        self.mem.nim_episodes,
                        self.mem.ttt_q.len() + self.mem.nim_q.len(),
                        self.mem.human_games_played
                    ),
                }))
            }
            PlayCmd::NewGame { game } => Ok(self.exec_new_game(&game)),
            PlayCmd::MovePlay { game, input } => self.exec_move(game.as_deref(), &input),
            PlayCmd::SelfPlay { game, episodes } => Ok(self.exec_self_play(&game, episodes)),
            PlayCmd::Nl { text } => self.exec_nl(&text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let tmp = std::env::temp_dir().join("aiep_play_conf.json");
        let _ = fs::remove_file(&tmp);
        let mut eng = PlayEngine::with_path(tmp.clone());
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-play must conform to AIEP v0.2");
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn self_play_improves_nim_and_tictactoe() {
        let tmp = std::env::temp_dir().join("aiep_play_rl_test.json");
        let _ = fs::remove_file(&tmp);
        let mut eng = PlayEngine::with_path(tmp.clone());
        let nim = eng.exec_self_play("nim", 2000);
        assert!(nim["win_rate_after_pct"].as_f64().unwrap() >= 85.0);
        let ttt = eng.exec_self_play("tictactoe", 3000);
        assert!(ttt["unbeaten_after_pct"].as_f64().unwrap() >= 80.0);
        let _ = fs::remove_file(&tmp);
    }
}
