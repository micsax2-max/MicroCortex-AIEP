use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DEFAULT_MAX_CHARS: usize = 8_000;

const SCHEMA: &str = r#"# aiep-clip — AIEP v0.2 Web-to-Document Text Clipper
Domain: clip | Lift readable text from a URL, active browser tab, or topic into a new or open document.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:         { "cmd":"info" }
- fetch_url:    { "cmd":"fetch_url", "url":"https://en.wikipedia.org/wiki/Ant", "max_chars":8000 }
- fetch_topic:  { "cmd":"fetch_topic", "query":"how ant colonies cooperate", "max_chars":4000 }
- from_browser: { "cmd":"from_browser", "browser":"auto" }

Write (creates/opens doc or copies/pastes):
- to_new_doc:   { "cmd":"to_new_doc", "text":"...", "title":"Ants", "path":"~/Desktop/ants.md", "open":true }
- to_open_doc:  { "cmd":"to_open_doc", "text":"...", "app":"TextEdit", "paste":true }
- lift_to_doc:  { "cmd":"lift_to_doc", "query":"ant colony", "url":null, "from_browser":false, "mode":"new|open", "path":null, "app":null }
- nl:           { "cmd":"nl", "text":"lift this page into a new document" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ClipScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_max_chars() -> usize {
    DEFAULT_MAX_CHARS
}

fn default_true() -> bool {
    true
}

fn default_mode() -> String {
    "new".to_string()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ClipCommand {
    Info,
    FetchUrl {
        url: String,
        #[serde(default = "default_max_chars")]
        max_chars: usize,
    },
    FetchTopic {
        query: String,
        #[serde(default = "default_max_chars")]
        max_chars: usize,
    },
    FromBrowser {
        #[serde(default)]
        browser: Option<String>,
    },
    ToNewDoc {
        text: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        path: Option<String>,
        #[serde(default = "default_true")]
        open: bool,
    },
    ToOpenDoc {
        text: String,
        #[serde(default)]
        app: Option<String>,
        #[serde(default = "default_true")]
        paste: bool,
    },
    LiftToDoc {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        from_browser: bool,
        #[serde(default = "default_mode")]
        mode: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        app: Option<String>,
    },
    Nl {
        text: String,
    },
}

#[derive(Default)]
pub struct ClipEngine {
    last_clip: Option<Value>,
    clips_count: usize,
}

impl ClipEngine {
    pub fn new() -> Self {
        Self::default()
    }

    fn exec_fetch_url(&mut self, url: &str, max_chars: usize) -> Result<Value, EngineError> {
        let html = curl_get(url)?;
        let title = extract_html_title(&html);
        let text = html_to_text(&html, max_chars);
        let val = json!({
            "url": url,
            "title": title,
            "chars": text.len(),
            "text": text,
        });
        self.last_clip = Some(val.clone());
        Ok(val)
    }

    fn exec_fetch_topic(&mut self, query: &str, max_chars: usize) -> Result<Value, EngineError> {
        let q = query.trim();
        if q.is_empty() {
            return Err(EngineError::invalid("`query` must not be empty"));
        }
        // Use Wikipedia full-text Search API -> clean Summary REST API (handles natural questions like "how ant colonies cooperate").
        let search_url = format!(
            "https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch={}&srlimit=1&format=json",
            url_encode(q)
        );
        let raw = curl_get(&search_url)?;
        let val_search: Value = serde_json::from_str(&raw)
            .map_err(|e| EngineError::parse(format!("invalid search response: {e}")))?;
        let best_title = val_search
            .pointer("/query/search/0/title")
            .and_then(Value::as_str)
            .ok_or_else(|| EngineError::not_found(format!("no web summary found for '{q}'")))?;

        let summary_url = format!(
            "https://en.wikipedia.org/api/rest_v1/page/summary/{}",
            url_encode(&best_title.replace(' ', "_"))
        );
        let sum_raw = curl_get(&summary_url)?;
        let sum_json: Value = serde_json::from_str(&sum_raw)
            .map_err(|e| EngineError::parse(format!("invalid summary response: {e}")))?;
        let title = sum_json
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(best_title)
            .to_string();
        let page_url = sum_json
            .pointer("/content_urls/desktop/page")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut text = sum_json
            .get("extract")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if text.len() > max_chars {
            text = text.chars().take(max_chars).collect();
        }

        let val = json!({
            "query": q,
            "title": title,
            "url": page_url,
            "chars": text.len(),
            "text": text,
        });
        self.last_clip = Some(val.clone());
        Ok(val)
    }

    fn exec_from_browser(&mut self, browser: Option<&str>) -> Result<Value, EngineError> {
        let (active_browser, url) = active_browser_url(browser)?;
        let mut res = self.exec_fetch_url(&url, DEFAULT_MAX_CHARS)?;
        res["browser"] = json!(active_browser);
        Ok(res)
    }

    fn exec_to_new_doc(
        &mut self,
        text: &str,
        title: Option<&str>,
        url: Option<&str>,
        path: Option<&str>,
        open: bool,
    ) -> Result<Value, EngineError> {
        let doc_path = match path {
            Some(p) if !p.trim().is_empty() => expand_tilde(p),
            _ => {
                let slug = slugify(title.unwrap_or("web_clip"));
                let base = std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join("Desktop"))
                    .unwrap_or_else(|_| PathBuf::from("/tmp"));
                base.join(format!("{slug}.md"))
            }
        };
        if let Some(parent) = doc_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| EngineError::io(format!("create dir: {e}")))?;
            }
        }
        let mut content = String::new();
        if let Some(t) = title.filter(|s| !s.trim().is_empty()) {
            content.push_str(&format!("# {t}\n\n"));
        }
        if let Some(u) = url.filter(|s| !s.trim().is_empty()) {
            content.push_str(&format!("Source: {u}\n\n"));
        }
        content.push_str(text);
        if !content.ends_with('\n') {
            content.push('\n');
        }

        fs::write(&doc_path, &content)
            .map_err(|e| EngineError::io(format!("write {}: {e}", doc_path.display())))?;
        let _ = set_clipboard(&content);

        let mut opened = false;
        if open {
            #[cfg(target_os = "macos")]
            {
                opened = Command::new("/usr/bin/open")
                    .arg(&doc_path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            }
            #[cfg(target_os = "linux")]
            {
                opened = Command::new("xdg-open")
                    .arg(&doc_path)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            }
        }

        self.clips_count += 1;
        Ok(json!({
            "mode": "new_doc",
            "path": doc_path.to_string_lossy(),
            "bytes": content.len(),
            "opened": opened,
            "clipboard_ready": true,
        }))
    }

    fn exec_to_open_doc(
        &mut self,
        text: &str,
        app: Option<&str>,
        paste: bool,
    ) -> Result<Value, EngineError> {
        set_clipboard(text)?;
        let mut pasted = false;
        let mut note = "Text copied to clipboard (press Cmd+V in your open document).".to_string();

        #[cfg(target_os = "macos")]
        if paste {
            let activate = match app.filter(|s| !s.trim().is_empty()) {
                Some(a) => format!("tell application \"{}\" to activate\ndelay 0.2\n", a.replace('"', "\\\"")),
                None => String::new(),
            };
            let script = format!(
                "{activate}tell application \"System Events\" to keystroke \"v\" using command down"
            );
            if Command::new("osascript")
                .args(["-e", &script])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                pasted = true;
                note = "Text copied to clipboard and pasted into open document.".to_string();
            }
        }

        self.clips_count += 1;
        Ok(json!({
            "mode": "open_doc",
            "bytes": text.len(),
            "app": app,
            "clipboard_ready": true,
            "pasted": pasted,
            "note": note,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_lift_to_doc(
        &mut self,
        query: Option<&str>,
        url: Option<&str>,
        from_browser: bool,
        mode: &str,
        path: Option<&str>,
        app: Option<&str>,
    ) -> Result<Value, EngineError> {
        let fetched = if from_browser {
            self.exec_from_browser(None)?
        } else if let Some(u) = url.filter(|s| !s.trim().is_empty()) {
            self.exec_fetch_url(u, DEFAULT_MAX_CHARS)?
        } else if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
            self.exec_fetch_topic(q, DEFAULT_MAX_CHARS)?
        } else {
            // Default to lifting from the active browser tab!
            self.exec_from_browser(None)?
        };

        let text = fetched.get("text").and_then(Value::as_str).unwrap_or("");
        let title = fetched.get("title").and_then(Value::as_str);
        let src_url = fetched.get("url").and_then(Value::as_str);

        let dest = if mode.eq_ignore_ascii_case("open") {
            self.exec_to_open_doc(text, app, true)?
        } else {
            self.exec_to_new_doc(text, title, src_url, path, true)?
        };

        Ok(json!({
            "title": title,
            "url": src_url,
            "chars": text.len(),
            "destination": dest,
        }))
    }

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        let mode = if low.contains("open doc")
            || low.contains("current doc")
            || low.contains("paste into")
            || low.contains("into notes")
            || low.contains("into pages")
            || low.contains("into textedit")
        {
            "open"
        } else {
            "new"
        };

        let app = if low.contains("notes") {
            Some("Notes")
        } else if low.contains("pages") {
            Some("Pages")
        } else if low.contains("textedit") {
            Some("TextEdit")
        } else if low.contains("word") {
            Some("Microsoft Word")
        } else {
            None
        };

        let url = trimmed
            .split_whitespace()
            .map(|t| t.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '?' | '!')))
            .find(|t| t.starts_with("http://") || t.starts_with("https://"))
            .map(String::from);

        let path = trimmed
            .split_whitespace()
            .map(|t| t.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '?' | '!')))
            .find(|t| t.starts_with('/') || t.starts_with("~/"))
            .map(String::from);

        let from_browser = url.is_none()
            && (low.contains("this page")
                || low.contains("browser")
                || low.contains("current tab")
                || low.contains("web page")
                || low.contains("active tab"));

        let query = if !from_browser && url.is_none() {
            let cleaned = strip_clip_filler(trimmed);
            if cleaned.is_empty() { None } else { Some(cleaned) }
        } else {
            None
        };

        self.exec_lift_to_doc(
            query.as_deref(),
            url.as_deref(),
            from_browser,
            mode,
            path.as_deref(),
            app,
        )
    }
}

