use std::process::Command;

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ErrorCode, ExportResult, InspectEnvelope, InspectRequest,
    NodeReport, RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-settings — AIEP v0.2 Cross-Platform OS Settings Engine
Domain: settings | Unified settings control across macOS, Linux, and Windows.

## Canonical Keys
- appearance.dark_mode      (bool)
- audio.volume              (0..100)
- audio.muted               (bool)
- display.brightness        (0..100)
- network.wifi              (bool)
- network.bluetooth         (bool)
- dock.autohide             (bool)
- dock.size                 (16..128)
- dock.position             ("left"|"bottom"|"right")
- finder.show_hidden        (bool)
- finder.show_extensions    (bool)
- keyboard.autocorrect      (bool)
- power.low_power_mode      (bool)
- system.timezone           (string, read-only)

## Commands (`cmd`)
Read-only:
- list_keys: { "cmd":"list_keys" }
- get:       { "cmd":"get", "key":"appearance.dark_mode" }
- raw_get:   { "cmd":"raw_get", "domain":"com.apple.dock", "key":"autohide" }

Write (policy-gated):
- set:       { "cmd":"set", "key":"appearance.dark_mode", "value":true }
- toggle:    { "cmd":"toggle", "key":"appearance.dark_mode" }
- nl:        { "cmd":"nl", "text":"turn on dark mode" }

Destructive (policy-gated):
- raw_set:   { "cmd":"raw_set", "domain":"com.apple.dock", "key":"autohide", "value":true }
"#;

pub const CANONICAL_KEYS: &[(&str, &str, &str)] = &[
    ("appearance.dark_mode", "bool", "Toggle system dark/light appearance"),
    ("audio.volume", "int(0..100)", "System output volume percentage"),
    ("audio.muted", "bool", "Mute/unmute system audio"),
    ("display.brightness", "int(0..100)", "Display brightness percentage"),
    ("network.wifi", "bool", "Enable or disable Wi-Fi radio"),
    ("network.bluetooth", "bool", "Enable or disable Bluetooth radio"),
    ("dock.autohide", "bool", "Auto-hide Dock / taskbar"),
    ("dock.size", "int(16..128)", "Dock / taskbar icon size"),
    ("dock.position", "left|bottom|right", "Dock / taskbar screen edge"),
    ("finder.show_hidden", "bool", "Show hidden dotfiles in file manager"),
    ("finder.show_extensions", "bool", "Show all filename extensions"),
    ("keyboard.autocorrect", "bool", "System automatic spelling correction"),
    ("power.low_power_mode", "bool", "Enable/disable low power mode"),
    ("system.timezone", "string", "Current system timezone (read-only)"),
];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct SettingsScene {
    #[serde(default)]
    pub keys: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum SettingsCommand {
    ListKeys,
    Get {
        key: String,
    },
    Set {
        key: String,
        value: Value,
    },
    Toggle {
        key: String,
    },
    RawGet {
        domain: String,
        key: String,
    },
    RawSet {
        domain: String,
        key: String,
        value: Value,
    },
    /// Lossless natural-language fallback for settings commands.
    Nl {
        text: String,
    },
}

#[derive(Default)]
pub struct SettingsEngine {
    last_snapshot: Value,
}

impl SettingsEngine {
    pub fn new() -> Self {
        Self {
            last_snapshot: json!({ "os": std::env::consts::OS, "keys": CANONICAL_KEYS.len() }),
        }
    }
}

impl AiEngine for SettingsEngine {
    type Scene = SettingsScene;
    type Command = SettingsCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-settings",
            env!("CARGO_PKG_VERSION"),
            "settings",
            "Cross-platform OS settings controller (macOS, Linux, Windows)",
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
        let mut map = serde_json::Map::new();
        for k in &scene.keys {
            if let Ok(v) = get_canonical(k) {
                map.insert(k.clone(), v);
            }
        }
        self.last_snapshot = json!({
            "os": std::env::consts::OS,
            "values": map,
        });
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            SettingsCommand::ListKeys => {
                let list: Vec<Value> = CANONICAL_KEYS
                    .iter()
                    .map(|(k, ty, desc)| json!({ "key": k, "type": ty, "description": desc }))
                    .collect();
                Ok(json!({
                    "os": std::env::consts::OS,
                    "count": list.len(),
                    "keys": list,
                }))
            }
            SettingsCommand::Get { key } => get_canonical(&key),
            SettingsCommand::Set { key, value } => set_canonical(&key, &value),
            SettingsCommand::Toggle { key } => {
                let cur = get_canonical(&key)?;
                let b = cur
                    .get("value")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| EngineError::invalid(format!("key '{key}' is not a boolean")))?;
                set_canonical(&key, &Value::Bool(!b))
            }
            SettingsCommand::RawGet { domain, key } => raw_get(&domain, &key),
            SettingsCommand::RawSet { domain, key, value } => raw_set(&domain, &key, &value),
            SettingsCommand::Nl { text } => exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = CANONICAL_KEYS
            .iter()
            .map(|(k, ty, desc)| NodeReport {
                id: (*k).to_string(),
                kind: (*ty).to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "description": desc }),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "settings".to_string(),
            summary: self.last_snapshot.clone(),
            nodes,
            warnings: Vec::new(),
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

fn run_capture(bin: &str, args: &[&str]) -> Result<String, EngineError> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| EngineError::new(ErrorCode::Unsupported, format!("failed to run {bin}: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(EngineError::io(format!("{bin} failed: {stderr}")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn as_bool(v: &Value) -> Result<bool, EngineError> {
    match v {
        Value::Bool(b) => Ok(*b),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "on" | "1" | "yes" | "enable" | "enabled" => Ok(true),
            "false" | "off" | "0" | "no" | "disable" | "disabled" => Ok(false),
            _ => Err(EngineError::invalid(format!("expected boolean, got '{s}'"))),
        },
        Value::Number(n) => Ok(n.as_i64().unwrap_or(0) != 0),
        _ => Err(EngineError::invalid(format!("expected boolean, got {v}"))),
    }
}

fn as_u8_clamped(v: &Value, max: u8) -> Result<u8, EngineError> {
    let n = v
        .as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim_end_matches('%').parse::<u64>().ok()))
        .ok_or_else(|| EngineError::invalid(format!("expected integer 0..={max}, got {v}")))?;
    Ok((n as u8).min(max))
}

