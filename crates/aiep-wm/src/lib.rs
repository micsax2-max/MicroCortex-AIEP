use std::process::Command;

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ErrorCode, ExportResult, InspectEnvelope, InspectRequest,
    NodeReport, RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-wm — AIEP v0.2 Window Management Engine
Domain: window | Focus, tile, resize, and switch workspaces (macOS AppleScript / Linux wmctrl).

## Scene (render)
{ "include_windows": false }

## Commands (`cmd`)
Read-only:
- info:      { "cmd":"info" }
- active:    { "cmd":"active" }
- list:      { "cmd":"list" }

Write (policy-gated):
- focus:     { "cmd":"focus", "app":"Safari" }
- tile:      { "cmd":"tile", "app":"Safari", "region":"left|right|top|bottom|full|center" }
- resize:    { "cmd":"resize", "app":"Safari", "x":0.0, "y":0.0, "w":0.5, "h":1.0 }
- minimize:  { "cmd":"minimize", "app":"Safari" }
- workspace: { "cmd":"workspace", "index":1 }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct WmScene {
    #[serde(default)]
    pub include_windows: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum WmCommand {
    Info,
    Active,
    List,
    Focus {
        app: String,
    },
    Tile {
        app: String,
        region: String,
    },
    Resize {
        app: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    Minimize {
        app: String,
    },
    Workspace {
        index: u8,
    },
}

#[derive(Default)]
pub struct WmEngine {
    last_windows: Vec<Value>,
    last_warnings: Vec<String>,
}

impl WmEngine {
    pub fn new() -> Self {
        Self::default()
    }
}

impl AiEngine for WmEngine {
    type Scene = WmScene;
    type Command = WmCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-wm",
            env!("CARGO_PKG_VERSION"),
            "window",
            "Window management engine (focus, tile, resize, minimize, workspace)",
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
        self.last_windows.clear();
        self.last_warnings.clear();
        if scene.include_windows {
            match list_windows() {
                Ok(v) => {
                    if let Some(arr) = v.get("windows").and_then(Value::as_array) {
                        self.last_windows = arr.clone();
                    }
                }
                Err(e) => self.last_warnings.push(e.message),
            }
        }
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            WmCommand::Info => Ok(json!({
                "backend": backend_name(),
                "regions": ["left", "right", "top", "bottom", "full", "center"],
            })),
            WmCommand::Active => active_window(),
            WmCommand::List => {
                let res = list_windows()?;
                if let Some(arr) = res.get("windows").and_then(Value::as_array) {
                    self.last_windows = arr.clone();
                }
                Ok(res)
            }
            WmCommand::Focus { app } => focus_app(&app),
            WmCommand::Tile { app, region } => tile_app(&app, &region),
            WmCommand::Resize { app, x, y, w, h } => resize_app(&app, x, y, w, h),
            WmCommand::Minimize { app } => minimize_app(&app),
            WmCommand::Workspace { index } => switch_workspace(index),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = self
            .last_windows
            .iter()
            .enumerate()
            .map(|(i, w)| NodeReport {
                id: w
                    .get("id")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or_else(|| format!("win_{i}")),
                kind: "window".to_string(),
                visible: true,
                bounds: None,
                metrics: w.clone(),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "window".to_string(),
            summary: json!({
                "backend": backend_name(),
                "window_count": self.last_windows.len(),
            }),
            nodes,
            warnings: self.last_warnings.clone(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let encoded = serde_json::to_string_pretty(&self.last_windows)
            .map_err(|e| EngineError::render(format!("serialize failed: {e}")))?;
        std::fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({ "count": self.last_windows.len() }),
        })
    }
}

fn backend_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos-applescript"
    } else {
        "linux-wmctrl"
    }
}

fn run_cmd(bin: &str, args: &[&str]) -> Result<String, EngineError> {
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

fn esc_as(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn region_to_norm(region: &str) -> Result<(f64, f64, f64, f64), EngineError> {
    match region.trim().to_lowercase().as_str() {
        "left" => Ok((0.0, 0.0, 0.5, 1.0)),
        "right" => Ok((0.5, 0.0, 0.5, 1.0)),
        "top" => Ok((0.0, 0.0, 1.0, 0.5)),
        "bottom" => Ok((0.0, 0.5, 1.0, 0.5)),
        "full" | "maximize" | "maximized" => Ok((0.0, 0.0, 1.0, 1.0)),
        "center" => Ok((0.15, 0.1, 0.7, 0.8)),
        other => Err(EngineError::invalid(format!(
            "unknown tile region '{other}' (expected left|right|top|bottom|full|center)"
        ))),
    }
}

#[cfg(target_os = "macos")]
fn screen_bounds() -> Result<(i32, i32, i32, i32), EngineError> {
    let raw = run_cmd("osascript", &["-e", "tell application \"Finder\" to get bounds of window of desktop"])?;
    let nums: Vec<i32> = raw.split(',').filter_map(|s| s.trim().parse().ok()).collect();
    if nums.len() == 4 {
        Ok((nums[0], nums[1], nums[2], nums[3]))
    } else {
        Ok((0, 0, 1440, 900))
    }
}

#[cfg(target_os = "macos")]
fn active_window() -> Result<Value, EngineError> {
    let app = run_cmd(
        "osascript",
        &["-e", "tell application \"System Events\" to get name of first application process whose frontmost is true"],
    )?;
    Ok(json!({ "app": app.trim() }))
}

#[cfg(not(target_os = "macos"))]
fn active_window() -> Result<Value, EngineError> {
    let raw = run_cmd("xdotool", &["getactivewindow", "getwindowname"])?;
    Ok(json!({ "title": raw.trim() }))
}

#[cfg(target_os = "macos")]
fn list_windows() -> Result<Value, EngineError> {
    let raw = run_cmd(
        "osascript",
        &["-e", "tell application \"System Events\" to get name of (every application process whose visible is true)"],
    )?;
    let windows: Vec<Value> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .enumerate()
        .map(|(i, name)| json!({ "id": format!("app_{i}"), "app": name }))
        .collect();
    Ok(json!({ "count": windows.len(), "windows": windows }))
}

#[cfg(not(target_os = "macos"))]
fn list_windows() -> Result<Value, EngineError> {
    let raw = run_cmd("wmctrl", &["-l"])?;
    let windows: Vec<Value> = raw
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, char::is_whitespace);
            let id = parts.next()?.trim();
            let desk = parts.next()?.trim();
            let _host = parts.next()?;
            let title = parts.next()?.trim();
            Some(json!({ "id": id, "workspace": desk, "title": title }))
        })
        .collect();
    Ok(json!({ "count": windows.len(), "windows": windows }))
}

