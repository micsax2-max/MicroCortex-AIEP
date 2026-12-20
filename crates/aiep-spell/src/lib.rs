mod data;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::data::{COMMON_TYPOS, CORE_WORDS, TECH_ALLOWLIST};

const SCHEMA: &str = r#"# aiep-spell — AIEP v0.1 Offline Spelling & Grammar Engine
Domain: text | Fast offline spelling & lightweight grammar correction (235k+ words).

## Scene (render)
{ "text": "Your text to check and fix.", "grammar": true }

## Commands (`cmd`)
Read-only:
- check:     { "cmd":"check", "text":"teh sworm is posible", "grammar":true }
- fix:       { "cmd":"fix", "text":"teh sworm is posible", "grammar":true }
- list_dict: { "cmd":"list_dict" }

Write (policy-gated):
- add_word:  { "cmd":"add_word", "word":"AIEP" }
"#;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SpellScene {
    pub text: String,
    #[serde(default = "default_true")]
    pub grammar: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum SpellCommand {
    Check {
        text: String,
        #[serde(default = "default_true")]
        grammar: bool,
    },
    Fix {
        text: String,
        #[serde(default = "default_true")]
        grammar: bool,
    },
    AddWord {
        word: String,
    },
    ListDict,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpellIssue {
    pub kind: String,
    pub original: String,
    pub suggestion: String,
    pub offset: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpellResult {
    pub text: String,
    pub corrected: String,
    pub changed: bool,
    pub fixes_applied: usize,
    pub issues: Vec<SpellIssue>,
}

pub struct SpellEngine {
    typos: HashMap<&'static str, &'static str>,
    core: HashSet<&'static str>,
    tech: HashSet<&'static str>,
    dict_lower: HashSet<String>,
    dict_proper: HashSet<String>,
    user_dict: BTreeSet<String>,
    user_dict_path: PathBuf,
    last_result: Option<SpellResult>,
    warnings: Vec<String>,
}

impl Default for SpellEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SpellEngine {
    pub fn new() -> Self {
        let typos: HashMap<&'static str, &'static str> = COMMON_TYPOS.iter().copied().collect();
        let core: HashSet<&'static str> = CORE_WORDS.iter().copied().collect();
        let tech: HashSet<&'static str> = TECH_ALLOWLIST.iter().copied().collect();

        let mut dict_lower = HashSet::with_capacity(220_000);
        let mut dict_proper = HashSet::with_capacity(30_000);
        let mut warnings = Vec::new();

        for &w in CORE_WORDS.iter().chain(TECH_ALLOWLIST.iter()) {
            dict_lower.insert(w.to_string());
        }

        let sys_paths = ["/usr/share/dict/words", "/usr/share/dict/american-english"];
        let mut loaded_sys = false;
        for path in sys_paths {
            if let Ok(contents) = fs::read_to_string(path) {
                for line in contents.lines() {
                    let w = line.trim();
                    if w.is_empty() || !w.is_ascii() {
                        continue;
                    }
                    if w.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                        dict_proper.insert(w.to_ascii_lowercase());
                    } else {
                        dict_lower.insert(w.to_string());
                    }
                }
                loaded_sys = true;
                break;
            }
        }
        if !loaded_sys {
            warnings.push("system dictionary not found; using built-in core/tech wordlists".to_string());
        }

        let user_dict_path = default_user_dict_path();
        let mut user_dict = BTreeSet::new();
        if let Ok(contents) = fs::read_to_string(&user_dict_path) {
            for line in contents.lines() {
                let w = line.trim();
                if !w.is_empty() && !w.starts_with('#') {
                    user_dict.insert(w.to_ascii_lowercase());
                }
            }
        }

        Self {
            typos,
            core,
            tech,
            dict_lower,
            dict_proper,
            user_dict,
            user_dict_path,
            last_result: None,
            warnings,
        }
    }

    fn is_known(&self, lower: &str) -> bool {
        self.user_dict.contains(lower)
            || self.tech.contains(lower)
            || self.core.contains(lower)
            || self.dict_lower.contains(lower)
            || self.dict_proper.contains(lower)
    }

    fn suggest_word(&self, lower: &str) -> Option<String> {
        if let Some(&fixed) = self.typos.get(lower) {
            if fixed != lower {
                return Some(fixed.to_string());
            }
        }
        if self.is_known(lower) {
            return None;
        }
        // Very short tokens (1-2 chars) are too ambiguous to auto-correct safely unless in COMMON_TYPOS.
        if lower.len() <= 2 {
            return None;
        }

        // Check collapsed repeated letters first (e.g. "loadds" -> "loads", "heellooo" -> "hello")
        let collapsed = collapse_repeats(lower);
        if collapsed != lower && self.is_known(&collapsed) {
            return Some(collapsed);
        }

        // Check edit distance 1 first.
        let mut best: Option<(String, i32)> = None;
        for cand in edits1(lower) {
            if self.is_known(&cand) {
                let score = self.score_candidate(lower, &cand, 1);
                if best.as_ref().map_or(true, |(_, s)| score > *s) {
                    best = Some((cand, score));
                }
            }
        }
        // Also try edit distance 1 from the repeat-collapsed form (e.g. "breaasd" -> "breasd" -> "bread")
        if collapsed != lower {
            for cand in edits1(&collapsed) {
                if self.is_known(&cand) {
                    let score = self.score_candidate(lower, &cand, 1) - 10;
                    if best.as_ref().map_or(true, |(_, s)| score > *s) {
                        best = Some((cand, score));
                    }
                }
            }
        }
        if let Some((word, _)) = best {
            return Some(word);
        }

        // Edit distance 2 (skip on very long words to stay sub-10ms).
        if lower.len() <= 14 {
            let e1 = edits1(lower);
            for mid in &e1 {
                for cand in edits1(mid) {
                    if self.is_known(&cand) {
                        let score = self.score_candidate(lower, &cand, 2);
                        if best.as_ref().map_or(true, |(_, s)| score > *s) {
                            best = Some((cand, score));
                        }
                    }
                }
            }
        }
        best.map(|(w, _)| w)
    }

    fn score_candidate(&self, orig: &str, cand: &str, dist: i32) -> i32 {
        let mut score = if dist == 1 { 1000 } else { 400 };
        if self.user_dict.contains(cand) {
            score += 400;
        } else if self.core.contains(cand) {
            score += 360;
        } else if self.tech.contains(cand) {
            score += 240;
        } else if self.dict_lower.contains(cand) {
            score += 50;
        }
        // Prefer same first letter, same plural 's' ending, and similar length.
        if orig.as_bytes().first() == cand.as_bytes().first() {
            score += 40;
        }
        if orig.ends_with('s') && cand.ends_with('s') {
            score += 35;
        }
        let len_diff = (orig.len() as i32 - cand.len() as i32).abs();
        score -= len_diff * 15;
        // Prefer single-character substitution/transposition over awkward insertions.
        if dist == 1 && is_adjacent_transposition(orig, cand) {
            score += 30;
        }
        if dist == 1 && orig.len() == cand.len() && is_qwerty_near_sub(orig, cand) {
            score += 20;
        }
        score
    }

    pub fn analyze(&self, raw_text: &str, grammar: bool) -> SpellResult {
        let text = strip_spell_prefix(raw_text);
        let mut issues = Vec::new();
        let mut out = String::with_capacity(text.len() + 16);

        let tokens = tokenize(text);
        let mut prev_word_lower: Option<String> = None;
        let mut at_sentence_start = true;
        let mut skip_next_leading_space = false;

        for tok in &tokens {
            if !tok.is_word {
                let mut s = tok.text.as_str();
                if skip_next_leading_space {
                    s = s.strip_prefix(' ').unwrap_or(s);
                    skip_next_leading_space = false;
                }
                if grammar {
                    // Remove stray single space before standard closing punctuation.
                    let cleaned = strip_space_before_punct(s);
                    if cleaned != s {
                        issues.push(SpellIssue {
                            kind: "punctuation".to_string(),
                            original: s.to_string(),
                            suggestion: cleaned.clone(),
                            offset: tok.offset,
                        });
                        out.push_str(&cleaned);
                    } else {
                        out.push_str(s);
                    }
                    if s.contains('.') || s.contains('!') || s.contains('?') {
                        at_sentence_start = true;
                        prev_word_lower = None;
                    }
                } else {
                    out.push_str(s);
                }
                continue;
            }

            let word = tok.text.as_str();
            let lower = word.to_ascii_lowercase();

            // Duplicate consecutive word check.
            if grammar {
                if let Some(ref prev) = prev_word_lower {
                    if prev == &lower && lower.len() >= 2 {
                        issues.push(SpellIssue {
                            kind: "duplicate".to_string(),
                            original: format!("{word} {word}"),
                            suggestion: word.to_string(),
                            offset: tok.offset,
                        });
                        // Trim the trailing space already emitted before this duplicate.
                        if out.ends_with(' ') {
                            out.pop();
                        }
                        skip_next_leading_space = false;
                        continue;
                    }
                }
            }

            let mut replacement: Option<(String, &str)> = None;

            if grammar && word == "i" {
                replacement = Some(("I".to_string(), "grammar"));
            } else if !should_skip_word(word) {
                // Check full token first (handles `dont -> don't`, `im -> I'm`).
                if let Some(&fixed) = self.typos.get(lower.as_str()) {
                    if fixed != lower {
                        replacement = Some((match_case(word, fixed), "spelling"));
                    }
                } else if let Some((stem, suffix)) = split_apostrophe(word) {
                    let stem_lower = stem.to_ascii_lowercase();
                    if !should_skip_word(stem) {
                        if let Some(sugg) = self.suggest_word(&stem_lower) {
                            let cased = match_case(stem, &sugg);
                            replacement = Some((format!("{cased}{suffix}"), "spelling"));
                        }
                    }
                } else if let Some(sugg) = self.suggest_word(&lower) {
                    replacement = Some((match_case(word, &sugg), "spelling"));
                }
            }

            let mut emitted = match replacement {
                Some((sugg, kind)) => {
                    if sugg != word {
                        issues.push(SpellIssue {
                            kind: kind.to_string(),
                            original: word.to_string(),
                            suggestion: sugg.clone(),
                            offset: tok.offset,
                        });
                    }
                    sugg
                }
                None => word.to_string(),
            };

            if grammar && at_sentence_start && emitted.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && !should_skip_word(&emitted) {
                let cap = capitalize_first(&emitted);
                issues.push(SpellIssue {
                    kind: "capitalization".to_string(),
                    original: emitted,
                    suggestion: cap.clone(),
                    offset: tok.offset,
                });
                emitted = cap;
            }

            at_sentence_start = false;
            prev_word_lower = Some(emitted.to_ascii_lowercase());
            out.push_str(&emitted);
        }

        let changed = out != text;
        let fixes_applied = issues.len();
        SpellResult {
            text: text.to_string(),
            corrected: out,
            changed,
            fixes_applied,
            issues,
        }
    }
}

impl AiEngine for SpellEngine {
    type Scene = SpellScene;
    type Command = SpellCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-spell",
            env!("CARGO_PKG_VERSION"),
            "text",
            "Offline spelling & lightweight grammar correction engine",
        )
        .with_formats(&["json", "txt"])
    }

    fn schema(&self) -> &'static str {
        SCHEMA
    }

    fn render_scene(
        &mut self,
        scene: Self::Scene,
        _opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError> {
        let res = self.analyze(&scene.text, scene.grammar);
        self.last_result = Some(res);
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            SpellCommand::Check { text, grammar } => {
                let res = self.analyze(&text, grammar);
                let val = serde_json::to_value(&res)
                    .map_err(|e| EngineError::render(format!("serialize failed: {e}")))?;
                self.last_result = Some(res);
                Ok(val)
            }
            SpellCommand::Fix { text, grammar } => {
                let res = self.analyze(&text, grammar);
                let copied = if res.changed {
                    copy_to_clipboard(&res.corrected)
                } else {
                    false
                };
                let val = json!({
                    "text": res.text,
                    "corrected": res.corrected,
                    "changed": res.changed,
                    "fixes_applied": res.fixes_applied,
                    "copied_to_clipboard": copied,
                });
                self.last_result = Some(res);
                Ok(val)
            }
            SpellCommand::AddWord { word } => {
                let clean = word.trim();
                if clean.is_empty() || clean.chars().any(char::is_whitespace) {
                    return Err(EngineError::invalid("`word` must be a single non-empty word"));
                }
                let lower = clean.to_ascii_lowercase();
                let inserted = self.user_dict.insert(lower.clone());
                if inserted {
                    if let Some(parent) = self.user_dict_path.parent() {
                        fs::create_dir_all(parent)
                            .map_err(|e| EngineError::io(format!("create dict dir: {e}")))?;
                    }
                    let mut f = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&self.user_dict_path)
                        .map_err(|e| EngineError::io(format!("open user dict: {e}")))?;
                    writeln!(f, "{lower}")
                        .map_err(|e| EngineError::io(format!("write user dict: {e}")))?;
                }
                Ok(json!({
                    "word": clean,
                    "added": inserted,
                    "dict_path": self.user_dict_path.to_string_lossy(),
                }))
            }
            SpellCommand::ListDict => {
                let words: Vec<&String> = self.user_dict.iter().collect();
                Ok(json!({
                    "count": words.len(),
                    "dict_path": self.user_dict_path.to_string_lossy(),
                    "words": words,
                    "system_dict_size": self.dict_lower.len() + self.dict_proper.len(),
                }))
            }
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let (summary, nodes) = match &self.last_result {
            Some(res) => {
                let nodes = res
                    .issues
                    .iter()
                    .enumerate()
                    .map(|(i, iss)| NodeReport {
                        id: format!("issue_{i}"),
                        kind: iss.kind.clone(),
                        visible: true,
                        bounds: None,
                        metrics: json!({
                            "original": iss.original,
                            "suggestion": iss.suggestion,
                            "offset": iss.offset,
                        }),
                    })
                    .collect();
                (
                    json!({
                        "changed": res.changed,
                        "fixes_applied": res.fixes_applied,
                        "corrected": res.corrected,
                        "system_dict_size": self.dict_lower.len() + self.dict_proper.len(),
                    }),
                    nodes,
                )
            }
            None => (
                json!({
                    "system_dict_size": self.dict_lower.len() + self.dict_proper.len(),
                    "user_dict_size": self.user_dict.len(),
                }),
                Vec::new(),
            ),
        };
        Ok(InspectEnvelope {
            domain: "text".to_string(),
            summary,
            nodes,
            warnings: self.warnings.clone(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let content = self
            .last_result
            .as_ref()
            .map(|r| r.corrected.clone())
            .unwrap_or_default();
        fs::write(path, &content).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({ "bytes": content.len() }),
        })
    }
}