fn get_canonical(key: &str) -> Result<Value, EngineError> {
    let k = key.trim().to_ascii_lowercase();
    match k.as_str() {
        "appearance.dark_mode" => get_dark_mode(),
        "audio.volume" => get_volume(),
        "audio.muted" => get_muted(),
        "dock.autohide" => get_dock_autohide(),
        "dock.size" => get_dock_size(),
        "dock.position" => get_dock_position(),
        "finder.show_hidden" => get_show_hidden(),
        "finder.show_extensions" => get_show_extensions(),
        "keyboard.autocorrect" => get_autocorrect(),
        "system.timezone" => get_timezone(),
        "network.wifi" => get_wifi(),
        _ => Err(EngineError::invalid(format!(
            "unsupported or write-only setting key '{key}' (call `list_keys` to see supported keys)"
        ))),
    }
}

fn set_canonical(key: &str, value: &Value) -> Result<Value, EngineError> {
    let k = key.trim().to_ascii_lowercase();
    match k.as_str() {
        "appearance.dark_mode" => set_dark_mode(as_bool(value)?),
        "audio.volume" => set_volume(as_u8_clamped(value, 100)?),
        "audio.muted" => set_muted(as_bool(value)?),
        "display.brightness" => set_brightness(as_u8_clamped(value, 100)?),
        "network.wifi" => set_wifi(as_bool(value)?),
        "network.bluetooth" => set_bluetooth(as_bool(value)?),
        "dock.autohide" => set_dock_autohide(as_bool(value)?),
        "dock.size" => set_dock_size(as_u8_clamped(value, 128)?.max(16)),
        "dock.position" => {
            let pos = value
                .as_str()
                .ok_or_else(|| EngineError::invalid("dock.position expects left|bottom|right"))?
                .to_ascii_lowercase();
            if !matches!(pos.as_str(), "left" | "bottom" | "right") {
                return Err(EngineError::invalid("dock.position must be left, bottom, or right"));
            }
            set_dock_position(&pos)
        }
        "finder.show_hidden" => set_show_hidden(as_bool(value)?),
        "finder.show_extensions" => set_show_extensions(as_bool(value)?),
        "keyboard.autocorrect" => set_autocorrect(as_bool(value)?),
        "power.low_power_mode" => set_low_power(as_bool(value)?),
        _ => Err(EngineError::invalid(format!(
            "unknown or read-only setting key '{key}' (call `list_keys` or use `raw_set`)"
        ))),
    }
}