impl AiEngine for ClipEngine {
    type Scene = ClipScene;
    type Command = ClipCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-clip",
            env!("CARGO_PKG_VERSION"),
            "clip",
            "Web-to-document text clipper (lifts text from browser/URL/topic into a new or open doc)",
        )
        .with_formats(&["json", "md", "txt"])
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
            ClipCommand::Info => Ok(json!({
                "os": std::env::consts::OS,
                "clips_count": self.clips_count,
            })),
            ClipCommand::FetchUrl { url, max_chars } => self.exec_fetch_url(&url, max_chars),
            ClipCommand::FetchTopic { query, max_chars } => self.exec_fetch_topic(&query, max_chars),
            ClipCommand::FromBrowser { browser } => self.exec_from_browser(browser.as_deref()),
            ClipCommand::ToNewDoc {
                text,
                title,
                url,
                path,
                open,
            } => self.exec_to_new_doc(&text, title.as_deref(), url.as_deref(), path.as_deref(), open),
            ClipCommand::ToOpenDoc { text, app, paste } => {
                self.exec_to_open_doc(&text, app.as_deref(), paste)
            }
            ClipCommand::LiftToDoc {
                query,
                url,
                from_browser,
                mode,
                path,
                app,
            } => self.exec_lift_to_doc(
                query.as_deref(),
                url.as_deref(),
                from_browser,
                &mode,
                path.as_deref(),
                app.as_deref(),
            ),
            ClipCommand::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = self
            .last_clip
            .iter()
            .map(|c| NodeReport {
                id: "last_clip".to_string(),
                kind: "clip".to_string(),
                visible: true,
                bounds: None,
                metrics: c.clone(),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "clip".to_string(),
            summary: json!({ "clips_count": self.clips_count }),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let encoded = serde_json::to_string_pretty(&self.last_clip)
            .map_err(|e| EngineError::render(e.to_string()))?;
        fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({}),
        })
    }
}