#[cfg(target_os = "macos")]
fn focus_app(app: &str) -> Result<Value, EngineError> {
    let script = format!("tell application \"{}\" to activate", esc_as(app));
    run_cmd("osascript", &["-e", &script])?;
    Ok(json!({ "app": app, "focused": true }))
}

#[cfg(not(target_os = "macos"))]
fn focus_app(app: &str) -> Result<Value, EngineError> {
    run_cmd("wmctrl", &["-a", app])?;
    Ok(json!({ "app": app, "focused": true }))
}

fn tile_app(app: &str, region: &str) -> Result<Value, EngineError> {
    let (x, y, w, h) = region_to_norm(region)?;
    let mut res = resize_app(app, x, y, w, h)?;
    res["region"] = json!(region);
    Ok(res)
}

#[cfg(target_os = "macos")]
fn resize_app(app: &str, x: f64, y: f64, w: f64, h: f64) -> Result<Value, EngineError> {
    let (sx, sy, sw, sh) = screen_bounds()?;
    let menu_bar = 25;
    let usable_h = (sh - sy - menu_bar).max(200);
    let usable_w = (sw - sx).max(200);

    let px = if x <= 1.0 && w <= 1.0 { sx + (x * usable_w as f64) as i32 } else { x as i32 };
    let py = if y <= 1.0 && h <= 1.0 { sy + menu_bar + (y * usable_h as f64) as i32 } else { y as i32 };
    let pw = if w <= 1.0 { (w * usable_w as f64) as i32 } else { w as i32 };
    let ph = if h <= 1.0 { (h * usable_h as f64) as i32 } else { h as i32 };

    let script = format!(
        "tell application \"{a}\" to activate\n\
         tell application \"System Events\" to tell process \"{a}\"\n\
         set position of window 1 to {{{px}, {py}}}\n\
         set size of window 1 to {{{pw}, {ph}}}\n\
         end tell",
        a = esc_as(app)
    );
    run_cmd("osascript", &["-e", &script])?;
    Ok(json!({ "app": app, "bounds": [px, py, pw, ph] }))
}

#[cfg(not(target_os = "macos"))]
fn resize_app(app: &str, x: f64, y: f64, w: f64, h: f64) -> Result<Value, EngineError> {
    let arg = format!("0,{},{},{},{}", x as i32, y as i32, w as i32, h as i32);
    run_cmd("wmctrl", &["-r", app, "-e", &arg])?;
    Ok(json!({ "app": app, "bounds": [x, y, w, h] }))
}

#[cfg(target_os = "macos")]
fn minimize_app(app: &str) -> Result<Value, EngineError> {
    let script = format!(
        "tell application \"System Events\" to tell process \"{}\" to set value of attribute \"AXMinimized\" of window 1 to true",
        esc_as(app)
    );
    run_cmd("osascript", &["-e", &script])?;
    Ok(json!({ "app": app, "minimized": true }))
}

#[cfg(not(target_os = "macos"))]
fn minimize_app(app: &str) -> Result<Value, EngineError> {
    run_cmd("wmctrl", &["-r", app, "-b", "add,hidden"])?;
    Ok(json!({ "app": app, "minimized": true }))
}

fn switch_workspace(index: u8) -> Result<Value, EngineError> {
    if index == 0 {
        return Err(EngineError::invalid("workspace index must be >= 1"));
    }
    #[cfg(target_os = "macos")]
    {
        Err(EngineError::new(
            ErrorCode::Unsupported,
            format!("switching macOS Spaces to #{index} requires Mission Control keyboard shortcuts + Accessibility"),
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        run_cmd("wmctrl", &["-s", &(index - 1).to_string()])?;
        Ok(json!({ "workspace": index }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = WmEngine::new();
        aiep_core::conformance::verify_engine(
            &mut engine,
            r#"{"include_windows":false}"#,
            r#"{"cmd":"info"}"#,
        )
        .expect("aiep-wm must conform to AIEP v0.2");
    }

    #[test]
    fn maps_tile_regions() {
        assert_eq!(region_to_norm("left").unwrap(), (0.0, 0.0, 0.5, 1.0));
        assert_eq!(region_to_norm("right").unwrap(), (0.5, 0.0, 0.5, 1.0));
        assert!(region_to_norm("diagonal").is_err());
    }
}