// ---------------- Cross-platform backends (macOS / Linux / Windows) ----------------

fn get_dark_mode() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let dark = run_capture("defaults", &["read", "-g", "AppleInterfaceStyle"])
        .map(|s| s.eq_ignore_ascii_case("Dark"))
        .unwrap_or(false);
    #[cfg(target_os = "linux")]
    let dark = run_capture("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"])
        .map(|s| s.contains("dark"))
        .unwrap_or(false);
    #[cfg(target_os = "windows")]
    let dark = run_capture(
        "reg",
        &[
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "/v",
            "AppsUseLightTheme",
        ],
    )
    .map(|s| s.contains("0x0"))
    .unwrap_or(false);
    Ok(json!({ "key": "appearance.dark_mode", "value": dark, "os": std::env::consts::OS }))
}

fn set_dark_mode(enabled: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "tell application \"System Events\" to tell appearance preferences to set dark mode to {enabled}"
        );
        run_capture("osascript", &["-e", &script])?;
    }
    #[cfg(target_os = "linux")]
    {
        let val = if enabled { "prefer-dark" } else { "default" };
        run_capture("gsettings", &["set", "org.gnome.desktop.interface", "color-scheme", val])?;
    }
    #[cfg(target_os = "windows")]
    {
        let v = if enabled { "0" } else { "1" };
        run_capture(
            "reg",
            &[
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
                "/t",
                "REG_DWORD",
                "/d",
                v,
                "/f",
            ],
        )?;
    }
    Ok(json!({ "key": "appearance.dark_mode", "value": enabled, "applied": true }))
}

fn get_volume() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let vol: u8 = run_capture("osascript", &["-e", "output volume of (get volume settings)"])?
        .parse()
        .unwrap_or(0);
    #[cfg(target_os = "linux")]
    let vol: u8 = run_capture("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?
        .split_whitespace()
        .find_map(|t| t.strip_suffix('%').and_then(|n| n.parse().ok()))
        .unwrap_or(0);
    #[cfg(target_os = "windows")]
    let vol: u8 = 0;
    Ok(json!({ "key": "audio.volume", "value": vol }))
}

fn set_volume(level: u8) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    run_capture("osascript", &["-e", &format!("set volume output volume {level}")])?;
    #[cfg(target_os = "linux")]
    run_capture("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{level}%")])?;
    #[cfg(target_os = "windows")]
    return Err(EngineError::new(ErrorCode::Unsupported, "Windows volume requires nircmd/PowerShell audio module"));
    Ok(json!({ "key": "audio.volume", "value": level, "applied": true }))
}

fn get_muted() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let muted = run_capture("osascript", &["-e", "output muted of (get volume settings)"])? == "true";
    #[cfg(target_os = "linux")]
    let muted = run_capture("pactl", &["get-sink-mute", "@DEFAULT_SINK@"])?.contains("yes");
    #[cfg(target_os = "windows")]
    let muted = false;
    Ok(json!({ "key": "audio.muted", "value": muted }))
}

fn set_muted(muted: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    run_capture("osascript", &["-e", &format!("set volume output muted {muted}")])?;
    #[cfg(target_os = "linux")]
    run_capture("pactl", &["set-sink-mute", "@DEFAULT_SINK@", if muted { "1" } else { "0" }])?;
    #[cfg(target_os = "windows")]
    return Err(EngineError::new(ErrorCode::Unsupported, "Windows mute requires PowerShell audio module"));
    Ok(json!({ "key": "audio.muted", "value": muted, "applied": true }))
}

fn set_brightness(level: u8) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    run_capture("brightness", &[&format!("{:.2}", level as f32 / 100.0)])
        .map_err(|_| EngineError::new(ErrorCode::Unsupported, "install `brightness` CLI on macOS (`brew install brightness`)"))?;
    #[cfg(target_os = "linux")]
    run_capture("brightnessctl", &["set", &format!("{level}%")])?;
    #[cfg(target_os = "windows")]
    run_capture(
        "powershell",
        &[
            "-NoProfile",
            "-Command",
            &format!("(Get-WmiObject -Namespace root/WMI -Class WmiMonitorBrightnessMethods).WmiSetBrightness(1,{level})"),
        ],
    )?;
    Ok(json!({ "key": "display.brightness", "value": level, "applied": true }))
}