fn copy_to_clipboard(text: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        if let Ok(mut child) = Command::new("/usr/bin/pbcopy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            return child.wait().map(|s| s.success()).unwrap_or(false);
        }
    }
    false
}

fn default_user_dict_path() -> PathBuf {
    if let Ok(p) = std::env::var("AIEP_SPELL_DICT") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/aiep-swarm/dict.txt");
    }
    PathBuf::from(".aiep-dict.txt")
}

struct Token {
    text: String,
    offset: usize,
    is_word: bool,
}

fn tokenize(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = input.char_indices().peekable();
    while let Some(&(start, ch)) = chars.peek() {
        let is_word = is_word_start(ch);
        let mut end = start;
        while let Some(&(idx, c)) = chars.peek() {
            let cont = if is_word {
                c.is_alphanumeric() || c == '\'' || c == '_' || c == '-'
            } else {
                !is_word_start(c)
            };
            if cont {
                end = idx + c.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        tokens.push(Token {
            text: input[start..end].to_string(),
            offset: start,
            is_word,
        });
    }
    tokens
}

fn is_word_start(c: char) -> bool {
    c.is_alphabetic()
}

fn should_skip_word(word: &str) -> bool {
    if word.is_empty() {
        return true;
    }
    if !word.is_ascii() {
        return true;
    }
    if word.chars().any(|c| c.is_ascii_digit() || c == '_' || c == '-') {
        return true;
    }
    // Skip ALL CAPS acronyms (e.g. AIEP, JSON, OS).
    if word.len() >= 2 && word.chars().all(|c| !c.is_ascii_lowercase()) {
        return true;
    }
    // Skip camelCase / PascalCase identifiers (e.g. SwarmHost, aiepCore).
    let has_internal_upper = word.chars().skip(1).any(|c| c.is_ascii_uppercase());
    if has_internal_upper {
        return true;
    }
    false
}

fn split_apostrophe(word: &str) -> Option<(&str, &str)> {
    let idx = word.find('\'')?;
    if idx == 0 || idx + 1 >= word.len() {
        return None;
    }
    Some((&word[..idx], &word[idx..]))
}

fn match_case(orig: &str, replacement: &str) -> String {
    // Preserve explicit uppercase in replacements like "I'm" / "I've".
    if replacement.starts_with("I'") {
        return replacement.to_string();
    }
    if orig.len() >= 2 && orig.chars().all(|c| !c.is_ascii_lowercase()) {
        return replacement.to_ascii_uppercase();
    }
    if orig.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        return capitalize_first(replacement);
    }
    replacement.to_string()
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut out = first.to_ascii_uppercase().to_string();
            out.push_str(chars.as_str());
            out
        }
    }
}

