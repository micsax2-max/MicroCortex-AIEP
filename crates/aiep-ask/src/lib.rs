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

const SCHEMA: &str = r#"# aiep-ask — AIEP v0.2 Messenger AI (Frontier AI Escalation)
Domain: ask | Delegates hard questions to bigger AIs via API (Gemini/OpenAI/Anthropic/Ollama) or Web/App UIs.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:      { "cmd":"info" }
- providers: { "cmd":"providers" }

Write (queries API or opens Web/Desktop AI app, stores answers in memory):
- ask:       { "cmd":"ask", "prompt":"Explain quantum entanglement", "provider":"auto|gemini|chatgpt|claude|perplexity|ollama", "mode":"auto|api|web|app", "open":true }
- ask_web:   { "cmd":"ask_web", "prompt":"...", "provider":"gemini|chatgpt|claude|perplexity", "open":true }
- ask_app:   { "cmd":"ask_app", "prompt":"...", "app":"ChatGPT|Claude|Antigravity" }
- nl:        { "cmd":"nl", "text":"ask gemini how to optimize rust compiles" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AskScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_auto() -> String {
    "auto".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum AskCommand {
    Info,
    Providers,
    Ask {
        prompt: String,
        #[serde(default = "default_auto")]
        provider: String,
        #[serde(default = "default_auto")]
        mode: String,
        #[serde(default = "default_true")]
        open: bool,
    },
    AskWeb {
        prompt: String,
        #[serde(default = "default_auto")]
        provider: String,
        #[serde(default = "default_true")]
        open: bool,
    },
    AskApp {
        prompt: String,
        app: String,
    },
    Nl {
        text: String,
    },
}

pub struct AskEngine {
    mem_path: PathBuf,
    last_exchange: Option<Value>,
    count: usize,
}

impl Default for AskEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl AskEngine {
    pub fn from_env() -> Self {
        let mem_path = std::env::var("AIEP_MEM_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join(".config/aiep-swarm/memory.jsonl"))
                    .unwrap_or_else(|_| PathBuf::from("memory.jsonl"))
            });
        Self {
            mem_path,
            last_exchange: None,
            count: 0,
        }
    }

    fn exec_providers(&self) -> Value {
        json!({
            "api_keys_detected": {
                "gemini": std::env::var("GEMINI_API_KEY").is_ok(),
                "openai": std::env::var("OPENAI_API_KEY").is_ok(),
                "anthropic": std::env::var("ANTHROPIC_API_KEY").is_ok(),
                "ollama_url": std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string()),
            },
            "web_providers": ["gemini", "chatgpt", "claude", "perplexity"],
        })
    }

    fn exec_ask(
        &mut self,
        prompt: &str,
        provider: &str,
        mode: &str,
        open: bool,
    ) -> Result<Value, EngineError> {
        let q = prompt.trim();
        if q.is_empty() {
            return Err(EngineError::invalid("`prompt` must not be empty"));
        }

        let prov = provider.trim().to_ascii_lowercase();
        let m = mode.trim().to_ascii_lowercase();

        if m == "web" {
            return self.exec_ask_web(q, &prov, open);
        }

        // Try API first if mode is "api" or "auto".
        let api_attempt = match prov.as_str() {
            "gemini" => call_gemini_api(q),
            "openai" | "chatgpt" => call_openai_api(q),
            "anthropic" | "claude" => call_anthropic_api(q),
            "ollama" => call_ollama_api(q),
            _ => call_gemini_api(q)
                .or_else(|_| call_openai_api(q))
                .or_else(|_| call_anthropic_api(q))
                .or_else(|_| call_ollama_api(q)),
        };

        match api_attempt {
            Ok((used_prov, model, answer)) => {
                let saved = self.store_answer_memory(q, &used_prov, &answer).is_ok();
                let _ = set_clipboard(&answer);
                let res = json!({
                    "mode": "api",
                    "provider": used_prov,
                    "model": model,
                    "prompt": q,
                    "answer": answer,
                    "saved_to_memory": saved,
                    "clipboard_ready": true,
                });
                self.last_exchange = Some(res.clone());
                self.count += 1;
                Ok(res)
            }
            Err(api_err) if m == "api" => Err(api_err),
            Err(_) => {
                // Graceful fallback: no API key/Ollama available -> open the frontier Web AI!
                let web_prov = if matches!(prov.as_str(), "gemini" | "chatgpt" | "claude" | "perplexity") {
                    prov.as_str()
                } else {
                    "gemini"
                };
                self.exec_ask_web(q, web_prov, open)
            }
        }
    }

    fn exec_ask_web(&mut self, prompt: &str, provider: &str, open: bool) -> Result<Value, EngineError> {
        let prov = match provider.trim().to_ascii_lowercase().as_str() {
            "chatgpt" | "openai" => "chatgpt",
            "claude" | "anthropic" => "claude",
            "perplexity" => "perplexity",
            _ => "gemini",
        };
        let url = build_ai_web_url(prov, prompt);
        let _ = set_clipboard(prompt);
        let mut opened = false;
        if open {
            open_url(&url)?;
            opened = true;
        }
        let note = if prov == "gemini" {
            "Opened Gemini in your browser and copied your prompt to the clipboard (press Cmd+V and Enter)."
        } else {
            "Opened frontier AI in your browser with your prompt pre-filled (and copied to clipboard)."
        };
        let res = json!({
            "mode": "web",
            "provider": prov,
            "prompt": prompt,
            "url": url,
            "opened": opened,
            "clipboard_ready": true,
            "note": note,
        });
        self.last_exchange = Some(res.clone());
        self.count += 1;
        Ok(res)
    }

    fn exec_ask_app(&mut self, prompt: &str, app: &str) -> Result<Value, EngineError> {
        let _ = set_clipboard(prompt);
        #[cfg(target_os = "macos")]
        {
            let status = Command::new("/usr/bin/open")
                .args(["-a", app.trim()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .status()
                .map_err(|e| EngineError::io(format!("failed to open app '{app}': {e}")))?;
            if !status.success() {
                return Err(EngineError::not_found(format!("app '{app}' not found or failed to launch")));
            }
        }
        let res = json!({
            "mode": "app",
            "app": app,
            "prompt": prompt,
            "clipboard_ready": true,
            "note": format!("Activated '{app}' with your prompt on the clipboard (press Cmd+V)."),
        });
        self.last_exchange = Some(res.clone());
        self.count += 1;
        Ok(res)
    }

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        let provider = if low.contains("chatgpt") || low.contains("openai") {
            "chatgpt"
        } else if low.contains("claude") || low.contains("anthropic") {
            "claude"
        } else if low.contains("perplexity") {
            "perplexity"
        } else if low.contains("ollama") {
            "ollama"
        } else if low.contains("gemini") {
            "gemini"
        } else {
            "auto"
        };

        let mode = if low.contains(" on web") || low.contains(" in browser") || low.contains(" web") {
            "web"
        } else {
            "auto"
        };

        let prompt = strip_ask_filler(trimmed);
        self.exec_ask(&prompt, provider, mode, true)
    }

    fn store_answer_memory(&self, prompt: &str, provider: &str, answer: &str) -> Result<(), String> {
        if let Some(parent) = self.mem_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let slug: String = prompt
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .take(40)
            .collect();
        let entry = json!({
            "id": format!("bc_ask_{now}"),
            "key": format!("ask.answer.{}", slug.trim_matches('_')),
            "value": { "prompt": prompt, "provider": provider, "answer": answer },
            "tags": ["ask", "frontier_ai", provider],
            "source": "aiep-ask",
            "strength": 1.5,
            "hits": 1,
            "created_ms": now,
            "updated_ms": now,
            "pinned": false,
        });
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.mem_path)
            .map_err(|e| e.to_string())?;
        writeln!(f, "{entry}").map_err(|e| e.to_string())
    }
}

