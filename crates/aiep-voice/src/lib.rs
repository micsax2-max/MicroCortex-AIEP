use std::fs;
use std::path::PathBuf;
use std::process::Command;

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-voice — AIEP v0.2 Voice / Ear Specialist
Domain: voice | Local hands-free wake-word configuration, speech-to-swarm helpers, and local text-to-speech via macOS `say`.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:       { "cmd":"info" }
- status:     { "cmd":"status" }
- voices:     { "cmd":"voices" }

Write:
- speak:      { "cmd":"speak", "text":"Hello from the colony", "voice":"Samantha", "rate":190, "dry_run":false }
- stop:       { "cmd":"stop" }
- configure:  { "cmd":"configure", "wake_word":"hey swarm", "speak_replies":true, "voice":"Samantha" }
- strip_wake: { "cmd":"strip_wake", "transcript":"Hey Swarm open Safari" }
- nl:         { "cmd":"nl", "text":"say hello colony" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct VoiceScene {
    #[serde(default)]
    pub dry: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct VoiceConfig {
    pub wake_word: String,
    pub alt_wake_words: Vec<String>,
    pub voice: String,
    pub rate: u32,
    pub speak_replies: bool,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            wake_word: "hey swarm".to_string(),
            alt_wake_words: vec!["hey colony".to_string(), "ok swarm".to_string()],
            voice: "Samantha".to_string(),
            rate: 195,
            speak_replies: true,
        }
    }
}

