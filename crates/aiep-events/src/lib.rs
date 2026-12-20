use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use aiep_core::{
    emit_event, AiEngine, EngineCapabilities, EngineError, EngineInfo, EventEnvelope, ExportResult,
    InspectEnvelope, InspectRequest, NodeReport, RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DEFAULT_POLL_MS: u64 = 1000;

const SCHEMA: &str = r#"# aiep-events — AIEP v0.2 Reactive Event Engine
Domain: events | Streams NDJSON EventEnvelopes via `aiep-events events`.

## Environment (for `events` mode)
- AIEP_WATCH_DIRS=/tmp/shots,/tmp/docs   (comma-separated dirs)
- AIEP_POLL_MS=1000                      (poll interval ms)
- AIEP_WATCH_CLIPBOARD=1                 (emit sys.clipboard_changed)
- AIEP_BATTERY_BELOW=20                  (emit sys.battery_low once below %)

## Emitted Events
- fs.created           { path, name, size_bytes, modified_ms }
- fs.modified          { path, name, size_bytes, modified_ms }
- fs.removed           { path, name }
- sys.clipboard_changed { content, bytes }
- sys.battery_low      { percent, threshold }

## Commands (`cmd`)
- status:    { "cmd":"status" }
- watch_dir: { "cmd":"watch_dir", "path":"/tmp/shots" }
- poll:      { "cmd":"poll" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct EventsScene {
    #[serde(default)]
    pub watch_dirs: Vec<String>,
    #[serde(default = "default_poll_ms")]
    pub poll_ms: u64,
    #[serde(default)]
    pub watch_clipboard: bool,
    #[serde(default)]
    pub battery_below: Option<u8>,
}

fn default_poll_ms() -> u64 {
    DEFAULT_POLL_MS
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum EventsCommand {
    Status,
    WatchDir { path: String },
    Poll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    size: u64,
    modified_ms: u64,
}

pub struct EventsEngine {
    watch_dirs: Vec<PathBuf>,
    poll_ms: u64,
    watch_clipboard: bool,
    battery_below: Option<u8>,
    file_state: BTreeMap<PathBuf, FileStamp>,
    last_clipboard: Option<String>,
    battery_alerted: bool,
    initialized: bool,
    events_emitted: u64,
}

impl Default for EventsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl EventsEngine {
    pub fn new() -> Self {
        Self {
            watch_dirs: Vec::new(),
            poll_ms: DEFAULT_POLL_MS,
            watch_clipboard: false,
            battery_below: None,
            file_state: BTreeMap::new(),
            last_clipboard: None,
            battery_alerted: false,
            initialized: false,
            events_emitted: 0,
        }
    }

    pub fn from_env() -> Self {
        let mut eng = Self::new();
        if let Ok(raw) = std::env::var("AIEP_WATCH_DIRS") {
            for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                eng.watch_dirs.push(PathBuf::from(part));
            }
        }
        if let Ok(ms) = std::env::var("AIEP_POLL_MS") {
            if let Ok(v) = ms.parse::<u64>() {
                eng.poll_ms = v.max(50);
            }
        }
        if let Ok(v) = std::env::var("AIEP_WATCH_CLIPBOARD") {
            eng.watch_clipboard = v == "1" || v.eq_ignore_ascii_case("true");
        }
        if let Ok(v) = std::env::var("AIEP_BATTERY_BELOW") {
            if let Ok(pct) = v.parse::<u8>() {
                eng.battery_below = Some(pct.min(100));
            }
        }
        eng
    }

    pub fn add_watch_dir(&mut self, dir: PathBuf) {
        if !self.watch_dirs.contains(&dir) {
            if self.initialized {
                // Snapshot existing files in this newly added dir without emitting bursts.
                for (p, stamp) in scan_dir(&dir) {
                    self.file_state.insert(p, stamp);
                }
            }
            self.watch_dirs.push(dir);
        }
    }

    /// Capture initial baseline without emitting events, then return incremental changes.
    pub fn poll_once(&mut self) -> Vec<EventEnvelope> {
        let mut current = BTreeMap::new();
        for dir in &self.watch_dirs {
            for (p, stamp) in scan_dir(dir) {
                current.insert(p, stamp);
            }
        }

        if !self.initialized {
            self.file_state = current;
            if self.watch_clipboard {
                self.last_clipboard = read_clipboard();
            }
            self.initialized = true;
            return Vec::new();
        }

        let mut events = Vec::new();

        for (path, stamp) in &current {
            let name = file_name(path);
            match self.file_state.get(path) {
                None => events.push(EventEnvelope::now(
                    "fs.created",
                    "aiep-events",
                    json!({
                        "path": path.to_string_lossy(),
                        "name": name,
                        "size_bytes": stamp.size,
                        "modified_ms": stamp.modified_ms,
                    }),
                )),
                Some(prev) if prev != stamp => events.push(EventEnvelope::now(
                    "fs.modified",
                    "aiep-events",
                    json!({
                        "path": path.to_string_lossy(),
                        "name": name,
                        "size_bytes": stamp.size,
                        "modified_ms": stamp.modified_ms,
                    }),
                )),
                _ => {}
            }
        }

        for path in self.file_state.keys() {
            if !current.contains_key(path) {
                events.push(EventEnvelope::now(
                    "fs.removed",
                    "aiep-events",
                    json!({
                        "path": path.to_string_lossy(),
                        "name": file_name(path),
                    }),
                ));
            }
        }
        self.file_state = current;

        if self.watch_clipboard {
            if let Some(clip) = read_clipboard() {
                let changed = self.last_clipboard.as_deref() != Some(clip.as_str());
                if changed && !clip.is_empty() {
                    events.push(EventEnvelope::now(
                        "sys.clipboard_changed",
                        "aiep-events",
                        json!({
                            "content": clip,
                            "bytes": clip.len(),
                        }),
                    ));
                }
                self.last_clipboard = Some(clip);
            }
        }

        if let Some(threshold) = self.battery_below {
            if let Some(pct) = read_battery_pct() {
                if pct <= threshold && !self.battery_alerted {
                    self.battery_alerted = true;
                    events.push(EventEnvelope::now(
                        "sys.battery_low",
                        "aiep-events",
                        json!({ "percent": pct, "threshold": threshold }),
                    ));
                } else if pct > threshold {
                    self.battery_alerted = false;
                }
            }
        }

        self.events_emitted += events.len() as u64;
        events
    }
}

impl AiEngine for EventsEngine {
    type Scene = EventsScene;
    type Command = EventsCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-events",
            env!("CARGO_PKG_VERSION"),
            "events",
            "Reactive event-stream engine (filesystem, clipboard, battery)",
        )
        .with_formats(&["json"])
        .with_capabilities(EngineCapabilities {
            events: true,
            ..Default::default()
        })
    }

    fn schema(&self) -> &'static str {
        SCHEMA
    }

    fn render_scene(
        &mut self,
        scene: Self::Scene,
        _opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError> {
        self.watch_dirs = scene.watch_dirs.into_iter().map(PathBuf::from).collect();
        self.poll_ms = scene.poll_ms.max(50);
        self.watch_clipboard = scene.watch_clipboard;
        self.battery_below = scene.battery_below;
        self.initialized = false;
        let _ = self.poll_once();
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            EventsCommand::Status => Ok(json!({
                "watch_dirs": self.watch_dirs,
                "poll_ms": self.poll_ms,
                "watch_clipboard": self.watch_clipboard,
                "battery_below": self.battery_below,
                "tracked_files": self.file_state.len(),
                "events_emitted": self.events_emitted,
            })),
            EventsCommand::WatchDir { path } => {
                self.add_watch_dir(PathBuf::from(&path));
                Ok(json!({ "watching": path, "total_dirs": self.watch_dirs.len() }))
            }
            EventsCommand::Poll => {
                let events = self.poll_once();
                Ok(json!({ "count": events.len(), "events": events }))
            }
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = self
            .watch_dirs
            .iter()
            .map(|d| NodeReport {
                id: d.to_string_lossy().into_owned(),
                kind: "watch_dir".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({}),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "events".to_string(),
            summary: json!({
                "watch_dirs": self.watch_dirs.len(),
                "tracked_files": self.file_state.len(),
                "events_emitted": self.events_emitted,
            }),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let data = json!({
            "watch_dirs": self.watch_dirs,
            "tracked_files": self.file_state.len(),
            "events_emitted": self.events_emitted,
        });
        let encoded = serde_json::to_string_pretty(&data)
            .map_err(|e| EngineError::render(format!("serialize failed: {e}")))?;
        fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({}),
        })
    }

    fn stream_events(&mut self, writer: &mut dyn Write) -> Result<(), EngineError> {
        // Prime baseline before entering the loop.
        let _ = self.poll_once();
        let sleep_dur = Duration::from_millis(self.poll_ms);
        loop {
            for ev in self.poll_once() {
                if emit_event(writer, &ev).is_err() {
                    // Downstream reader closed (e.g. swarm-host exited).
                    return Ok(());
                }
            }
            thread::sleep(sleep_dur);
        }
    }
}