fn strip_space_before_punct(s: &str) -> String {
    let mut out = s.to_string();
    for p in [" ,", " .", " !", " ?", " ;", " :"] {
        let rep = &p[1..];
        while out.contains(p) {
            out = out.replace(p, rep);
        }
    }
    out
}

fn edits1(word: &str) -> Vec<String> {
    let bytes = word.as_bytes();
    let n = bytes.len();
    let mut out = Vec::with_capacity(54 * n + 25);

    // Deletes
    for i in 0..n {
        let mut s = String::with_capacity(n - 1);
        s.push_str(&word[..i]);
        s.push_str(&word[i + 1..]);
        out.push(s);
    }
    // Transposes
    for i in 0..n.saturating_sub(1) {
        if bytes[i] != bytes[i + 1] {
            let mut b = bytes.to_vec();
            b.swap(i, i + 1);
            if let Ok(s) = String::from_utf8(b) {
                out.push(s);
            }
        }
    }
    // Replaces
    for i in 0..n {
        for c in b'a'..=b'z' {
            if c != bytes[i] {
                let mut b = bytes.to_vec();
                b[i] = c;
                if let Ok(s) = String::from_utf8(b) {
                    out.push(s);
                }
            }
        }
    }
    // Inserts
    for i in 0..=n {
        for c in b'a'..=b'z' {
            let mut s = String::with_capacity(n + 1);
            s.push_str(&word[..i]);
            s.push(c as char);
            s.push_str(&word[i..]);
            out.push(s);
        }
    }
    out
}