impl AiEngine for AskEngine {
    type Scene = AskScene;
    type Command = AskCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-ask",
            env!("CARGO_PKG_VERSION"),
            "ask",
            "Messenger AI: escalates hard questions to frontier AIs via API or Web/App UIs",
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

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            AskCommand::Info => Ok(json!({
                "os": std::env::consts::OS,
                "questions_asked": self.count,
                "providers": self.exec_providers(),
            })),
            AskCommand::Providers => Ok(self.exec_providers()),
            AskCommand::Ask {
                prompt,
                provider,
                mode,
                open,
            } => self.exec_ask(&prompt, &provider, &mode, open),
            AskCommand::AskWeb {
                prompt,
                provider,
                open,
            } => self.exec_ask_web(&prompt, &provider, open),
            AskCommand::AskApp { prompt, app } => self.exec_ask_app(&prompt, &app),
            AskCommand::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = self
            .last_exchange
            .iter()
            .map(|e| NodeReport {
                id: "last_exchange".to_string(),
                kind: "exchange".to_string(),
                visible: true,
                bounds: None,
                metrics: e.clone(),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "ask".to_string(),
            summary: json!({ "questions_asked": self.count }),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let encoded = serde_json::to_string_pretty(&self.last_exchange)
            .map_err(|e| EngineError::render(e.to_string()))?;
        fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({}),
        })
    }
}