fn default_max_chars() -> usize {
    4000
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum VoiceCmd {
    Info,
    Status,
    Voices,
    Speak {
        text: String,
        #[serde(default)]
        voice: Option<String>,
        #[serde(default)]
        rate: Option<u32>,
        #[serde(default)]
        dry_run: bool,
    },
    ReadFile {
        path: String,
        #[serde(default = "default_max_chars")]
        max_chars: usize,
        #[serde(default)]
        voice: Option<String>,
        #[serde(default)]
        rate: Option<u32>,
        #[serde(default)]
        dry_run: bool,
    },
    ReadClipboard {
        #[serde(default = "default_max_chars")]
        max_chars: usize,
        #[serde(default)]
        voice: Option<String>,
        #[serde(default)]
        rate: Option<u32>,
        #[serde(default)]
        dry_run: bool,
    },
    Narrate {
        phase: String,
        message: String,
        #[serde(default)]
        dry_run: bool,
    },
    Stop,
    Configure {
        #[serde(default)]
        wake_word: Option<String>,
        #[serde(default)]
        voice: Option<String>,
        #[serde(default)]
        rate: Option<u32>,
        #[serde(default)]
        speak_replies: Option<bool>,
    },
    StripWake {
        transcript: String,
    },
    Nl {
        text: String,
        #[serde(default)]
        dry_run: bool,
    },
}

pub struct VoiceEngine {
    config_path: PathBuf,
    config: VoiceConfig,
    spoken_count: usize,
    last_spoken: Option<String>,
}

impl Default for VoiceEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl VoiceEngine {
    pub fn from_env() -> Self {
        let config_path = std::env::var("AIEP_VOICE_CONFIG")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join(".config/aiep-swarm/voice.json"))
                    .unwrap_or_else(|_| PathBuf::from("voice.json"))
            });

        let config = fs::read_to_string(&config_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<VoiceConfig>(&raw).ok())
            .unwrap_or_default();

        Self {
            config_path,
            config,
            spoken_count: 0,
            last_spoken: None,
        }
    }

    pub fn with_config_path(config_path: PathBuf) -> Self {
        let config = fs::read_to_string(&config_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<VoiceConfig>(&raw).ok())
            .unwrap_or_default();
        Self {
            config_path,
            config,
            spoken_count: 0,
            last_spoken: None,
        }
    }

    fn save_config(&self) -> Result<(), EngineError> {
        if let Some(parent) = self.config_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| EngineError::io(format!("create config dir: {e}")))?;
            }
        }
        let body = serde_json::to_string_pretty(&self.config)
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(&self.config_path, body)
            .map_err(|e| EngineError::io(format!("write voice config: {e}")))
    }

    pub fn strip_wake_word(&self, transcript: &str) -> (bool, String) {
        let trimmed = transcript.trim();
        let low = trimmed.to_ascii_lowercase();
        let mut candidates = vec![self.config.wake_word.to_ascii_lowercase()];
        for alt in &self.config.alt_wake_words {
            candidates.push(alt.to_ascii_lowercase());
        }
        for wake in candidates {
            if wake.is_empty() {
                continue;
            }
            if let Some(idx) = low.find(&wake) {
                let after = trimmed[idx + wake.len()..]
                    .trim_start_matches(|c: char| matches!(c, ' ' | ',' | ':' | '.' | '!' | '?'))
                    .trim();
                return (true, after.to_string());
            }
        }
        (false, trimmed.to_string())
    }

    fn exec_speak(
        &mut self,
        text: &str,
        voice: Option<&str>,
        rate: Option<u32>,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        let clean = text.trim();
        if clean.is_empty() {
            return Err(EngineError::invalid("`text` must not be empty"));
        }
        let v = voice.unwrap_or(&self.config.voice).to_string();
        let r = rate.unwrap_or(self.config.rate).clamp(80, 400);

        if !dry_run {
            #[cfg(target_os = "macos")]
            {
                let status = Command::new("/usr/bin/say")
                    .args(["-v", &v, "-r", &r.to_string(), clean])
                    .spawn()
                    .map_err(|e| EngineError::io(format!("failed to launch /usr/bin/say: {e}")))?;
                let _ = status;
            }
        }

        self.spoken_count += 1;
        self.last_spoken = Some(clean.to_string());
        Ok(json!({
            "spoken": !dry_run,
            "dry_run": dry_run,
            "voice": v,
            "rate": r,
            "text": clean,
        }))
    }

    fn exec_voices(&self) -> Result<Value, EngineError> {
        #[cfg(target_os = "macos")]
        {
            let out = Command::new("/usr/bin/say")
                .args(["-v", "?"])
                .output()
                .map_err(|e| EngineError::io(format!("failed to list voices: {e}")))?;
            let stdout = String::from_utf8_lossy(&out.stdout);
            let mut voices = Vec::new();
            for line in stdout.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(name) = trimmed.split_whitespace().next() {
                    voices.push(name.to_string());
                }
            }
            Ok(json!({
                "count": voices.len(),
                "current_voice": self.config.voice,
                "voices": voices.into_iter().take(40).collect::<Vec<_>>(),
            }))
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(json!({ "count": 0, "voices": [] }))
        }
    }

    fn exec_read_file(
        &mut self,
        raw_path: &str,
        max_chars: usize,
        voice: Option<&str>,
        rate: Option<u32>,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        let path = expand_tilde(raw_path);
        if !path.is_file() {
            return Err(EngineError::not_found(format!(
                "document not found: {}",
                path.display()
            )));
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        // Use macOS `textutil` for rich formats (.rtf, .rtfd, .docx, .doc, .html, .odt),
        // or direct UTF-8 read for plain text / markdown / code / json.
        let raw_text = if matches!(ext.as_str(), "rtf" | "rtfd" | "docx" | "doc" | "html" | "htm" | "odt") {
            let out = Command::new("/usr/bin/textutil")
                .args(["-convert", "txt", "-stdout"])
                .arg(&path)
                .output()
                .map_err(|e| EngineError::io(format!("textutil failed: {e}")))?;
            if !out.status.success() {
                return Err(EngineError::io(format!(
                    "textutil could not read {}",
                    path.display()
                )));
            }
            String::from_utf8_lossy(&out.stdout).to_string()
        } else {
            fs::read_to_string(&path)
                .map_err(|e| EngineError::io(format!("failed to read {}: {e}", path.display())))?
        };

        // Strip basic markdown punctuation so speech sounds natural.
        let cleaned = clean_for_speech(&raw_text, max_chars.clamp(100, 20_000));
        if cleaned.is_empty() {
            return Err(EngineError::invalid("document contains no readable text"));
        }

        let mut resp = self.exec_speak(&cleaned, voice, rate, dry_run)?;
        resp["source_file"] = json!(path.to_string_lossy());
        resp["chars_read"] = json!(cleaned.len());
        Ok(resp)
    }

    fn exec_read_clipboard(
        &mut self,
        max_chars: usize,
        voice: Option<&str>,
        rate: Option<u32>,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        let out = Command::new("/usr/bin/pbpaste")
            .output()
            .map_err(|e| EngineError::io(format!("pbpaste failed: {e}")))?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let cleaned = clean_for_speech(&text, max_chars.clamp(100, 20_000));
        if cleaned.is_empty() {
            return Err(EngineError::invalid("clipboard is empty"));
        }
        let mut resp = self.exec_speak(&cleaned, voice, rate, dry_run)?;
        resp["source"] = json!("clipboard");
        resp["chars_read"] = json!(cleaned.len());
        Ok(resp)
    }

    fn exec_narrate(
        &mut self,
        phase: &str,
        message: &str,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        let spoken = match phase.trim().to_ascii_lowercase().as_str() {
            "start" | "started" | "running" => format!("On it. {}", message.trim()),
            "done" | "ok" | "success" => format!("Done. {}", message.trim()),
            "confirm" | "needs_confirm" => format!("Confirmation needed. {}", message.trim()),
            "error" | "failed" => format!("Sorry, there was an error. {}", message.trim()),
            _ => message.trim().to_string(),
        };
        self.exec_speak(&spoken, None, None, dry_run)
    }

    fn exec_nl(&mut self, text: &str, dry_run: bool) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low.contains("read clipboard") || low.contains("read my clipboard") || low.contains("read what i copied") {
            return self.exec_read_clipboard(default_max_chars(), None, None, dry_run);
        }
        if low.contains("list voices") || low.contains("available voices") || low == "voices" {
            return self.exec_voices();
        }
        if low.contains("stop speaking") || low.contains("be quiet") || low.contains("shut up") {
            if !dry_run {
                let _ = Command::new("/usr/bin/killall").arg("say").status();
            }
            return Ok(json!({ "stopped": true }));
        }
        // Read document / file aloud when a path token is present
        if (low.starts_with("read ") || low.starts_with("speak "))
            && (trimmed.contains('/') || trimmed.contains("~/"))
        {
            if let Some(tok) = trimmed
                .split_whitespace()
                .find(|t| t.starts_with("~/") || t.starts_with('/'))
            {
                let clean = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';'));
                return self.exec_read_file(clean, default_max_chars(), None, None, dry_run);
            }
        }
        if low.contains("status") || low == "voice" {
            return Ok(json!({
                "config": self.config,
                "config_path": self.config_path.to_string_lossy(),
                "spoken_count": self.spoken_count,
                "tip": "Toggle 'Voice Listen (Hey Swarm)' in the Swarm menu bar or press the mic button in ⌥Space HUD for hands-free on-device wake-word listening."
            }));
        }
        if let Some(idx) = low.find("wake word to ") {
            let ww = trimmed[idx + 13..]
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | '!'))
                .to_ascii_lowercase();
            if !ww.is_empty() {
                self.config.wake_word = ww.clone();
                self.save_config()?;
                return Ok(json!({ "updated": true, "wake_word": ww, "config": self.config }));
            }
        }
        if let Some(idx) = low.find("voice to ") {
            let v = trimmed[idx + 9..]
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | '!'))
                .to_string();
            if !v.is_empty() {
                self.config.voice = v.clone();
                self.save_config()?;
                return Ok(json!({ "updated": true, "voice": v, "config": self.config }));
            }
        }
        for pref in ["say aloud ", "say ", "speak ", "read aloud ", "announce "] {
            if low.starts_with(pref) {
                let msg = trimmed[pref.len()..].trim();
                if !msg.is_empty() {
                    return self.exec_speak(msg, None, None, dry_run);
                }
            }
        }

        self.exec_speak(trimmed, None, None, dry_run)
    }
}