fn is_adjacent_transposition(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != bb.len() || ab.len() < 2 {
        return false;
    }
    let diffs: Vec<usize> = (0..ab.len()).filter(|&i| ab[i] != bb[i]).collect();
    diffs.len() == 2 && diffs[1] == diffs[0] + 1 && ab[diffs[0]] == bb[diffs[1]] && ab[diffs[1]] == bb[diffs[0]]
}

fn qwerty_pos(c: u8) -> Option<(i32, i32)> {
    const ROWS: [&[u8]; 3] = [b"qwertyuiop", b"asdfghjkl", b"zxcvbnm"];
    for (r, row) in ROWS.iter().enumerate() {
        if let Some(col) = row.iter().position(|&k| k == c) {
            return Some((r as i32, col as i32));
        }
    }
    None
}

fn strip_spell_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    for p in [
        "check spelling:",
        "check spelling ",
        "fix spelling:",
        "fix spelling ",
        "spell check:",
        "spell check ",
        "spellcheck:",
        "spellcheck ",
        "proofread:",
        "proofread ",
    ] {
        if low.starts_with(p) {
            return trimmed[p.len()..].trim();
        }
    }
    trimmed
}

fn collapse_repeats(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev: Option<char> = None;
    for ch in s.chars() {
        if prev != Some(ch) {
            out.push(ch);
            prev = Some(ch);
        }
    }
    out
}