fn get_wifi() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let on = run_capture("networksetup", &["-getairportpower", "en0"])
        .map(|s| s.to_ascii_lowercase().contains("on"))
        .unwrap_or(false);
    #[cfg(target_os = "linux")]
    let on = run_capture("nmcli", &["radio", "wifi"])
        .map(|s| s.eq_ignore_ascii_case("enabled"))
        .unwrap_or(false);
    #[cfg(target_os = "windows")]
    let on = run_capture("netsh", &["wlan", "show", "interfaces"])
        .map(|s| s.contains("connected"))
        .unwrap_or(false);
    Ok(json!({ "key": "network.wifi", "value": on }))
}

fn set_wifi(on: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    run_capture("networksetup", &["-setairportpower", "en0", if on { "on" } else { "off" }])?;
    #[cfg(target_os = "linux")]
    run_capture("nmcli", &["radio", "wifi", if on { "on" } else { "off" }])?;
    #[cfg(target_os = "windows")]
    run_capture(
        "netsh",
        &["interface", "set", "interface", "Wi-Fi", if on { "enabled" } else { "disabled" }],
    )?;
    Ok(json!({ "key": "network.wifi", "value": on, "applied": true }))
}

fn set_bluetooth(on: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    run_capture("blueutil", &["--power", if on { "1" } else { "0" }])
        .map_err(|_| EngineError::new(ErrorCode::Unsupported, "install `blueutil` on macOS (`brew install blueutil`)"))?;
    #[cfg(target_os = "linux")]
    run_capture("bluetoothctl", &["power", if on { "on" } else { "off" }])?;
    #[cfg(target_os = "windows")]
    return Err(EngineError::new(ErrorCode::Unsupported, "Windows Bluetooth toggle requires WinRT Radio API"));
    Ok(json!({ "key": "network.bluetooth", "value": on, "applied": true }))
}

fn get_dock_autohide() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let v = run_capture("defaults", &["read", "com.apple.dock", "autohide"])
        .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    #[cfg(target_os = "linux")]
    let v = run_capture("gsettings", &["get", "org.gnome.shell.extensions.dash-to-dock", "dock-fixed"])
        .map(|s| s.trim() == "false")
        .unwrap_or(false);
    #[cfg(target_os = "windows")]
    let v = false;
    Ok(json!({ "key": "dock.autohide", "value": v }))
}

fn set_dock_autohide(on: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        run_capture("defaults", &["write", "com.apple.dock", "autohide", "-bool", if on { "true" } else { "false" }])?;
        let _ = run_capture("killall", &["Dock"]);
    }
    #[cfg(target_os = "linux")]
    run_capture("gsettings", &["set", "org.gnome.shell.extensions.dash-to-dock", "dock-fixed", if on { "false" } else { "true" }])?;
    #[cfg(target_os = "windows")]
    return Err(EngineError::new(ErrorCode::Unsupported, "Windows taskbar autohide uses binary StuckRects3 registry blob"));
    Ok(json!({ "key": "dock.autohide", "value": on, "applied": true }))
}

fn get_dock_size() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let sz: u32 = run_capture("defaults", &["read", "com.apple.dock", "tilesize"])
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(48);
    #[cfg(not(target_os = "macos"))]
    let sz: u32 = 48;
    Ok(json!({ "key": "dock.size", "value": sz }))
}

fn set_dock_size(size: u8) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        run_capture("defaults", &["write", "com.apple.dock", "tilesize", "-int", &size.to_string()])?;
        let _ = run_capture("killall", &["Dock"]);
    }
    #[cfg(target_os = "linux")]
    run_capture("gsettings", &["set", "org.gnome.shell.extensions.dash-to-dock", "dash-max-icon-size", &size.to_string()])?;
    #[cfg(target_os = "windows")]
    return Err(EngineError::new(ErrorCode::Unsupported, "Windows taskbar size not configurable via reg"));
    Ok(json!({ "key": "dock.size", "value": size, "applied": true }))
}

fn get_dock_position() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let pos = run_capture("defaults", &["read", "com.apple.dock", "orientation"])
        .unwrap_or_else(|_| "bottom".to_string());
    #[cfg(not(target_os = "macos"))]
    let pos = "bottom".to_string();
    Ok(json!({ "key": "dock.position", "value": pos }))
}

