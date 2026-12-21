use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-screen — AIEP v0.2 Screen & Vision OCR Specialist
Domain: screen | Gives the colony local on-device eyes via macOS screencapture + Apple Vision OCR (zero cloud).

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:    { "cmd":"info" }
- ocr:     { "cmd":"ocr", "path":"~/Desktop/image.png" }

Write:
- capture: { "cmd":"capture", "mode":"screen|window", "save_path":"~/Desktop/screen.png" }
- read:    { "cmd":"read", "mode":"screen|window", "copy":false, "keep_image":false }
- nl:      { "cmd":"nl", "text":"read my screen" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ScreenScene {
    #[serde(default)]
    pub dry: bool,
}

#[derive(Debug, Clone)]
pub struct ScreenEngine {
    ocr_bin: PathBuf,
    captures: usize,
    last_text: Option<String>,
    last_image: Option<String>,
}

impl Default for ScreenEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl ScreenEngine {
    pub fn from_env() -> Self {
        let ocr_bin = std::env::var("AIEP_SCREEN_OCR_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                // Default to sibling binary next to current executable (`aiep-screen-ocr`)
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.join("aiep-screen-ocr")))
                    .filter(|p| p.exists())
                    .unwrap_or_else(|| {
                        PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/aiep-screen-ocr")
                    })
            });
        Self {
            ocr_bin,
            captures: 0,
            last_text: None,
            last_image: None,
        }
    }

    pub fn with_ocr_bin(ocr_bin: PathBuf) -> Self {
        Self {
            ocr_bin,
            captures: 0,
            last_text: None,
            last_image: None,
        }
    }

    fn run_ocr(&self, image_path: &Path) -> Result<(String, Vec<String>), EngineError> {
        if !image_path.exists() {
            return Err(EngineError::not_found(format!(
                "image not found: {}",
                image_path.display()
            )));
        }
        if !self.ocr_bin.exists() {
            return Err(EngineError::io(format!(
                "Vision OCR helper missing at {} (compile apps/screen-ocr/screen-ocr.swift)",
                self.ocr_bin.display()
            )));
        }

        let output = Command::new(&self.ocr_bin)
            .arg(image_path)
            .output()
            .map_err(|e| EngineError::io(format!("failed to launch aiep-screen-ocr: {e}")))?;

        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let parsed: Value = serde_json::from_str(&stdout).map_err(|e| {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            EngineError::io(format!(
                "invalid OCR JSON ({e}); stdout={stdout:?} stderr={stderr:?}"
            ))
        })?;

        if parsed.get("ok").and_then(Value::as_bool) != Some(true) {
            let err = parsed
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown Vision OCR error");
            return Err(EngineError::io(format!("Vision OCR failed: {err}")));
        }

        let text = parsed
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let lines = parsed
            .get("lines")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();

        Ok((text, lines))
    }

    fn capture_to(&self, mode: &str, out_path: &Path, dry_run: bool) -> Result<(), EngineError> {
        if dry_run {
            return Ok(());
        }
        if let Some(parent) = out_path.parent() {
            let _ = fs::create_dir_all(parent);
        }

        let mut cmd = Command::new("/usr/sbin/screencapture");
        cmd.arg("-x"); // silent (no shutter sound)

        if mode.eq_ignore_ascii_case("window") {
            if let Some(win_id) = frontmost_window_id() {
                cmd.arg("-l").arg(win_id.to_string());
            }
        }

        cmd.arg(out_path);

        let output = cmd
            .output()
            .map_err(|e| EngineError::io(format!("failed to invoke screencapture: {e}")))?;

        if !output.status.success() || !out_path.exists() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(EngineError::io(format!(
                "screencapture failed ({stderr}). Grant Screen Recording permission in System Settings → Privacy & Security → Screen & System Audio Recording."
            )));
        }
        Ok(())
    }

    fn exec_capture(
        &mut self,
        mode: &str,
        save_path: Option<&str>,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        let out_path = match save_path {
            Some(p) if !p.trim().is_empty() => expand_tilde(p),
            _ => default_desktop_screenshot_path(),
        };
        self.capture_to(mode, &out_path, dry_run)?;
        self.captures += 1;
        let path_str = out_path.to_string_lossy().to_string();
        self.last_image = Some(path_str.clone());
        Ok(json!({
            "captured": !dry_run,
            "dry_run": dry_run,
            "mode": mode,
            "path": path_str,
            "summary": format!("Saved {mode} screenshot to {path_str}"),
        }))
    }

    fn exec_ocr(&mut self, path: &str, copy: bool) -> Result<Value, EngineError> {
        let abs = expand_tilde(path);
        let (text, lines) = self.run_ocr(&abs)?;
        let copied = if copy && !text.is_empty() {
            copy_to_clipboard(&text)
        } else {
            false
        };
        self.last_text = Some(text.clone());
        self.last_image = Some(abs.to_string_lossy().to_string());
        Ok(json!({
            "path": abs.to_string_lossy(),
            "text": text,
            "corrected": text,
            "lines": lines,
            "line_count": lines.len(),
            "chars": text.chars().count(),
            "copied_to_clipboard": copied,
        }))
    }

    fn exec_read(
        &mut self,
        mode: &str,
        copy: bool,
        keep_image: bool,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        if dry_run {
            return Ok(json!({
                "dry_run": true,
                "mode": mode,
                "copy": copy,
                "summary": format!("Would capture {mode} and run on-device Apple Vision OCR"),
            }));
        }

        let img_path = if keep_image {
            default_desktop_screenshot_path()
        } else {
            std::env::temp_dir().join(format!("aiep_screen_{}.png", now_secs()))
        };

        self.capture_to(mode, &img_path, false)?;
        let ocr_res = self.run_ocr(&img_path);
        if !keep_image {
            let _ = fs::remove_file(&img_path);
        }
        let (text, lines) = ocr_res?;
        let copied = if copy && !text.is_empty() {
            copy_to_clipboard(&text)
        } else {
            false
        };
        self.captures += 1;
        self.last_text = Some(text.clone());
        if keep_image {
            self.last_image = Some(img_path.to_string_lossy().to_string());
        }

        let preview = if text.is_empty() {
            "(No readable text detected on screen)".to_string()
        } else {
            text.clone()
        };

        Ok(json!({
            "mode": mode,
            "text": text,
            "corrected": preview,
            "lines": lines,
            "line_count": lines.len(),
            "chars": text.chars().count(),
            "copied_to_clipboard": copied,
            "saved_image": if keep_image { Some(img_path.to_string_lossy().to_string()) } else { None },
        }))
    }

    fn exec_nl(&mut self, text: &str, dry_run: bool) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low == "screen info" || low == "info" || low == "status" {
            return self.exec_command(ScreenCmd::Info);
        }

        // Check if an explicit image path was passed ("ocr /path/to/img.png" or "read text from ~/Desktop/foo.png")
        if let Some(img_path) = extract_image_path(trimmed) {
            let copy = low.contains("copy");
            return self.exec_ocr(&img_path, copy);
        }

        let mode = if low.contains("window") {
            "window"
        } else {
            "screen"
        };

        if low.contains("screenshot") || low.contains("capture screen") || low.contains("save screen")
        {
            return self.exec_capture(mode, None, dry_run);
        }

        let copy = low.contains("copy") || low.contains("clipboard");
        let keep_image = low.contains("save");
        self.exec_read(mode, copy, keep_image, dry_run)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ScreenCmd {
    Info,
    Capture {
        #[serde(default = "default_mode")]
        mode: String,
        #[serde(default)]
        save_path: Option<String>,
        #[serde(default)]
        dry_run: bool,
    },
    Ocr {
        path: String,
        #[serde(default)]
        copy: bool,
    },
    Read {
        #[serde(default = "default_mode")]
        mode: String,
        #[serde(default)]
        copy: bool,
        #[serde(default)]
        keep_image: bool,
        #[serde(default)]
        dry_run: bool,
    },
    Nl {
        text: String,
        #[serde(default)]
        dry_run: bool,
    },
}

