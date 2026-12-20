use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-dictate — AIEP v0.2 Dictation Specialist
Domain: dictate | Formats spoken dictation with punctuation ("comma", "full stop", "new paragraph"), copies to clipboard, pastes into active app, or saves to a document.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:    { "cmd":"info" }
- history: { "cmd":"history", "limit":10 }

Write:
- format:  { "cmd":"format", "text":"hello comma this is a test full stop new paragraph how are you question mark", "copy":true }
- save:    { "cmd":"save", "text":"...", "path":"~/Desktop/dictation.txt", "open":true }
- paste:   { "cmd":"paste", "text":"...", "send_cmd_v":true }
- nl:      { "cmd":"nl", "text":"dictate: hello comma world full stop" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DictateScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_true() -> bool {
    true
}

fn default_limit() -> usize {
    10
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DictateCmd {
    Info,
    History {
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Format {
        text: String,
        #[serde(default = "default_true")]
        copy: bool,
    },
    Save {
        text: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default = "default_true")]
        open: bool,
    },
    Paste {
        text: String,
        #[serde(default = "default_true")]
        send_cmd_v: bool,
    },
    Nl {
        text: String,
    },
}

pub struct DictateEngine {
    history_path: PathBuf,
    count: usize,
    last_text: Option<String>,
}

impl Default for DictateEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl DictateEngine {
    pub fn from_env() -> Self {
        let root = std::env::var("AIEP_SWARM_ROOT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm")
            });
        Self {
            history_path: root.join("data/dictations.jsonl"),
            count: 0,
            last_text: None,
        }
    }

    pub fn with_history_path(history_path: PathBuf) -> Self {
        Self {
            history_path,
            count: 0,
            last_text: None,
        }
    }

    fn log_history(&self, raw: &str, formatted: &str, mode: &str) {
        if let Some(parent) = self.history_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let row = json!({
            "ts_ms": now,
            "mode": mode,
            "raw": raw,
            "formatted": formatted,
        });
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.history_path)
        {
            let _ = writeln!(f, "{row}");
        }
    }

    fn exec_history(&self, limit: usize) -> Value {
        let Ok(raw) = fs::read_to_string(&self.history_path) else {
            return json!({ "count": 0, "items": [] });
        };
        let mut items: Vec<Value> = raw
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect();
        items.reverse();
        items.truncate(limit.clamp(1, 50));
        json!({ "count": items.len(), "items": items })
    }

    fn exec_format(&mut self, text: &str, copy: bool) -> Result<Value, EngineError> {
        let formatted = format_dictation(text);
        if formatted.is_empty() {
            return Err(EngineError::invalid("dictation text is empty"));
        }
        let copied = if copy { copy_to_clipboard(&formatted) } else { false };
        self.log_history(text, &formatted, "format");
        self.count += 1;
        self.last_text = Some(formatted.clone());
        Ok(json!({
            "corrected": formatted,
            "formatted": formatted,
            "raw": text,
            "chars": formatted.len(),
            "copied_to_clipboard": copied,
        }))
    }

    fn exec_save(
        &mut self,
        text: &str,
        path: Option<&str>,
        open: bool,
    ) -> Result<Value, EngineError> {
        let formatted = format_dictation(text);
        if formatted.is_empty() {
            return Err(EngineError::invalid("dictation text is empty"));
        }
        let dest = match path {
            Some(p) if !p.trim().is_empty() => expand_tilde(p),
            _ => {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                expand_tilde(&format!("~/Desktop/dictation_{ts}.txt"))
            }
        };
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&dest, format!("{formatted}\n"))
            .map_err(|e| EngineError::io(format!("failed to save {}: {e}", dest.display())))?;
        let copied = copy_to_clipboard(&formatted);
        let mut opened = false;
        if open {
            #[cfg(target_os = "macos")]
            {
                opened = Command::new("/usr/bin/open")
                    .arg(&dest)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            }
        }
        self.log_history(text, &formatted, "save");
        self.count += 1;
        self.last_text = Some(formatted.clone());
        Ok(json!({
            "saved": true,
            "path": dest.to_string_lossy(),
            "opened": opened,
            "corrected": formatted,
            "formatted": formatted,
            "copied_to_clipboard": copied,
        }))
    }

    fn exec_paste(&mut self, text: &str, send_cmd_v: bool) -> Result<Value, EngineError> {
        let formatted = format_dictation(text);
        if formatted.is_empty() {
            return Err(EngineError::invalid("dictation text is empty"));
        }
        let copied = copy_to_clipboard(&formatted);
        let mut pasted = false;
        #[cfg(target_os = "macos")]
        if send_cmd_v && copied {
            pasted = Command::new("/usr/bin/osascript")
                .args([
                    "-e",
                    "tell application \"System Events\" to keystroke \"v\" using command down",
                ])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
        }
        self.log_history(text, &formatted, "paste");
        self.count += 1;
        self.last_text = Some(formatted.clone());
        Ok(json!({
            "corrected": formatted,
            "formatted": formatted,
            "copied_to_clipboard": copied,
            "pasted": pasted,
        }))
    }

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low.contains("dictation history") || low == "list dictations" {
            return Ok(self.exec_history(default_limit()));
        }
        if low == "start dictation" || low == "dictate" || low == "take dictation" {
            return Ok(json!({
                "note": "Click the 🎙 button in the ⌥Space widget (or Swarm → Start Live Dictation in the menu bar) to start hands-free live dictation! Say 'stop dictation' when done.",
            }));
        }

        let body = strip_dictate_prefix(trimmed);
        if low.contains("save dictation") || low.contains("into a document") || low.contains("to a file") {
            let clean_body = body
                .replace("into a document", "")
                .replace("to a file", "")
                .trim()
                .to_string();
            return self.exec_save(&clean_body, None, true);
        }
        if low.starts_with("paste dictation") {
            return self.exec_paste(body, true);
        }
        self.exec_format(body, true)
    }
}