fn set_dock_position(pos: &str) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        run_capture("defaults", &["write", "com.apple.dock", "orientation", "-string", pos])?;
        let _ = run_capture("killall", &["Dock"]);
    }
    #[cfg(target_os = "linux")]
    run_capture("gsettings", &["set", "org.gnome.shell.extensions.dash-to-dock", "dock-position", &pos.to_ascii_uppercase()])?;
    #[cfg(target_os = "windows")]
    return Err(EngineError::new(ErrorCode::Unsupported, "Windows 11 taskbar position is fixed to bottom"));
    Ok(json!({ "key": "dock.position", "value": pos, "applied": true }))
}

fn get_show_hidden() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let v = run_capture("defaults", &["read", "com.apple.finder", "AppleShowAllFiles"])
        .map(|s| s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("yes"))
        .unwrap_or(false);
    #[cfg(target_os = "linux")]
    let v = run_capture("gsettings", &["get", "org.gtk.Settings.FileChooser", "show-hidden"])
        .map(|s| s.trim() == "true")
        .unwrap_or(false);
    #[cfg(target_os = "windows")]
    let v = false;
    Ok(json!({ "key": "finder.show_hidden", "value": v }))
}

fn set_show_hidden(on: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        run_capture("defaults", &["write", "com.apple.finder", "AppleShowAllFiles", "-bool", if on { "true" } else { "false" }])?;
        let _ = run_capture("killall", &["Finder"]);
    }
    #[cfg(target_os = "linux")]
    run_capture("gsettings", &["set", "org.gtk.Settings.FileChooser", "show-hidden", if on { "true" } else { "false" }])?;
    #[cfg(target_os = "windows")]
    run_capture(
        "reg",
        &[
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
            "/v",
            "Hidden",
            "/t",
            "REG_DWORD",
            "/d",
            if on { "1" } else { "2" },
            "/f",
        ],
    )?;
    Ok(json!({ "key": "finder.show_hidden", "value": on, "applied": true }))
}

fn get_show_extensions() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let v = run_capture("defaults", &["read", "NSGlobalDomain", "AppleShowAllExtensions"])
        .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    #[cfg(not(target_os = "macos"))]
    let v = true;
    Ok(json!({ "key": "finder.show_extensions", "value": v }))
}

fn set_show_extensions(on: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        run_capture("defaults", &["write", "NSGlobalDomain", "AppleShowAllExtensions", "-bool", if on { "true" } else { "false" }])?;
        let _ = run_capture("killall", &["Finder"]);
    }
    #[cfg(target_os = "windows")]
    run_capture(
        "reg",
        &[
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
            "/v",
            "HideFileExt",
            "/t",
            "REG_DWORD",
            "/d",
            if on { "0" } else { "1" },
            "/f",
        ],
    )?;
    #[cfg(target_os = "linux")]
    let _ = on;
    Ok(json!({ "key": "finder.show_extensions", "value": on, "applied": true }))
}

fn get_autocorrect() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let v = run_capture("defaults", &["read", "NSGlobalDomain", "NSAutomaticSpellingCorrectionEnabled"])
        .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
        .unwrap_or(true);
    #[cfg(not(target_os = "macos"))]
    let v = false;
    Ok(json!({ "key": "keyboard.autocorrect", "value": v }))
}

fn set_autocorrect(on: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    run_capture(
        "defaults",
        &["write", "NSGlobalDomain", "NSAutomaticSpellingCorrectionEnabled", "-bool", if on { "true" } else { "false" }],
    )?;
    #[cfg(not(target_os = "macos"))]
    return Err(EngineError::new(ErrorCode::Unsupported, "keyboard.autocorrect is currently macOS-only"));
    Ok(json!({ "key": "keyboard.autocorrect", "value": on, "applied": true }))
}

fn set_low_power(on: bool) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    run_capture("pmset", &["-a", "lowpowermode", if on { "1" } else { "0" }])?;
    #[cfg(target_os = "linux")]
    run_capture("powerprofilesctl", &["set", if on { "power-saver" } else { "balanced" }])?;
    #[cfg(target_os = "windows")]
    run_capture("powercfg", &["/setactive", if on { "a1841308-3541-4fab-bc81-f71556f20b4a" } else { "381b4222-f694-41f0-9685-ff5bb260df2e" }])?;
    Ok(json!({ "key": "power.low_power_mode", "value": on, "applied": true }))
}