fn is_qwerty_near_sub(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let diffs: Vec<usize> = (0..ab.len()).filter(|&i| ab[i] != bb[i]).collect();
    if diffs.len() != 1 {
        return false;
    }
    let i = diffs[0];
    match (qwerty_pos(ab[i]), qwerty_pos(bb[i])) {
        (Some((r1, c1)), Some((r2, c2))) => (r1 - r2).abs() <= 1 && (c1 - c2).abs() <= 1,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = SpellEngine::new();
        aiep_core::conformance::verify_engine(
            &mut engine,
            r#"{"text":"teh sworm","grammar":true}"#,
            r#"{"cmd":"fix","text":"teh sworm"}"#,
        )
        .expect("aiep-spell must conform to AIEP v0.1");
    }

    #[test]
    fn fixes_common_typos_and_preserves_acronyms() {
        let engine = SpellEngine::new();
        let res = engine.analyze(
            "i think with AIEP there's no reson we cant simplfy a sworm , like our own Grammaly ! it is posible to the the best.",
            true,
        );
        assert_eq!(
            res.corrected,
            "I think with AIEP there's no reason we can't simplify a swarm, like our own Grammarly! It is possible to the best."
        );
    }

    #[test]
    fn skips_code_identifiers_and_numbers() {
        let engine = SpellEngine::new();
        let res = engine.analyze("Use SwarmHost and snake_case_fn v0.1 with JSON.", false);
        assert!(!res.changed, "unexpected change: {}", res.corrected);
    }
}