fn default_mode() -> String {
    "screen".to_string()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn default_desktop_screenshot_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join("Desktop")
        .join(format!("screen_{}.png", now_secs()))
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

fn extract_image_path(text: &str) -> Option<String> {
    for tok in text.split_whitespace() {
        let clean = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '('));
        if clean.starts_with('/') || clean.starts_with("~/") {
            let low = clean.to_ascii_lowercase();
            if low.ends_with(".png")
                || low.ends_with(".jpg")
                || low.ends_with(".jpeg")
                || low.ends_with(".webp")
                || low.ends_with(".heic")
                || low.ends_with(".tiff")
                || low.ends_with(".bmp")
                || low.ends_with(".gif")
            {
                return Some(clean.to_string());
            }
        }
    }
    None
}

fn frontmost_window_id() -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        let script = r#"tell application "System Events" to get id of front window of (first application process whose frontmost is true)"#;
        let out = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(script)
            .output()
            .ok()?;
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return s.parse::<u32>().ok();
        }
    }
    None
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

impl AiEngine for ScreenEngine {
    type Scene = ScreenScene;
    type Command = ScreenCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-screen",
            env!("CARGO_PKG_VERSION"),
            "screen",
            "Screen & Vision OCR Specialist: 100% local on-device macOS screen/window capture and Apple Vision text recognition",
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
            domain: "screen".to_string(),
            nodes: vec![NodeReport {
                id: "screen".to_string(),
                kind: "vision".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "captures": self.captures,
                    "ocr_helper_ready": self.ocr_bin.exists(),
                    "ocr_helper_path": self.ocr_bin.to_string_lossy(),
                }),
            }],
            summary: json!({
                "captures": self.captures,
                "ocr_helper_ready": self.ocr_bin.exists(),
                "last_image": self.last_image,
            }),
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

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            ScreenCmd::Info => Ok(json!({
                "engine": "aiep-screen",
                "domain": "screen",
                "ocr_helper_path": self.ocr_bin.to_string_lossy(),
                "ocr_helper_ready": self.ocr_bin.exists(),
                "captures": self.captures,
                "capabilities": [
                    "on-device Apple Vision OCR (zero cloud)",
                    "full screen and active window text reading",
                    "clipboard copy of screen text",
                    "image file OCR (PNG/JPEG/WebP/HEIC)",
                    "silent screenshot capture"
                ]
            })),
            ScreenCmd::Capture {
                mode,
                save_path,
                dry_run,
            } => self.exec_capture(&mode, save_path.as_deref(), dry_run),
            ScreenCmd::Ocr { path, copy } => self.exec_ocr(&path, copy),
            ScreenCmd::Read {
                mode,
                copy,
                keep_image,
                dry_run,
            } => self.exec_read(&mode, copy, keep_image, dry_run),
            ScreenCmd::Nl { text, dry_run } => self.exec_nl(&text, dry_run),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut eng = ScreenEngine::from_env();
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-screen must conform to AIEP v0.2");
    }

    #[test]
    fn extracts_image_path_and_dry_reads() {
        assert_eq!(
            extract_image_path("ocr ~/Desktop/photo.png please"),
            Some("~/Desktop/photo.png".to_string())
        );
        let mut eng = ScreenEngine::from_env();
        let res = eng
            .exec_nl("read active window", true)
            .expect("dry_run read should succeed");
        assert_eq!(res["mode"], "window");
        assert_eq!(res["dry_run"], true);
    }
}