// ---------------- API Backends (pure curl, zero extra crates) ----------------

fn curl_post_json(url: &str, headers: &[(&str, String)], body: &Value) -> Result<Value, EngineError> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "25", "-X", "POST", "-H", "Content-Type: application/json"]);
    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{k}: {v}"));
    }
    cmd.arg("-d").arg(body.to_string()).arg(url);
    let out = cmd
        .output()
        .map_err(|e| EngineError::io(format!("curl failed: {e}")))?;
    if !out.status.success() {
        return Err(EngineError::io(format!(
            "HTTP request failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    serde_json::from_slice(&out.stdout)
        .map_err(|e| EngineError::parse(format!("invalid API JSON: {e}")))
}

fn call_gemini_api(prompt: &str) -> Result<(String, String, String), EngineError> {
    let key = std::env::var("GEMINI_API_KEY")
        .map_err(|_| EngineError::invalid("GEMINI_API_KEY not set"))?;
    let model = std::env::var("AIEP_GEMINI_MODEL").unwrap_or_else(|_| "gemini-2.5-flash".to_string());
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent?key={key}"
    );
    let body = json!({ "contents": [{ "parts": [{ "text": prompt }] }] });
    let resp = curl_post_json(&url, &[], &body)?;
    let answer = resp
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::render(format!("unexpected Gemini response: {resp}")))?;
    Ok(("gemini".into(), model, answer.trim().to_string()))
}

fn call_openai_api(prompt: &str) -> Result<(String, String, String), EngineError> {
    let key = std::env::var("OPENAI_API_KEY")
        .map_err(|_| EngineError::invalid("OPENAI_API_KEY not set"))?;
    let model = std::env::var("AIEP_OPENAI_MODEL").unwrap_or_else(|_| "gpt-4o-mini".to_string());
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": prompt }]
    });
    let resp = curl_post_json(
        "https://api.openai.com/v1/chat/completions",
        &[("Authorization", format!("Bearer {key}"))],
        &body,
    )?;
    let answer = resp
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::render(format!("unexpected OpenAI response: {resp}")))?;
    Ok(("openai".into(), model, answer.trim().to_string()))
}

