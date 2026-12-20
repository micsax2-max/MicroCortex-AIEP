use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-open — AIEP v0.2 OS File Opener & Revealer
Domain: open | Open files/folders in default or named apps, or reveal in Finder.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:   { "cmd":"info" }

Write (opens OS app / Finder):
- open:   { "cmd":"open", "path":"/path/to/file.png", "app":"Preview" }
- reveal: { "cmd":"reveal", "path":"/path/to/file.png" }
- nl:     { "cmd":"nl", "text":"open /path/to/file.png with Preview" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct OpenScene {
    #[serde(default)]
    pub dry: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum OpenCommand {
    Info,
    Open {
        path: String,
        #[serde(default)]
        app: Option<String>,
    },
    Reveal {
        path: String,
    },
    /// Lossless natural-language fallback preserving arbitrary file paths verbatim.
    Nl {
        text: String,
    },
}

#[derive(Default)]
pub struct OpenEngine {
    last_opened: Option<String>,
    opened_count: usize,
}

impl OpenEngine {
    pub fn new() -> Self {
        Self::default()
    }

    fn exec_open(&mut self, path: &str, app: Option<&str>) -> Result<Value, EngineError> {
        let expanded = expand_tilde(path.trim());
        let is_url = path.starts_with("http://") || path.starts_with("https://");
        if !is_url && !expanded.exists() {
            return Err(EngineError::not_found(format!(
                "path does not exist: {}",
                expanded.display()
            )));
        }

        #[cfg(target_os = "macos")]
        let status = {
            let mut cmd = Command::new("open");
            if let Some(a) = app.filter(|s| !s.trim().is_empty()) {
                cmd.arg("-a").arg(a.trim());
            }
            cmd.arg(if is_url { path.to_string() } else { expanded.to_string_lossy().into_owned() })
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .status()
        };

        #[cfg(not(target_os = "macos"))]
        let status = {
            let target = if is_url {
                path.to_string()
            } else {
                expanded.to_string_lossy().into_owned()
            };
            let mut cmd = match app.filter(|s| !s.trim().is_empty()) {
                Some(a) => Command::new(a.trim()),
                None => Command::new("xdg-open"),
            };
            cmd.arg(target)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .status()
        };

        let status = status.map_err(|e| EngineError::io(format!("failed to open: {e}")))?;
        if !status.success() {
            return Err(EngineError::io(format!("open exited with {status}")));
        }

        let final_path = if is_url {
            path.to_string()
        } else {
            expanded.to_string_lossy().into_owned()
        };
        self.last_opened = Some(final_path.clone());
        self.opened_count += 1;

        Ok(json!({
            "opened": true,
            "path": final_path,
            "app": app,
        }))
    }

    fn exec_reveal(&mut self, path: &str) -> Result<Value, EngineError> {
        let expanded = expand_tilde(path.trim());
        if !expanded.exists() {
            return Err(EngineError::not_found(format!(
                "path does not exist: {}",
                expanded.display()
            )));
        }

        #[cfg(target_os = "macos")]
        let status = Command::new("open")
            .arg("-R")
            .arg(&expanded)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .status();

        #[cfg(not(target_os = "macos"))]
        let status = {
            let dir = expanded.parent().unwrap_or_else(|| Path::new("."));
            Command::new("xdg-open")
                .arg(dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .status()
        };

        let status = status.map_err(|e| EngineError::io(format!("failed to reveal: {e}")))?;
        if !status.success() {
            return Err(EngineError::io(format!("reveal exited with {status}")));
        }

        let final_path = expanded.to_string_lossy().into_owned();
        self.last_opened = Some(final_path.clone());
        self.opened_count += 1;

        Ok(json!({
            "revealed": true,
            "path": final_path,
        }))
    }

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let lower = text.to_ascii_lowercase();
        let is_reveal = lower.contains("reveal") || lower.contains("in finder") || lower.contains("show in");

        // Extract optional "with <App>" / "in <App>" suffix.
        let mut app: Option<String> = None;
        let mut rest = text.trim().to_string();
        if !is_reveal {
            if let Some(idx) = lower.rfind(" with ") {
                let candidate = text[idx + 6..].trim().trim_matches('"');
                if !candidate.is_empty() && !candidate.contains('/') {
                    app = Some(candidate.to_string());
                    rest = text[..idx].trim().to_string();
                }
            }
        }

        // Find the first path-like token (starts with `/`, `~/`, `./`, `http`, or contains `/`).
        let path_tok = rest
            .split_whitespace()
            .map(|t| t.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '?' | '!')))
            .find(|t| {
                t.starts_with('/')
                    || t.starts_with("~/")
                    || t.starts_with("./")
                    || t.starts_with("http://")
                    || t.starts_with("https://")
                    || t.contains('/')
            })
            .ok_or_else(|| {
                EngineError::invalid(format!(
                    "no file path found in '{text}' (tip: use `find <name> and open it`)"
                ))
            })?;

        if is_reveal {
            self.exec_reveal(path_tok)
        } else {
            self.exec_open(path_tok, app.as_deref())
        }
    }
}

impl AiEngine for OpenEngine {
    type Scene = OpenScene;
    type Command = OpenCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-open",
            env!("CARGO_PKG_VERSION"),
            "open",
            "Open files/folders in default or named OS apps, or reveal them in Finder",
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
            OpenCommand::Info => Ok(json!({
                "os": std::env::consts::OS,
                "backend": if cfg!(target_os = "macos") { "macos-open" } else { "xdg-open" },
                "opened_count": self.opened_count,
                "last_opened": self.last_opened,
            })),
            OpenCommand::Open { path, app } => self.exec_open(&path, app.as_deref()),
            OpenCommand::Reveal { path } => self.exec_reveal(&path),
            OpenCommand::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = self
            .last_opened
            .iter()
            .map(|p| NodeReport {
                id: p.clone(),
                kind: "opened".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "path": p }),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "open".to_string(),
            summary: json!({
                "opened_count": self.opened_count,
                "last_opened": self.last_opened,
            }),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let data = json!({
            "opened_count": self.opened_count,
            "last_opened": self.last_opened,
        });
        std::fs::write(path, serde_json::to_string_pretty(&data).unwrap_or_default())
            .map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({}),
        })
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = OpenEngine::new();
        aiep_core::conformance::verify_engine(&mut engine, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-open must conform to AIEP v0.2");
    }

    #[test]
    fn rejects_missing_path() {
        let mut engine = OpenEngine::new();
        let err = engine
            .exec_command(OpenCommand::Open {
                path: "/tmp/definitely_does_not_exist_aiep_open_12345.png".into(),
                app: None,
            })
            .unwrap_err();
        assert_eq!(err.code, aiep_core::ErrorCode::NotFound);
    }
}