fn scan_dir(dir: &Path) -> Vec<(PathBuf, FileStamp)> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in read.flatten() {
        let path = item.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(".aiep-") || n == ".DS_Store")
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        out.push((
            path,
            FileStamp {
                size: meta.len(),
                modified_ms,
            },
        ));
    }
    out
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().into_owned())
}

fn read_clipboard() -> Option<String> {
    #[cfg(target_os = "macos")]
    let out = Command::new("pbpaste").output().ok()?;
    #[cfg(not(target_os = "macos"))]
    let out = Command::new("wl-paste")
        .output()
        .or_else(|_| Command::new("xclip").args(["-selection", "clipboard", "-o"]).output())
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

fn read_battery_pct() -> Option<u8> {
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("pmset").args(["-g", "batt"]).output().ok()?;
        let raw = String::from_utf8_lossy(&out.stdout);
        raw.split_whitespace().find_map(|tok| {
            tok.trim_end_matches(';')
                .strip_suffix('%')
                .and_then(|n| n.parse::<u8>().ok())
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        fs::read_to_string("/sys/class/power_supply/BAT0/capacity")
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance_and_detects_changes() {
        let dir = std::env::temp_dir().join(format!("aiep_events_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("base.txt"), "hi").unwrap();

        let mut engine = EventsEngine::new();
        assert!(engine.info().capabilities.events);

        aiep_core::conformance::verify_engine(
            &mut engine,
            &json!({ "watch_dirs": [dir.to_string_lossy()] }).to_string(),
            r#"{"cmd":"status"}"#,
        )
        .expect("aiep-events must conform to AIEP v0.2");

        // Baseline already primed by render_scene; adding a file should emit fs.created.
        let added = dir.join("new.png");
        fs::write(&added, b"1234").unwrap();
        let evs = engine.poll_once();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].event, "fs.created");
        assert_eq!(evs[0].data["name"], "new.png");

        // Removing it should emit fs.removed.
        fs::remove_file(&added).unwrap();
        let evs2 = engine.poll_once();
        assert_eq!(evs2.len(), 1);
        assert_eq!(evs2[0].event, "fs.removed");

        let _ = fs::remove_dir_all(&dir);
    }
}
