use std::io::Write;
use std::process::{Command, Stdio};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ErrorCode, ExportResult, InspectEnvelope, InspectRequest,
    NodeReport, RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DEFAULT_CLIP_BYTES: usize = 32_768;

const SCHEMA: &str = r#"# aiep-sys — AIEP v0.1 System Control Engine
Domain: system | Control host system state (macOS & Linux).

## Scene (render)
{ "include_battery": false, "include_volume": false }

## Commands (`cmd`)
Read-only:
- info:           { "cmd":"info" }
- get_volume:     { "cmd":"get_volume" }
- get_battery:    { "cmd":"get_battery" }
- get_clipboard:  { "cmd":"get_clipboard", "max_bytes":32768 }

Write (policy-gated):
- set_volume:     { "cmd":"set_volume", "level":50 }
- set_mute:       { "cmd":"set_mute", "muted":true }
- set_brightness: { "cmd":"set_brightness", "level":70 }
- set_clipboard:  { "cmd":"set_clipboard", "text":"hello" }
- notify:         { "cmd":"notify", "title":"Swarm", "message":"Done" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct SysScene {
    #[serde(default)]
    pub include_battery: bool,
    #[serde(default)]
    pub include_volume: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum SysCommand {
    Info,
    GetVolume,
    GetBattery,
    GetClipboard {
        #[serde(default = "default_clip_bytes")]
        max_bytes: usize,
    },
    SetVolume {
        level: u8,
    },
    SetMute {
        muted: bool,
    },
    SetBrightness {
        level: u8,
    },
    SetClipboard {
        text: String,
    },
    Notify {
        title: String,
        message: String,
    },
}

fn default_clip_bytes() -> usize {
    DEFAULT_CLIP_BYTES
}

#[derive(Default)]
pub struct SysEngine {
    last_snapshot: Value,
    last_warnings: Vec<String>,
}

impl SysEngine {
    pub fn new() -> Self {
        Self {
            last_snapshot: collect_basic_info(),
            last_warnings: Vec::new(),
        }
    }
}

impl AiEngine for SysEngine {
    type Scene = SysScene;
    type Command = SysCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-sys",
            env!("CARGO_PKG_VERSION"),
            "system",
            "Host system control engine (sysinfo, volume, battery, clipboard, notifications)",
        )
        .with_formats(&["json"])
    }

    fn schema(&self) -> &'static str {
        SCHEMA
    }

    fn render_scene(
        &mut self,
        scene: Self::Scene,
        _opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError> {
        let mut snap = collect_basic_info();
        let mut warnings = Vec::new();
        if scene.include_volume {
            match get_volume() {
                Ok(v) => snap["volume"] = v,
                Err(e) => warnings.push(format!("volume unavailable: {}", e.message)),
            }
        }
        if scene.include_battery {
            match get_battery() {
                Ok(b) => snap["battery"] = b,
                Err(e) => warnings.push(format!("battery unavailable: {}", e.message)),
            }
        }
        self.last_snapshot = snap;
        self.last_warnings = warnings;
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            SysCommand::Info => {
                let info = collect_basic_info();
                self.last_snapshot = info.clone();
                Ok(info)
            }
            SysCommand::GetVolume => get_volume(),
            SysCommand::GetBattery => get_battery(),
            SysCommand::GetClipboard { max_bytes } => get_clipboard(max_bytes),
            SysCommand::SetVolume { level } => set_volume(level.min(100)),
            SysCommand::SetMute { muted } => set_mute(muted),
            SysCommand::SetBrightness { level } => set_brightness(level.min(100)),
            SysCommand::SetClipboard { text } => set_clipboard(&text),
            SysCommand::Notify { title, message } => notify(&title, &message),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "system".to_string(),
            summary: self.last_snapshot.clone(),
            nodes: vec![NodeReport {
                id: "host".to_string(),
                kind: "system".to_string(),
                visible: true,
                bounds: None,
                metrics: self.last_snapshot.clone(),
            }],
            warnings: self.last_warnings.clone(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let encoded = serde_json::to_string_pretty(&self.last_snapshot)
            .map_err(|e| EngineError::render(format!("serialize failed: {e}")))?;
        std::fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({}),
        })
    }
}

fn collect_basic_info() -> Value {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let hostname = run_capture("hostname", &[])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "family": std::env::consts::FAMILY,
        "cpus": cpus,
        "hostname": hostname,
    })
}