impl AiEngine for VoiceEngine {
    type Scene = VoiceScene;
    type Command = VoiceCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-voice",
            env!("CARGO_PKG_VERSION"),
            "voice",
            "Voice / Ear Specialist: local wake-word settings, on-device speech-to-swarm, and macOS TTS (say)",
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
            VoiceCmd::Info => Ok(json!({
                "engine": "aiep-voice",
                "config": self.config,
                "config_path": self.config_path.to_string_lossy(),
                "spoken_count": self.spoken_count,
            })),
            VoiceCmd::Status => Ok(json!({
                "config": self.config,
                "config_path": self.config_path.to_string_lossy(),
                "spoken_count": self.spoken_count,
                "last_spoken": self.last_spoken,
            })),
            VoiceCmd::Voices => self.exec_voices(),
            VoiceCmd::Speak {
                text,
                voice,
                rate,
                dry_run,
            } => self.exec_speak(&text, voice.as_deref(), rate, dry_run),
            VoiceCmd::ReadFile {
                path,
                max_chars,
                voice,
                rate,
                dry_run,
            } => self.exec_read_file(&path, max_chars, voice.as_deref(), rate, dry_run),
            VoiceCmd::ReadClipboard {
                max_chars,
                voice,
                rate,
                dry_run,
            } => self.exec_read_clipboard(max_chars, voice.as_deref(), rate, dry_run),
            VoiceCmd::Narrate {
                phase,
                message,
                dry_run,
            } => self.exec_narrate(&phase, &message, dry_run),
            VoiceCmd::Stop => {
                let _ = Command::new("/usr/bin/killall").arg("say").status();
                Ok(json!({ "stopped": true }))
            }
            VoiceCmd::Configure {
                wake_word,
                voice,
                rate,
                speak_replies,
            } => {
                if let Some(w) = wake_word {
                    if !w.trim().is_empty() {
                        self.config.wake_word = w.trim().to_ascii_lowercase();
                    }
                }
                if let Some(v) = voice {
                    if !v.trim().is_empty() {
                        self.config.voice = v.trim().to_string();
                    }
                }
                if let Some(r) = rate {
                    self.config.rate = r.clamp(80, 400);
                }
                if let Some(sr) = speak_replies {
                    self.config.speak_replies = sr;
                }
                self.save_config()?;
                Ok(json!({
                    "updated": true,
                    "config": self.config,
                    "config_path": self.config_path.to_string_lossy(),
                }))
            }
            VoiceCmd::StripWake { transcript } => {
                let (matched, command) = self.strip_wake_word(&transcript);
                Ok(json!({
                    "matched": matched,
                    "wake_word": self.config.wake_word,
                    "command": command,
                }))
            }
            VoiceCmd::Nl { text, dry_run } => self.exec_nl(&text, dry_run),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "voice".to_string(),
            summary: json!({
                "wake_word": self.config.wake_word,
                "voice": self.config.voice,
                "spoken_count": self.spoken_count,
            }),
            nodes: vec![NodeReport {
                id: "voice".to_string(),
                kind: "ear".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "spoken_count": self.spoken_count }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&self.config)
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len() }),
        })
    }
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

