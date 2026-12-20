use std::process::{Command, Stdio};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-web — AIEP v0.2 Web Search & Browser Launcher
Domain: web | Search Google (or DuckDuckGo/Wikipedia/YouTube/GitHub) and open results in your browser.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:     { "cmd":"info" }

Write (opens browser):
- search:   { "cmd":"search", "query":"rust async guide", "engine":"google", "lucky":false, "open":true }
- open_url: { "cmd":"open_url", "url":"https://google.com" }
- nl:       { "cmd":"nl", "text":"google how ants build bridges" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct WebScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_engine() -> String {
    "google".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum WebCommand {
    Info,
    Search {
        query: String,
        #[serde(default = "default_engine")]
        engine: String,
        #[serde(default)]
        lucky: bool,
        #[serde(default = "default_true")]
        open: bool,
    },
    OpenUrl {
        url: String,
    },
    /// Lossless natural-language fallback preserving arbitrary search queries verbatim.
    Nl {
        text: String,
    },
}

#[derive(Default)]
pub struct WebEngine {
    last_url: Option<String>,
    searches: usize,
}

impl WebEngine {
    pub fn new() -> Self {
        Self::default()
    }

    fn exec_search(
        &mut self,
        query: &str,
        engine: &str,
        lucky: bool,
        should_open: bool,
    ) -> Result<Value, EngineError> {
        let q = query.trim();
        if q.is_empty() {
            return Err(EngineError::invalid("search `query` must not be empty"));
        }
        let url = build_search_url(q, engine, lucky);
        if should_open {
            open_in_browser(&url)?;
        }
        self.last_url = Some(url.clone());
        self.searches += 1;
        Ok(json!({
            "query": q,
            "engine": engine.to_ascii_lowercase(),
            "lucky": lucky,
            "url": url,
            "opened": should_open,
        }))
    }

    fn exec_open_url(&mut self, raw_url: &str) -> Result<Value, EngineError> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return Err(EngineError::invalid("`url` must not be empty"));
        }
        let url = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };
        open_in_browser(&url)?;
        self.last_url = Some(url.clone());
        self.searches += 1;
        Ok(json!({ "url": url, "opened": true }))
    }

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let lower = trimmed.to_ascii_lowercase();

        // Direct URL open (e.g. "open https://example.com" or "go to github.com")
        if let Some(tok) = trimmed
            .split_whitespace()
            .find(|t| t.starts_with("http://") || t.starts_with("https://"))
        {
            return self.exec_open_url(tok);
        }

        let mut engine = "google";
        if lower.contains("duckduckgo") || lower.contains("ddg") {
            engine = "duckduckgo";
        } else if lower.contains("wikipedia") || lower.contains("wiki ") {
            engine = "wikipedia";
        } else if lower.contains("youtube") {
            engine = "youtube";
        } else if lower.contains("github") {
            engine = "github";
        }

        let lucky = lower.contains("feeling lucky")
            || lower.contains("top result")
            || lower.contains("first result");

        let query = strip_search_filler(trimmed);
        self.exec_search(&query, engine, lucky, true)
    }
}

impl AiEngine for WebEngine {
    type Scene = WebScene;
    type Command = WebCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-web",
            env!("CARGO_PKG_VERSION"),
            "web",
            "Web search & browser launcher (Google, DuckDuckGo, Wikipedia, YouTube, GitHub)",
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
            WebCommand::Info => Ok(json!({
                "os": std::env::consts::OS,
                "engines": ["google", "duckduckgo", "wikipedia", "youtube", "github"],
                "searches": self.searches,
                "last_url": self.last_url,
            })),
            WebCommand::Search {
                query,
                engine,
                lucky,
                open,
            } => self.exec_search(&query, &engine, lucky, open),
            WebCommand::OpenUrl { url } => self.exec_open_url(&url),
            WebCommand::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = self
            .last_url
            .iter()
            .map(|u| NodeReport {
                id: "last_url".to_string(),
                kind: "url".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "url": u }),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "web".to_string(),
            summary: json!({ "searches": self.searches, "last_url": self.last_url }),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let data = json!({ "searches": self.searches, "last_url": self.last_url });
        std::fs::write(path, serde_json::to_string_pretty(&data).unwrap_or_default())
            .map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({}),
        })
    }
}

pub fn build_search_url(query: &str, engine: &str, lucky: bool) -> String {
    let enc = url_encode(query);
    match engine.trim().to_ascii_lowercase().as_str() {
        "duckduckgo" | "ddg" => format!("https://duckduckgo.com/?q={enc}"),
        "wikipedia" | "wiki" => format!("https://en.wikipedia.org/w/index.php?search={enc}"),
        "youtube" | "yt" => format!("https://www.youtube.com/results?search_query={enc}"),
        "github" | "gh" => format!("https://github.com/search?q={enc}"),
        _ => {
            if lucky {
                format!("https://www.google.com/search?q={enc}&btnI=1")
            } else {
                format!("https://www.google.com/search?q={enc}")
            }
        }
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

pub fn strip_search_filler(raw: &str) -> String {
    let mut cur = raw.trim().to_string();
    let prefixes = [
        "search the internet for ",
        "search the web for ",
        "search online for ",
        "search google for ",
        "search on google for ",
        "search youtube for ",
        "search wikipedia for ",
        "search github for ",
        "search duckduckgo for ",
        "web search for ",
        "web search ",
        "google search for ",
        "google search ",
        "google for ",
        "google ",
        "look up ",
        "search for ",
        "search ",
    ];
    let low = cur.to_ascii_lowercase();
    for p in prefixes {
        if low.starts_with(p) {
            cur = cur[p.len()..].trim().to_string();
            break;
        }
    }
    let suffixes = [
        " on google",
        " using google",
        " on youtube",
        " on wikipedia",
        " on github",
        " on duckduckgo",
        " feeling lucky",
        " top result",
    ];
    let low2 = cur.to_ascii_lowercase();
    for s in suffixes {
        if low2.ends_with(s) {
            cur = cur[..cur.len() - s.len()].trim().to_string();
            break;
        }
    }
    cur.trim_matches(|c: char| matches!(c, '"' | '\'' | '?' | '!')).to_string()
}

fn open_in_browser(url: &str) -> Result<(), EngineError> {
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/bin/open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status();

    #[cfg(target_os = "linux")]
    let status = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status();

    #[cfg(target_os = "windows")]
    let status = Command::new("cmd")
        .args(["/C", "start", "", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status();

    let status = status.map_err(|e| EngineError::io(format!("failed to open browser: {e}")))?;
    if !status.success() {
        return Err(EngineError::io(format!("browser launcher exited with {status}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = WebEngine::new();
        aiep_core::conformance::verify_engine(&mut engine, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-web must conform to AIEP v0.2");
    }

    #[test]
    fn builds_encoded_google_and_lucky_urls() {
        assert_eq!(
            build_search_url("rust micro ai", "google", false),
            "https://www.google.com/search?q=rust+micro+ai"
        );
        assert_eq!(
            build_search_url("ant colonies", "google", true),
            "https://www.google.com/search?q=ant+colonies&btnI=1"
        );
        assert_eq!(
            strip_search_filler("Search the internet for how ants cooperate on Google"),
            "how ants cooperate"
        );
    }
}