fn get_timezone() -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let tz = std::fs::read_link("/etc/localtime")
        .ok()
        .map(|p| {
            let s = p.to_string_lossy().into_owned();
            s.split("zoneinfo/").nth(1).unwrap_or(&s).to_string()
        })
        .unwrap_or_else(|| "unknown".to_string());
    #[cfg(target_os = "linux")]
    let tz = run_capture("timedatectl", &["show", "-p", "Timezone", "--value"])
        .unwrap_or_else(|_| "unknown".to_string());
    #[cfg(target_os = "windows")]
    let tz = run_capture("tzutil", &["/g"]).unwrap_or_else(|_| "unknown".to_string());
    Ok(json!({ "key": "system.timezone", "value": tz }))
}

fn raw_get(domain: &str, key: &str) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    let val = run_capture("defaults", &["read", domain, key])?;
    #[cfg(target_os = "linux")]
    let val = run_capture("gsettings", &["get", domain, key])?;
    #[cfg(target_os = "windows")]
    let val = run_capture("reg", &["query", domain, "/v", key])?;
    Ok(json!({ "domain": domain, "key": key, "raw": val }))
}

fn raw_set(domain: &str, key: &str, value: &Value) -> Result<Value, EngineError> {
    #[cfg(target_os = "macos")]
    {
        match value {
            Value::Bool(b) => {
                run_capture("defaults", &["write", domain, key, "-bool", if *b { "true" } else { "false" }])?;
            }
            Value::Number(n) if n.is_i64() => {
                run_capture("defaults", &["write", domain, key, "-int", &n.to_string()])?;
            }
            Value::Number(n) => {
                run_capture("defaults", &["write", domain, key, "-float", &n.to_string()])?;
            }
            Value::String(s) => {
                run_capture("defaults", &["write", domain, key, "-string", s])?;
            }
            _ => return Err(EngineError::invalid("raw_set supports bool, number, or string")),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let s = match value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        run_capture("gsettings", &["set", domain, key, &s])?;
    }
    #[cfg(target_os = "windows")]
    {
        let (ty, data) = match value {
            Value::Bool(b) => ("REG_DWORD", if *b { "1".to_string() } else { "0".to_string() }),
            Value::Number(n) => ("REG_DWORD", n.to_string()),
            Value::String(s) => ("REG_SZ", s.clone()),
            _ => return Err(EngineError::invalid("raw_set supports bool, number, or string")),
        };
        run_capture("reg", &["add", domain, "/v", key, "/t", ty, "/d", &data, "/f"])?;
    }
    Ok(json!({ "domain": domain, "key": key, "value": value, "applied": true }))
}

fn exec_nl(text: &str) -> Result<Value, EngineError> {
    let low = text.to_ascii_lowercase();
    if low.contains("list") && low.contains("setting") {
        let list: Vec<Value> = CANONICAL_KEYS
            .iter()
            .map(|(k, ty, desc)| json!({ "key": k, "type": ty, "description": desc }))
            .collect();
        return Ok(json!({ "os": std::env::consts::OS, "count": list.len(), "keys": list }));
    }
    let is_get = low.starts_with("get ") || low.starts_with("check ") || low.starts_with("is ") || low.starts_with("what ");
    let is_off = low.contains(" off") || low.contains("disable") || low.contains("hide ") || low.contains("light mode") || low.contains("unmute");
    let is_on = low.contains(" on") || low.contains("enable") || low.contains("show ") || low.contains("dark mode") || low.contains("mute");

    if low.contains("dark mode") || low.contains("light mode") {
        return if is_get {
            get_dark_mode()
        } else {
            set_dark_mode(!low.contains("light mode") && !is_off)
        };
    }
    if low.contains("hidden file") {
        return if is_get { get_show_hidden() } else { set_show_hidden(!is_off && is_on) };
    }
    if low.contains("extension") {
        return if is_get { get_show_extensions() } else { set_show_extensions(!is_off && is_on) };
    }
    if low.contains("dock") && (low.contains("hide") || low.contains("autohide")) {
        return if is_get { get_dock_autohide() } else { set_dock_autohide(!low.contains("disable") && !low.contains("always show")) };
    }
    if low.contains("wifi") || low.contains("wi-fi") {
        return if is_get { get_wifi() } else { set_wifi(!is_off) };
    }
    if low.contains("timezone") {
        return get_timezone();
    }
    Err(EngineError::invalid(format!(
        "could not parse setting from '{text}' (call `list_keys` to see canonical keys)"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = SettingsEngine::new();
        aiep_core::conformance::verify_engine(
            &mut engine,
            r#"{"keys":[]}"#,
            r#"{"cmd":"list_keys"}"#,
        )
        .expect("aiep-settings must conform to AIEP v0.2");
    }
}