fn clean_for_speech(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars));
    let mut last_ws = false;
    for ch in raw.chars() {
        if out.len() >= max_chars {
            break;
        }
        let mapped = match ch {
            '#' | '*' | '`' | '_' | '|' => ' ',
            '\n' | '\r' | '\t' => ' ',
            other => other,
        };
        if mapped.is_whitespace() {
            if !last_ws && !out.is_empty() {
                out.push(' ');
                last_ws = true;
            }
        } else {
            out.push(mapped);
            last_ws = false;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let tmp = std::env::temp_dir().join("aiep_voice_test_conf.json");
        let _ = fs::remove_file(&tmp);
        let mut eng = VoiceEngine::with_config_path(tmp.clone());
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-voice must conform to AIEP v0.2");
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn strips_wake_word_and_persists_config() {
        let tmp = std::env::temp_dir().join("aiep_voice_test_wake.json");
        let _ = fs::remove_file(&tmp);
        let mut eng = VoiceEngine::with_config_path(tmp.clone());
        let (matched, cmd) = eng.strip_wake_word("Hey Swarm, dream status");
        assert!(matched);
        assert_eq!(cmd, "dream status");

        eng.exec_command(VoiceCmd::Configure {
            wake_word: Some("hey colony".to_string()),
            voice: Some("Daniel".to_string()),
            rate: Some(200),
            speak_replies: Some(true),
        })
        .unwrap();
        let reloaded = VoiceEngine::with_config_path(tmp.clone());
        assert_eq!(reloaded.config.wake_word, "hey colony");
        assert_eq!(reloaded.config.voice, "Daniel");
        let _ = fs::remove_file(&tmp);
    }
}