fn run_capture(bin: &str, args: &[&str]) -> Result<String, EngineError> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| EngineError::new(ErrorCode::Unsupported, format!("failed to run {bin}: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(EngineError::io(format!("{bin} failed: {stderr}")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn escape_applescript(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn get_volume() -> Result<Value, EngineError> {
    let raw = run_capture(
        "osascript",
        &["-e", "output volume of (get volume settings) & \",\" & output muted of (get volume settings)"],
    )?;
    // AppleScript list formatting looks like: "50, ,, false"
    let parts: Vec<&str> = raw.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let vol = parts.first().and_then(|s| s.parse::<u8>().ok()).unwrap_or(0);
    let muted = parts.last().map(|s| *s == "true").unwrap_or(false);
    Ok(json!({ "volume_pct": vol, "muted": muted }))
}

#[cfg(not(target_os = "macos"))]
fn get_volume() -> Result<Value, EngineError> {
    let raw = run_capture("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?;
    let vol = raw
        .split_whitespace()
        .find_map(|tok| tok.strip_suffix('%').and_then(|n| n.parse::<u8>().ok()))
        .unwrap_or(0);
    let mute_raw = run_capture("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).unwrap_or_default();
    let muted = mute_raw.contains("yes");
    Ok(json!({ "volume_pct": vol, "muted": muted }))
}

#[cfg(target_os = "macos")]
fn set_volume(level: u8) -> Result<Value, EngineError> {
    let script = format!("set volume output volume {level}");
    run_capture("osascript", &["-e", &script])?;
    Ok(json!({ "volume_pct": level }))
}

#[cfg(not(target_os = "macos"))]
fn set_volume(level: u8) -> Result<Value, EngineError> {
    let arg = format!("{level}%");
    run_capture("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &arg])?;
    Ok(json!({ "volume_pct": level }))
}

#[cfg(target_os = "macos")]
fn set_mute(muted: bool) -> Result<Value, EngineError> {
    let script = format!("set volume output muted {muted}");
    run_capture("osascript", &["-e", &script])?;
    Ok(json!({ "muted": muted }))
}

#[cfg(not(target_os = "macos"))]
fn set_mute(muted: bool) -> Result<Value, EngineError> {
    let flag = if muted { "1" } else { "0" };
    run_capture("pactl", &["set-sink-mute", "@DEFAULT_SINK@", flag])?;
    Ok(json!({ "muted": muted }))
}

fn set_brightness(level: u8) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        let frac = format!("{:.2}", (level as f32) / 100.0);
        run_capture("brightness", &[&frac]).map_err(|_| {
            EngineError::new(
                ErrorCode::Unsupported,
                "macOS `brightness` CLI is not installed (install via `brew install brightness`)",
            )
        })?;
        Ok(json!({ "brightness_pct": level }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let arg = format!("{level}%");
        run_capture("brightnessctl", &["set", &arg])?;
        Ok(json!({ "brightness_pct": level }))
    }
}

#[cfg(target_os = "macos")]
fn get_battery() -> Result<Value, EngineError> {
    let raw = run_capture("pmset", &["-g", "batt"])?;
    let percent = raw
        .split_whitespace()
        .find_map(|tok| tok.trim_end_matches(';').strip_suffix('%').and_then(|n| n.parse::<u8>().ok()));
    let status = if raw.contains("discharging") {
        "discharging"
    } else if raw.contains("charging") {
        "charging"
    } else if raw.contains("charged") {
        "charged"
    } else {
        "unknown"
    };
    Ok(json!({ "percent": percent, "status": status, "raw": raw.trim() }))
}

#[cfg(not(target_os = "macos"))]
fn get_battery() -> Result<Value, EngineError> {
    let cap = std::fs::read_to_string("/sys/class/power_supply/BAT0/capacity")
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok());
    let status = std::fs::read_to_string("/sys/class/power_supply/BAT0/status")
        .ok()
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_else(|| "unknown".to_string());
    Ok(json!({ "percent": cap, "status": status }))
}

fn get_clipboard(max_bytes: usize) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let raw = run_capture("pbpaste", &[])?;
    #[cfg(not(target_os = "macos"))]
    let raw = run_capture("wl-paste", &[])
        .or_else(|_| run_capture("xclip", &["-selection", "clipboard", "-o"]))?;

    let truncated = raw.len() > max_bytes;
    let content = if truncated {
        raw.chars().take(max_bytes).collect()
    } else {
        raw
    };
    Ok(json!({ "content": content, "truncated": truncated }))
}

fn set_clipboard(text: &str) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let (bin, args): (&str, &[&str]) = ("pbcopy", &[]);
    #[cfg(not(target_os = "macos"))]
    let (bin, args): (&str, &[&str]) = ("wl-copy", &[]);

    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| EngineError::new(ErrorCode::Unsupported, format!("failed to spawn {bin}: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| EngineError::io(format!("write {bin} stdin: {e}")))?;
    }
    let status = child
        .wait()
        .map_err(|e| EngineError::io(format!("wait {bin}: {e}")))?;
    if !status.success() {
        return Err(EngineError::io(format!("{bin} exited with {status}")));
    }
    Ok(json!({ "copied_bytes": text.len() }))
}

fn notify(title: &str, message: &str) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            escape_applescript(message),
            escape_applescript(title)
        );
        run_capture("osascript", &["-e", &script])?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        run_capture("notify-send", &[title, message])?;
    }
    Ok(json!({ "sent": true, "title": title, "message": message }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = SysEngine::new();
        aiep_core::conformance::verify_engine(
            &mut engine,
            r#"{"include_battery":false,"include_volume":false}"#,
            r#"{"cmd":"info"}"#,
        )
        .expect("aiep-sys must conform to AIEP v0.1");
    }
}