fn curl_get(url: &str) -> Result<String, EngineError> {
    let out = Command::new("curl")
        .args(["-sSL", "--max-time", "12", "-A", "aiep-swarm/0.2", url])
        .output()
        .map_err(|e| EngineError::io(format!("failed to run curl: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(EngineError::io(format!("curl failed for {url}: {stderr}")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(target_os = "macos")]
fn active_browser_url(preferred: Option<&str>) -> Result<(String, String), EngineError> {
    let candidates: Vec<(&str, &str)> = match preferred.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("chrome") | Some("google chrome") => vec![(
            "Google Chrome",
            "tell application \"Google Chrome\" to get URL of active tab of front window",
        )],
        Some("safari") => vec![(
            "Safari",
            "tell application \"Safari\" to get URL of current tab of front window",
        )],
        _ => vec![
            ("Safari", "tell application \"Safari\" to get URL of current tab of front window"),
            ("Google Chrome", "tell application \"Google Chrome\" to get URL of active tab of front window"),
        ],
    };
    for (name, script) in candidates {
        if let Ok(out) = Command::new("osascript").args(["-e", script]).output() {
            if out.status.success() {
                let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if url.starts_with("http://") || url.starts_with("https://") {
                    return Ok((name.to_string(), url));
                }
            }
        }
    }
    Err(EngineError::not_found(
        "could not read active URL from Safari or Google Chrome (pass a URL or topic instead)",
    ))
}

#[cfg(not(target_os = "macos"))]
fn active_browser_url(_preferred: Option<&str>) -> Result<(String, String), EngineError> {
    Err(EngineError::invalid(
        "active browser tab reading is macOS-only; pass a URL or topic instead",
    ))
}

fn set_clipboard(text: &str) -> Result<(), EngineError> {
    #[cfg(target_os = "macos")]
    let bin = "pbcopy";
    #[cfg(not(target_os = "macos"))]
    let bin = "wl-copy";

    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| EngineError::io(format!("failed to spawn {bin}: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let _ = child.wait();
    Ok(())
}

/// Extract `<title>...</title>` from raw HTML.
pub fn extract_html_title(html: &str) -> Option<String> {
    let low = html.to_ascii_lowercase();
    let s = low.find("<title")?;
    let after_open = html[s..].find('>')? + s + 1;
    let end = low[after_open..].find("</title>")? + after_open;
    let raw = html[after_open..end].trim();
    if raw.is_empty() {
        None
    } else {
        Some(decode_entities(raw))
    }
}

/// Strip `<script>`, `<style>`, `<head>`, `<nav>`, HTML tags, and collapse whitespace into clean text.
pub fn html_to_text(html: &str, max_chars: usize) -> String {
    let mut cleaned = html.to_string();
    for tag in ["script", "style", "head", "noscript", "svg"] {
        cleaned = strip_tag_block(&cleaned, tag);
    }

    let mut out = String::with_capacity(cleaned.len().min(max_chars));
    let mut in_tag = false;
    let mut last_was_space = true;
    for ch in cleaned.chars() {
        if ch == '<' {
            in_tag = true;
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
            continue;
        }
        if ch == '>' {
            in_tag = false;
            continue;
        }
        if in_tag {
            continue;
        }
        if ch.is_whitespace() {
            if !last_was_space {
                out.push(if ch == '\n' { '\n' } else { ' ' });
                last_was_space = true;
            }
        } else {
            out.push(ch);
            last_was_space = false;
        }
        if out.len() >= max_chars {
            break;
        }
    }
    decode_entities(out.trim())
}

fn strip_tag_block(input: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut cur = input.to_string();
    loop {
        let low = cur.to_ascii_lowercase();
        let Some(s) = low.find(&open) else { break };
        if let Some(rel_e) = low[s..].find(&close) {
            let e = s + rel_e + close.len();
            cur.replace_range(s..e, " ");
        } else {
            cur.truncate(s);
            break;
        }
    }
    cur
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

fn strip_clip_filler(raw: &str) -> String {
    let mut cur = raw.trim().to_string();
    for p in [
        "lift text about ",
        "lift text on ",
        "lift ",
        "clip text about ",
        "clip text on ",
        "clip ",
        "grab text about ",
        "copy text about ",
    ] {
        if cur.to_ascii_lowercase().starts_with(p) {
            cur = cur[p.len()..].trim().to_string();
            break;
        }
    }
    for s in [
        " into a new document",
        " into new document",
        " into a new doc",
        " to a new document",
        " into my open document",
        " into an open document",
        " into open document",
        " into notes",
        " into pages",
        " into textedit",
    ] {
        let low = cur.to_ascii_lowercase();
        if let Some(idx) = low.rfind(s) {
            cur = cur[..idx].trim().to_string();
            break;
        }
    }
    cur.trim_matches(|c: char| matches!(c, '"' | '\'' | '?' | '!')).to_string()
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

fn slugify(s: &str) -> String {
    let out: String = s
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(40)
        .collect();
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "web_clip".to_string()
    } else {
        trimmed.to_string()
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = ClipEngine::new();
        aiep_core::conformance::verify_engine(&mut engine, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-clip must conform to AIEP v0.2");
    }

    #[test]
    fn strips_html_and_writes_new_doc() {
        let html = "<html><head><title>Ant Colonies</title><style>body{}</style></head><body><h1>How Ants Cooperate</h1><script>evil()</script><p>Ants use &amp; follow pheromone trails.</p></body></html>";
        assert_eq!(extract_html_title(html).as_deref(), Some("Ant Colonies"));
        let txt = html_to_text(html, 500);
        assert!(txt.contains("How Ants Cooperate"));
        assert!(txt.contains("Ants use & follow pheromone trails."));
        assert!(!txt.contains("evil()"));

        let out_path = std::env::temp_dir().join(format!("aiep_clip_doc_{}.md", std::process::id()));
        let _ = fs::remove_file(&out_path);
        let mut eng = ClipEngine::new();
        let res = eng
            .exec_to_new_doc(
                &txt,
                Some("Ant Colonies"),
                Some("https://example.com/ants"),
                Some(&out_path.to_string_lossy()),
                false,
            )
            .unwrap();
        assert_eq!(res["mode"], "new_doc");
        let saved = fs::read_to_string(&out_path).unwrap();
        assert!(saved.contains("# Ant Colonies"));
        assert!(saved.contains("Source: https://example.com/ants"));
        let _ = fs::remove_file(&out_path);
    }
}