fn call_anthropic_api(prompt: &str) -> Result<(String, String, String), EngineError> {
    let key = std::env::var("ANTHROPIC_API_KEY")
        .map_err(|_| EngineError::invalid("ANTHROPIC_API_KEY not set"))?;
    let model = std::env::var("AIEP_ANTHROPIC_MODEL")
        .unwrap_or_else(|_| "claude-3-5-haiku-latest".to_string());
    let body = json!({
        "model": model,
        "max_tokens": 1024,
        "messages": [{ "role": "user", "content": prompt }]
    });
    let resp = curl_post_json(
        "https://api.anthropic.com/v1/messages",
        &[
            ("x-api-key", key),
            ("anthropic-version", "2023-06-01".to_string()),
        ],
        &body,
    )?;
    let answer = resp
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::render(format!("unexpected Anthropic response: {resp}")))?;
    Ok(("anthropic".into(), model, answer.trim().to_string()))
}

fn call_ollama_api(prompt: &str) -> Result<(String, String, String), EngineError> {
    let host = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
    let model = std::env::var("AIEP_OLLAMA_MODEL").unwrap_or_else(|_| "llama3.2".to_string());
    let url = format!("{}/api/generate", host.trim_end_matches('/'));
    let body = json!({ "model": model, "prompt": prompt, "stream": false });
    let resp = curl_post_json(&url, &[], &body)?;
    let answer = resp
        .get("response")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::render(format!("unexpected Ollama response: {resp}")))?;
    Ok(("ollama".into(), model, answer.trim().to_string()))
}

pub fn build_ai_web_url(provider: &str, prompt: &str) -> String {
    let enc = url_encode(prompt);
    match provider {
        "chatgpt" => format!("https://chatgpt.com/?q={enc}"),
        "claude" => format!("https://claude.ai/new?q={enc}"),
        "perplexity" => format!("https://www.perplexity.ai/search?q={enc}"),
        _ => "https://gemini.google.com/app".to_string(),
    }
}

pub fn strip_ask_filler(raw: &str) -> String {
    let mut cur = raw.trim().to_string();
    for p in [
        "ask a bigger ai ",
        "ask bigger ai ",
        "ask perplexity ",
        "ask chatgpt ",
        "ask openai ",
        "ask claude ",
        "ask gemini ",
        "ask ollama ",
        "ask ai ",
        "ask ",
    ] {
        if cur.to_ascii_lowercase().starts_with(p) {
            cur = cur[p.len()..].trim().to_string();
            break;
        }
    }
    for s in [" on web", " in browser"] {
        if cur.to_ascii_lowercase().ends_with(s) {
            cur = cur[..cur.len() - s.len()].trim().to_string();
            break;
        }
    }
    cur.trim_matches(|c: char| matches!(c, '"' | '\'')).to_string()
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn open_url(url: &str) -> Result<(), EngineError> {
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/bin/open").arg(url).status();
    #[cfg(target_os = "linux")]
    let status = Command::new("xdg-open").arg(url).status();
    #[cfg(target_os = "windows")]
    let status = Command::new("cmd").args(["/C", "start", "", url]).status();

    let status = status.map_err(|e| EngineError::io(format!("failed to open browser: {e}")))?;
    if !status.success() {
        return Err(EngineError::io(format!("browser open exited with {status}")));
    }
    Ok(())
}

fn set_clipboard(text: &str) -> Result<(), EngineError> {
    #[cfg(target_os = "macos")]
    let bin = "pbcopy";
    #[cfg(not(target_os = "macos"))]
    let bin = "wl-copy";

    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| EngineError::io(format!("spawn {bin}: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let _ = child.wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = AskEngine::from_env();
        aiep_core::conformance::verify_engine(&mut engine, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-ask must conform to AIEP v0.2");
    }

    #[test]
    fn builds_web_urls_and_strips_filler() {
        assert_eq!(
            build_ai_web_url("chatgpt", "explain rust"),
            "https://chatgpt.com/?q=explain%20rust"
        );
        assert_eq!(
            build_ai_web_url("claude", "explain rust"),
            "https://claude.ai/new?q=explain%20rust"
        );
        assert_eq!(strip_ask_filler("Ask Gemini how quantum tunneling works"), "how quantum tunneling works");
    }
}