/// Convert raw spoken dictation into cleanly punctuated, capitalized prose.
pub fn format_dictation(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return String::new();
    }

    // Multi-word spoken punctuation replacements (case-insensitive via token scan)
    let replacements: &[(&str, &str)] = &[
        ("new paragraph", "\n\n"),
        ("next paragraph", "\n\n"),
        ("new line", "\n"),
        ("next line", "\n"),
        ("full stop", "."),
        ("question mark", "?"),
        ("exclamation mark", "!"),
        ("exclamation point", "!"),
        ("open quote", " \""),
        ("close quote", "\""),
        ("semicolon", ";"),
        ("semi colon", ";"),
        ("period", "."),
        ("comma", ","),
        ("colon", ":"),
        ("dash", " — "),
    ];

    for (spoken, punct) in replacements {
        s = replace_phrase_ci(&s, spoken, punct);
    }

    // Remove spaces before closing punctuation (e.g. "hello , world ." -> "hello, world.")
    let mut cleaned = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == ' ' && i + 1 < chars.len() && matches!(chars[i + 1], '.' | ',' | '?' | '!' | ':' | ';' | '\n') {
            i += 1;
            continue;
        }
        if ch == ' ' && cleaned.ends_with('\n') {
            i += 1;
            continue;
        }
        if ch == ' ' && cleaned.ends_with(' ') {
            i += 1;
            continue;
        }
        cleaned.push(ch);
        i += 1;
    }

    // Auto-capitalize start of text, after . ? ! or newline, and standalone "i" / "i'm" / "i've"
    let mut out = String::with_capacity(cleaned.len());
    let mut cap_next = true;
    let mut idx = 0;
    let cchars: Vec<char> = cleaned.chars().collect();
    while idx < cchars.len() {
        let ch = cchars[idx];
        // Standalone lowercase "i"
        if ch == 'i' {
            let prev_ok = idx == 0 || !cchars[idx - 1].is_alphanumeric();
            let next_ok = idx + 1 == cchars.len()
                || !cchars[idx + 1].is_alphanumeric()
                || (cchars[idx + 1] == '\'' && idx + 2 < cchars.len());
            if prev_ok && next_ok {
                out.push('I');
                cap_next = false;
                idx += 1;
                continue;
            }
        }
        if cap_next && ch.is_alphabetic() {
            for uc in ch.to_uppercase() {
                out.push(uc);
            }
            cap_next = false;
        } else {
            out.push(ch);
            if matches!(ch, '.' | '?' | '!' | '\n') {
                cap_next = true;
            }
        }
        idx += 1;
    }

    out.trim().to_string()
}

fn replace_phrase_ci(input: &str, phrase: &str, replacement: &str) -> String {
    let low = input.to_ascii_lowercase();
    let p_len = phrase.len();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let bytes = input.as_bytes();
    while i < input.len() {
        if i + p_len <= input.len() && &low[i..i + p_len] == phrase {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let after_ok = i + p_len == input.len() || !bytes[i + p_len].is_ascii_alphanumeric();
            if before_ok && after_ok {
                out.push_str(replacement);
                i += p_len;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_dictate_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    for p in [
        "dictate:",
        "dictate ",
        "save dictation:",
        "save dictation ",
        "paste dictation:",
        "paste dictation ",
        "format dictation:",
        "format dictation ",
    ] {
        if low.starts_with(p) {
            return trimmed[p.len()..].trim();
        }
    }
    trimmed
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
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

impl AiEngine for DictateEngine {
    type Scene = DictateScene;
    type Command = DictateCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-dictate",
            env!("CARGO_PKG_VERSION"),
            "dictate",
            "Dictation Specialist: spoken punctuation formatting, clipboard/paste output & document saving",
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

    fn exec_command(&mut self, command: Self::Command) -> Result<Value, EngineError> {
        match command {
            DictateCmd::Info => Ok(json!({
                "engine": "aiep-dictate",
                "dictations_processed": self.count,
                "history_path": self.history_path.to_string_lossy(),
            })),
            DictateCmd::History { limit } => Ok(self.exec_history(limit)),
            DictateCmd::Format { text, copy } => self.exec_format(&text, copy),
            DictateCmd::Save { text, path, open } => self.exec_save(&text, path.as_deref(), open),
            DictateCmd::Paste { text, send_cmd_v } => self.exec_paste(&text, send_cmd_v),
            DictateCmd::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "dictate".to_string(),
            summary: json!({
                "dictations_processed": self.count,
                "last_text": self.last_text,
            }),
            nodes: vec![NodeReport {
                id: "dictate".to_string(),
                kind: "scribe".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "count": self.count }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = self.last_text.clone().unwrap_or_default();
        fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len() }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let tmp = std::env::temp_dir().join("aiep_dictate_test_conf.jsonl");
        let _ = fs::remove_file(&tmp);
        let mut eng = DictateEngine::with_history_path(tmp.clone());
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-dictate must conform to AIEP v0.2");
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn formats_spoken_punctuation_and_capitalization() {
        let raw = "hello comma i think this works really well full stop new paragraph how are you question mark";
        let got = format_dictation(raw);
        assert_eq!(got, "Hello, I think this works really well.\n\nHow are you?");
    }
}
