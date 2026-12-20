use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use aiep_drone::{validate_dna, DroneAction, DroneDna};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-queen — AIEP v0.2 Queen Ant (Self-Spawning Micro-AI Nursery)
Domain: queen | Inspects macOS apps (.sdef), hatches DNA-driven micro-AI drones, trains .mai models, and registers them in probation.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:          { "cmd":"info" }
- discover_apps: { "cmd":"discover_apps" }
- inspect_app:   { "cmd":"inspect_app", "app":"Notes" }
- list_drones:   { "cmd":"list_drones" }

Write:
- hatch:         { "cmd":"hatch", "app":"Notes", "name":"notes", "train":true, "steps":700 }
- retire:        { "cmd":"retire", "name":"notes" }
- nl:            { "cmd":"nl", "text":"hatch an AI for Notes" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct QueenScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_true() -> bool {
    true
}

fn default_steps() -> usize {
    700
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum QueenCmd {
    Info,
    DiscoverApps,
    DiscoverCli,
    InspectApp {
        app: String,
    },
    InspectCli {
        tool: String,
    },
    ListDrones,
    Hatch {
        app: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default = "default_true")]
        train: bool,
        #[serde(default = "default_steps")]
        steps: usize,
    },
    HatchCli {
        tool: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default = "default_true")]
        train: bool,
        #[serde(default = "default_steps")]
        steps: usize,
    },
    Retire {
        name: String,
    },
    Nl {
        text: String,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct SdefCommand {
    pub name: String,
    pub description: String,
}

pub struct QueenEngine {
    registry_dir: PathBuf,
    drone_bin: PathBuf,
    micro_ai_bin: PathBuf,
    last_birth: Option<Value>,
    hatched_count: usize,
}

impl Default for QueenEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl QueenEngine {
    pub fn from_env() -> Self {
        let registry_dir = std::env::var("AIEP_REGISTRY_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm/registry")
            });

        let drone_bin = std::env::var("AIEP_DRONE_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/aiep-drone")
            });

        let micro_ai_bin = std::env::var("AIEP_MICRO_AI_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/micro-ai")
            });

        Self {
            registry_dir,
            drone_bin,
            micro_ai_bin,
            last_birth: None,
            hatched_count: 0,
        }
    }

    pub fn with_paths(registry_dir: PathBuf, drone_bin: PathBuf, micro_ai_bin: PathBuf) -> Self {
        Self {
            registry_dir,
            drone_bin,
            micro_ai_bin,
            last_birth: None,
            hatched_count: 0,
        }
    }

    fn exec_discover_apps(&self) -> Value {
        let mut apps = Vec::new();
        for root in ["/Applications", "/System/Applications"] {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for ent in entries.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) != Some("app") {
                    continue;
                }
                if let Some(sdef) = find_sdef_in_bundle(&p) {
                    let app_name = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    let cmds = fs::read_to_string(&sdef)
                        .map(|xml| parse_sdef_commands(&xml).len())
                        .unwrap_or(0);
                    apps.push(json!({
                        "app": app_name,
                        "bundle": p.to_string_lossy(),
                        "sdef": sdef.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                        "commands_found": cmds,
                    }));
                }
            }
        }
        apps.sort_by(|a, b| a["app"].as_str().cmp(&b["app"].as_str()));
        json!({
            "scriptable_apps": apps.len(),
            "apps": apps,
        })
    }

    fn exec_inspect_app(&self, app_query: &str) -> Result<Value, EngineError> {
        let (app_name, bundle, sdef_opt) = resolve_app_bundle(app_query)
            .ok_or_else(|| EngineError::not_found(format!("app '{app_query}' not found in /Applications or /System/Applications")))?;
        let commands = match &sdef_opt {
            Some(sdef) => {
                let xml = fs::read_to_string(sdef)
                    .map_err(|e| EngineError::io(format!("failed to read {}: {e}", sdef.display())))?;
                parse_sdef_commands(&xml)
            }
            None => Vec::new(),
        };
        Ok(json!({
            "app": app_name,
            "bundle": bundle.to_string_lossy(),
            "sdef": sdef_opt.as_ref().map(|p| p.to_string_lossy().to_string()),
            "command_count": commands.len(),
            "commands": commands,
        }))
    }

    fn exec_list_drones(&self) -> Value {
        let mut drones = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.registry_dir) {
            for ent in entries.flatten() {
                let dir = ent.path();
                if !dir.is_dir() {
                    continue;
                }
                let dna_path = dir.join("dna.json");
                if !dna_path.is_file() {
                    continue;
                }
                let slug = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let dna: Option<DroneDna> = fs::read_to_string(&dna_path)
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok());
                let mai_path = dir.join("specialists").join(format!("{slug}.mai"));
                let spec_path = dir.join("specialists").join(format!("{slug}.json"));
                let maturity = fs::read_to_string(&spec_path)
                    .ok()
                    .and_then(|r| serde_json::from_str::<Value>(&r).ok())
                    .and_then(|v| v.get("maturity").and_then(Value::as_str).map(String::from))
                    .unwrap_or_else(|| "probation".to_string());
                drones.push(json!({
                    "name": slug,
                    "app": dna.as_ref().map(|d| d.app.as_str()).unwrap_or(""),
                    "actions": dna.as_ref().map(|d| d.actions.len()).unwrap_or(0),
                    "model_ready": mai_path.is_file(),
                    "maturity": maturity,
                    "dna_path": dna_path.to_string_lossy(),
                }));
            }
        }
        drones.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        json!({
            "registry_dir": self.registry_dir.to_string_lossy(),
            "drone_count": drones.len(),
            "drones": drones,
        })
    }

    fn exec_hatch(
        &mut self,
        app_query: &str,
        explicit_name: Option<&str>,
        train: bool,
        steps: usize,
    ) -> Result<Value, EngineError> {
        let trimmed = app_query.trim();
        if trimmed.is_empty() {
            return Err(EngineError::invalid("`app` must not be empty"));
        }

        // Resolve app bundle if installed, otherwise allow hatching with the given app name.
        let (app_name, sdef_cmds) = match resolve_app_bundle(trimmed) {
            Some((name, _bundle, Some(sdef))) => {
                let cmds = fs::read_to_string(&sdef)
                    .map(|xml| parse_sdef_commands(&xml))
                    .unwrap_or_default();
                (name, cmds)
            }
            Some((name, _bundle, None)) => (name, Vec::new()),
            None => (trimmed.to_string(), Vec::new()),
        };

        let slug = slugify(explicit_name.unwrap_or(&app_name));
        if slug.is_empty() {
            return Err(EngineError::invalid("could not derive valid drone slug"));
        }

        // 1. Synthesize DNA from universal + app-specific + .sdef commands.
        let dna = synthesize_dna(&slug, &app_name, &sdef_cmds);
        self.write_and_train_drone(&slug, &app_name, dna, sdef_cmds.len(), train, steps)
    }

    fn exec_discover_cli(&self) -> Value {
        let tools: Vec<Value> = discover_cli_tools()
            .into_iter()
            .map(|(tool, path)| {
                let (_snippet, subs) = probe_cli_help(&path);
                json!({
                    "tool": tool,
                    "binary": path.to_string_lossy(),
                    "help_tokens": subs.len(),
                })
            })
            .collect();
        json!({
            "cli_tools_found": tools.len(),
            "tools": tools,
        })
    }

    fn exec_inspect_cli(&self, tool: &str) -> Result<Value, EngineError> {
        let bin = resolve_cli_binary(tool)
            .ok_or_else(|| EngineError::not_found(format!("CLI tool '{tool}' not found in PATH")))?;
        let (snippet, subs) = probe_cli_help(&bin);
        Ok(json!({
            "tool": tool,
            "binary": bin.to_string_lossy(),
            "help_tokens": subs,
            "help_snippet": snippet,
        }))
    }

    fn exec_hatch_cli(
        &mut self,
        tool_query: &str,
        explicit_name: Option<&str>,
        train: bool,
        steps: usize,
    ) -> Result<Value, EngineError> {
        let tool = tool_query.trim();
        if tool.is_empty() {
            return Err(EngineError::invalid("`tool` must not be empty"));
        }
        let bin = resolve_cli_binary(tool)
            .ok_or_else(|| EngineError::not_found(format!("CLI tool '{tool}' not found in PATH")))?;
        let (_snippet, subs) = probe_cli_help(&bin);
        let slug = slugify(explicit_name.unwrap_or(tool));
        if slug.is_empty() {
            return Err(EngineError::invalid("could not derive valid drone slug"));
        }
        let dna = synthesize_cli_dna(&slug, tool, &bin, &subs);
        self.write_and_train_drone(&slug, tool, dna, subs.len(), train, steps)
    }

    fn write_and_train_drone(
        &mut self,
        slug: &str,
        app_name: &str,
        dna: DroneDna,
        discovered_count: usize,
        train: bool,
        steps: usize,
    ) -> Result<Value, EngineError> {
        // 2. Colony Guard safety validation before writing anything!
        validate_dna(&dna).map_err(EngineError::invalid)?;

        // 3. Write registry/<slug>/{dna.json, engine.json, specialists/<slug>.{json,tsv}}
        let domain_dir = self.registry_dir.join(slug);
        let spec_dir = domain_dir.join("specialists");
        fs::create_dir_all(&spec_dir)
            .map_err(|e| EngineError::io(format!("create registry dir: {e}")))?;

        let dna_path = domain_dir.join("dna.json");
        let dna_json = serde_json::to_string_pretty(&dna)
            .map_err(|e| EngineError::io(format!("serialize dna: {e}")))?;
        fs::write(&dna_path, &dna_json)
            .map_err(|e| EngineError::io(format!("write dna.json: {e}")))?;

        // Build per-command tiers (all read-only actions stay read_only; mutations stay write).
        let mut cmd_tiers = serde_json::Map::new();
        cmd_tiers.insert("info".to_string(), json!("read_only"));
        cmd_tiers.insert("actions".to_string(), json!("read_only"));
        cmd_tiers.insert("run".to_string(), json!("write"));
        cmd_tiers.insert("nl".to_string(), json!("write"));

        let engine_json = json!({
            "domain": slug,
            "description": dna.description,
            "command": self.drone_bin.to_string_lossy(),
            "args": ["--dna", dna_path.to_string_lossy(), "pipe"],
            "nl_fallback_cmd": "nl",
            "policy": {
                "default_tier": "write",
                "max_auto_tier": "write",
                "command_tiers": cmd_tiers,
                "deny_commands": [],
                "allowed_paths": []
            },
            "enabled": true
        });
        let engine_path = domain_dir.join("engine.json");
        fs::write(
            &engine_path,
            serde_json::to_string_pretty(&engine_json).unwrap(),
        )
        .map_err(|e| EngineError::io(format!("write engine.json: {e}")))?;

        // Collect keywords from app name + action names/phrases.
        let mut kw_set: BTreeSet<String> = BTreeSet::new();
        kw_set.insert(slug.to_string());
        kw_set.insert(app_name.to_ascii_lowercase());
        for act in &dna.actions {
            for p in &act.phrases {
                if p.len() >= 4 {
                    kw_set.insert(p.to_ascii_lowercase());
                }
            }
        }
        let keywords: Vec<String> = kw_set.into_iter().take(24).collect();

        // Every newborn drone hatches in `probation` maturity for Colony Safety!
        let spec_meta = json!({
            "description": dna.description,
            "keywords": keywords,
            "max_tokens": 128,
            "temperature": 0.0,
            "maturity": "probation",
            "nl_fallback_cmd": "nl",
            "enabled": true
        });
        let spec_json_path = spec_dir.join(format!("{slug}.json"));
        fs::write(
            &spec_json_path,
            serde_json::to_string_pretty(&spec_meta).unwrap(),
        )
        .map_err(|e| EngineError::io(format!("write specialist json: {e}")))?;

        // 4. Generate 1,200 verified synthetic training rows from the DNA.
        let tsv_path = spec_dir.join(format!("{slug}.tsv"));
        let rows = generate_drone_tsv(&dna, &tsv_path, 1200)?;

        // 5. Train & quantize `<slug>.mai` if requested and micro-ai binary exists.
        let mai_path = spec_dir.join(format!("{slug}.mai"));
        let mut trained = false;
        let mut train_note = "skipped (train=false)".to_string();
        if train {
            if self.micro_ai_bin.is_file() {
                train_and_quantize(&self.micro_ai_bin, &tsv_path, &mai_path, steps)?;
                trained = true;
                train_note = format!("trained & quantized Q8 model ({steps} steps)");
            } else {
                train_note = format!(
                    "micro-ai binary not found at {}; drone will run via lossless nl fallback",
                    self.micro_ai_bin.display()
                );
            }
        }

        let birth = json!({
            "hatched": true,
            "drone": slug,
            "kind": dna.kind,
            "target_id": format!("{slug}/{slug}"),
            "app": app_name,
            "maturity": "probation",
            "sdef_commands_found": discovered_count,
            "actions": dna.actions.iter().map(|a| &a.name).collect::<Vec<_>>(),
            "training_rows": rows,
            "trained": trained,
            "train_note": train_note,
            "dna_path": dna_path.to_string_lossy(),
            "model_path": if mai_path.is_file() { json!(mai_path.to_string_lossy()) } else { Value::Null },
        });
        self.hatched_count += 1;
        self.last_birth = Some(birth.clone());
        Ok(birth)
    }

    fn exec_retire(&self, name: &str) -> Result<Value, EngineError> {
        let slug = slugify(name);
        let dir = self.registry_dir.join(&slug);
        if !dir.join("dna.json").is_file() {
            return Err(EngineError::not_found(format!(
                "no hatched drone named '{slug}' in {}",
                self.registry_dir.display()
            )));
        }
        fs::remove_dir_all(&dir)
            .map_err(|e| EngineError::io(format!("failed to retire drone '{slug}': {e}")))?;
        Ok(json!({
            "retired": true,
            "drone": slug,
        }))
    }

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low.contains("discover cli") || low.contains("cli tools") {
            return Ok(self.exec_discover_cli());
        }
        if low.contains("discover") || low.contains("what apps") || low.contains("which apps") || low.contains("scriptable apps") {
            return Ok(self.exec_discover_apps());
        }
        if let Some(tool) = extract_after_any(&low, trimmed, &["hatch cli ", "spawn cli ", "hatch tool "]) {
            return self.exec_hatch_cli(&tool, None, true, default_steps());
        }
        if low.contains("list drone") || low.contains("list hatched") || low.contains("my drones") {
            return Ok(self.exec_list_drones());
        }
        if let Some(app) = extract_after_any(&low, trimmed, &["inspect app ", "inspect "]) {
            return self.exec_inspect_app(&app);
        }
        if let Some(name) = extract_after_any(&low, trimmed, &["retire drone ", "retire ", "remove drone ", "delete drone "]) {
            return self.exec_retire(&name);
        }
        if let Some(app) = extract_after_any(
            &low,
            trimmed,
            &[
                "hatch an ai for ",
                "hatch a drone for ",
                "hatch a specialist for ",
                "hatch drone for ",
                "hatch ai for ",
                "hatch ",
                "spawn an ai for ",
                "spawn a drone for ",
                "spawn a specialist for ",
                "spawn drone for ",
                "spawn ai for ",
                "spawn ",
                "create an ai for ",
                "create a drone for ",
                "create a specialist for ",
                "make an ai for ",
                "build an ai for ",
            ],
        ) {
            return self.exec_hatch(&app, None, true, default_steps());
        }

        Ok(self.exec_list_drones())
    }
}

fn extract_after_any(low: &str, orig: &str, prefixes: &[&str]) -> Option<String> {
    for p in prefixes {
        if let Some(idx) = low.find(p) {
            let rest = orig[idx + p.len()..]
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | '?' | '!'));
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

pub fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
    }
    out.trim_matches('_').to_string()
}

fn find_sdef_in_bundle(bundle: &Path) -> Option<PathBuf> {
    let res = bundle.join("Contents/Resources");
    let entries = fs::read_dir(res).ok()?;
    for ent in entries.flatten() {
        let p = ent.path();
        if p.extension().and_then(|e| e.to_str()) == Some("sdef") {
            return Some(p);
        }
    }
    None
}

fn resolve_app_bundle(query: &str) -> Option<(String, PathBuf, Option<PathBuf>)> {
    let q = query.trim().trim_end_matches(".app").to_ascii_lowercase();
    let mut partial: Option<(String, PathBuf, Option<PathBuf>)> = None;
    for root in ["/Applications", "/System/Applications"] {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for ent in entries.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("app") {
                continue;
            }
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let stem_low = stem.to_ascii_lowercase();
            if stem_low == q {
                return Some((stem.to_string(), p.clone(), find_sdef_in_bundle(&p)));
            }
            if partial.is_none() && (stem_low.contains(&q) || q.contains(&stem_low)) {
                partial = Some((stem.to_string(), p.clone(), find_sdef_in_bundle(&p)));
            }
        }
    }
    partial
}

/// Lightweight zero-dependency `.sdef` XML scanner for `<command name="..." description="...">`.
pub fn parse_sdef_commands(xml: &str) -> Vec<SdefCommand> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut rest = xml;
    while let Some(idx) = rest.find("<command ") {
        rest = &rest[idx + 9..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..end];
        if let Some(name) = extract_xml_attr(tag, "name") {
            let clean = name.trim().to_string();
            if !clean.is_empty() && seen.insert(clean.clone()) {
                let desc = extract_xml_attr(tag, "description").unwrap_or_default();
                out.push(SdefCommand {
                    name: clean,
                    description: desc,
                });
            }
        }
        rest = &rest[end + 1..];
    }
    out
}

fn extract_xml_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let tail = &tag[start..];
    let end = tail.find('"')?;
    Some(tail[..end].to_string())
}

fn as_action(name: &str, desc: &str, tier: &str, script: &str, phrases: Vec<String>) -> DroneAction {
    DroneAction {
        name: name.to_string(),
        description: desc.to_string(),
        tier: tier.to_string(),
        script: script.to_string(),
        args: Vec::new(),
        phrases,
    }
}

fn synthesize_dna(slug: &str, app_name: &str, sdef_cmds: &[SdefCommand]) -> DroneDna {
    let app_low = app_name.to_ascii_lowercase();
    let mut actions = vec![
        as_action(
            "status",
            &format!("Check if {app_name} is running and count open windows"),
            "read_only",
            "if application \"{{app}}\" is running then\n    tell application \"{{app}}\" to return \"running|windows=\" & (count of windows)\nelse\n    return \"stopped\"\nend if",
            vec![
                "status".to_string(),
                format!("{app_low} status"),
                format!("is {app_low} running"),
            ],
        ),
        as_action(
            "activate",
            &format!("Open or bring {app_name} to the front"),
            "write",
            "tell application \"{{app}}\" to activate\nreturn \"activated\"",
            vec![
                format!("open {app_low}"),
                format!("launch {app_low}"),
                format!("activate {app_low}"),
                format!("show {app_low}"),
            ],
        ),
        as_action(
            "open_file",
            &format!("Open a file in {app_name}"),
            "write",
            "tell application \"{{app}}\"\n    activate\n    open POSIX file \"{{arg}}\"\nend tell\nreturn \"opened\"",
            vec![
                format!("open file in {app_low}"),
                "open file".to_string(),
            ],
        ),
        as_action(
            "list_windows",
            &format!("List open window titles in {app_name}"),
            "read_only",
            "tell application \"{{app}}\" to return name of every window",
            vec![
                "list windows".to_string(),
                "open windows".to_string(),
                format!("what is open in {app_low}"),
            ],
        ),
    ];

    // Tailored rich actions for popular macOS apps!
    match app_low.as_str() {
        "notes" => {
            actions.push(as_action("new_note", "Create a new Apple Note", "write", "tell application \"Notes\"\n    activate\n    make new note at folder \"Notes\" with properties {body:\"{{arg}}\"}\n    return \"created note\"\nend tell", vec!["new note".into(), "create note".into(), "add note".into(), "jot down".into()]));
            actions.push(as_action("list_notes", "List recent note titles", "read_only", "tell application \"Notes\" to return name of notes 1 thru (min of {10, count of notes})", vec!["list notes".into(), "show notes".into(), "recent notes".into()]));
        }
        "music" => {
            actions.push(as_action("play_pause", "Toggle play/pause in Music", "write", "tell application \"Music\" to playpause\nreturn \"toggled\"", vec!["play pause".into(), "pause music".into(), "play music".into()]));
            actions.push(as_action("next_track", "Skip to the next track", "write", "tell application \"Music\"\n    next track\n    return name of current track\nend tell", vec!["next track".into(), "skip song".into(), "next song".into()]));
            actions.push(as_action("now_playing", "Show currently playing track", "read_only", "tell application \"Music\" to return (name of current track) & \" — \" & (artist of current track)", vec!["now playing".into(), "current track".into(), "what song".into()]));
        }
        "safari" => {
            actions.push(as_action("current_url", "Get the URL of the front Safari tab", "read_only", "tell application \"Safari\" to return URL of current tab of front window", vec!["current url".into(), "current tab".into(), "what page".into()]));
            actions.push(as_action("open_url", "Open a URL in Safari", "write", "tell application \"Safari\"\n    activate\n    open location \"{{arg}}\"\nend tell\nreturn \"opened\"", vec!["open url".into(), "go to".into(), "visit".into()]));
        }
        "textedit" => {
            actions.push(as_action("new_document", "Create a new TextEdit document with text", "write", "tell application \"TextEdit\"\n    activate\n    make new document with properties {text:\"{{arg}}\"}\n    return \"created\"\nend tell", vec!["new document".into(), "write text".into(), "create document".into()]));
        }
        "keynote" => {
            actions.push(as_action("start_slideshow", "Start the front Keynote slideshow", "write", "tell application \"Keynote\"\n    activate\n    start front document\n    return \"started\"\nend tell", vec!["start slideshow".into(), "present".into(), "play slides".into()]));
            actions.push(as_action("export_pdf", "Export the front Keynote presentation to PDF on Desktop", "write", "tell application \"Keynote\"\n    export front document to POSIX file \"{{arg}}\" as PDF\n    return \"exported\"\nend tell", vec!["export pdf".into(), "export to pdf".into(), "save as pdf".into()]));
        }
        _ => {}
    }

    // Add safe zero-arg commands discovered directly from the app's `.sdef`!
    let existing: BTreeSet<String> = actions.iter().map(|a| a.name.clone()).collect();
    let safe_sdef_verbs = ["play", "pause", "stop", "playpause", "next track", "previous track", "undo", "redo", "save", "close"];
    for cmd in sdef_cmds {
        let cmd_low = cmd.name.to_ascii_lowercase();
        if safe_sdef_verbs.contains(&cmd_low.as_str()) {
            let act_name = slugify(&cmd_low);
            if !existing.contains(&act_name) {
                let desc = if cmd.description.is_empty() {
                    format!("Run `{}` in {app_name}", cmd.name)
                } else {
                    cmd.description.clone()
                };
                actions.push(as_action(
                    &act_name,
                    &desc,
                    "write",
                    &format!("tell application \"{{{{app}}}}\" to {}\nreturn \"ok\"", cmd.name),
                    vec![cmd_low.clone(), format!("{cmd_low} in {app_low}")],
                ));
            }
        }
    }

    DroneDna {
        name: slug.to_string(),
        app: app_name.to_string(),
        description: format!(
            "Queen-hatched micro-AI drone for {app_name} ({} actions, {} sdef commands discovered)",
            actions.len(),
            sdef_cmds.len()
        ),
        kind: "applescript".to_string(),
        binary: None,
        actions,
    }
}

/// Discover installed developer CLI tools on this machine.
pub fn discover_cli_tools() -> Vec<(String, PathBuf)> {
    let candidates = [
        "git", "ffmpeg", "ffprobe", "brew", "python3", "sips", "gh",
        "cargo", "rustc", "node", "npm", "jq", "rg", "fd", "pandoc",
        "magick", "sqlite3", "tar", "zip", "unzip", "openssl",
    ];
    let mut found = Vec::new();
    for tool in candidates {
        if let Some(p) = resolve_cli_binary(tool) {
            found.push((tool.to_string(), p));
        }
    }
    found
}

pub fn resolve_cli_binary(tool: &str) -> Option<PathBuf> {
    let clean = tool.trim();
    if clean.is_empty() {
        return None;
    }
    let direct = PathBuf::from(clean);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct);
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(path_env) = std::env::var("PATH") {
        for d in std::env::split_paths(&path_env) {
            dirs.push(d);
        }
    }
    for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        let p = PathBuf::from(extra);
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }
    for d in dirs {
        let cand = d.join(clean);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn probe_cli_help(bin: &Path) -> (String, Vec<String>) {
    let mut help_text = String::new();
    for flag in ["--help", "-h", "-help"] {
        if let Ok(out) = Command::new(bin).arg(flag).output() {
            let s = String::from_utf8_lossy(&out.stdout);
            let e = String::from_utf8_lossy(&out.stderr);
            let combined = if s.len() >= e.len() { s.to_string() } else { e.to_string() };
            if combined.len() > 40 {
                help_text = combined;
                break;
            }
        }
    }
    let subcommands = parse_help_subcommands(&help_text);
    let snippet: String = help_text.lines().take(20).collect::<Vec<_>>().join("\n");
    (snippet, subcommands)
}

pub fn parse_help_subcommands(help: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for line in help.lines() {
        let trimmed = line.trim_start();
        if line.starts_with("  ") && !trimmed.starts_with('-') {
            let Some(tok) = trimmed.split_whitespace().next() else {
                continue;
            };
            let clean = tok.trim_end_matches(|c: char| matches!(c, ',' | ':' | ';'));
            if clean.len() >= 2
                && clean.len() <= 20
                && clean.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
                && clean.chars().next().map(|c| c.is_ascii_lowercase()).unwrap_or(false)
                && seen.insert(clean.to_string())
            {
                out.push(clean.to_string());
                if out.len() >= 40 {
                    break;
                }
            }
        }
    }
    out
}

fn cli_action(name: &str, desc: &str, tier: &str, args: &[&str], phrases: &[&str]) -> DroneAction {
    DroneAction {
        name: name.to_string(),
        description: desc.to_string(),
        tier: tier.to_string(),
        script: String::new(),
        args: args.iter().map(|s| s.to_string()).collect(),
        phrases: phrases.iter().map(|s| s.to_string()).collect(),
    }
}

fn synthesize_cli_dna(slug: &str, tool: &str, bin: &Path, help_subs: &[String]) -> DroneDna {
    let t = tool.to_ascii_lowercase();
    let mut actions = vec![
        cli_action(
            "version",
            &format!("Show installed {tool} version"),
            "read_only",
            if t == "ffmpeg" || t == "ffprobe" { &["-version"] } else if t == "sips" { &["-h"] } else { &["--version"] },
            &["version", &format!("{t} version"), "status"],
        ),
        cli_action(
            "help",
            &format!("Show {tool} CLI help summary"),
            "read_only",
            if t == "sips" || t == "ffmpeg" || t == "ffprobe" { &["-h"] } else { &["--help"] },
            &["help", &format!("{t} help"), &format!("{t} usage")],
        ),
    ];

    match t.as_str() {
        "git" => {
            actions.push(cli_action("status", "Show working tree git status", "read_only", &["status", "-sb"], &["git status", "repo status"]));
            actions.push(cli_action("branch", "List git branches", "read_only", &["branch", "-a"], &["git branch", "list branches"]));
            actions.push(cli_action("log", "Show last 10 git commits", "read_only", &["log", "--oneline", "-n", "10"], &["git log", "recent commits"]));
            actions.push(cli_action("diff", "Show git diff stat", "read_only", &["diff", "--stat"], &["git diff", "show changes"]));
            actions.push(cli_action("remotes", "List git remotes", "read_only", &["remote", "-v"], &["git remotes", "list remotes"]));
        }
        "brew" => {
            actions.push(cli_action("list", "List installed Homebrew packages", "read_only", &["list", "--versions"], &["brew list", "installed packages"]));
            actions.push(cli_action("outdated", "List outdated Homebrew packages", "read_only", &["outdated"], &["brew outdated", "check updates"]));
            actions.push(cli_action("info", "Show Homebrew package info", "read_only", &["info", "{{arg}}"], &["brew info", "package info"]));
            actions.push(cli_action("search", "Search Homebrew formulae", "read_only", &["search", "{{arg}}"], &["brew search", "search brew"]));
            actions.push(cli_action("doctor", "Check Homebrew system health", "read_only", &["doctor"], &["brew doctor", "check brew"]));
        }
        "python3" => {
            actions.push(cli_action("list_packages", "List installed Python packages", "read_only", &["-m", "pip", "list"], &["pip list", "python packages"]));
            actions.push(cli_action("check_syntax", "Check Python file syntax with py_compile", "read_only", &["-m", "py_compile", "{{arg}}"], &["check python syntax", "compile check"]));
        }
        "sips" => {
            actions.push(cli_action("image_info", "Inspect image dimensions and format", "read_only", &["-g", "all", "{{arg}}"], &["image info", "sips info", "image dimensions"]));
            actions.push(cli_action("resize_1024", "Resize image max dimension to 1024px", "write", &["-Z", "1024", "{{arg}}"], &["resize image", "sips resize"]));
            actions.push(cli_action("to_png", "Convert image to PNG", "write", &["-s", "format", "png", "{{arg}}"], &["convert to png", "sips png"]));
            actions.push(cli_action("to_jpeg", "Convert image to JPEG", "write", &["-s", "format", "jpeg", "{{arg}}"], &["convert to jpeg", "sips jpeg"]));
        }
        "ffmpeg" => {
            actions.push(cli_action("formats", "List supported media formats", "read_only", &["-formats"], &["ffmpeg formats", "list formats"]));
            actions.push(cli_action("codecs", "List supported codecs", "read_only", &["-codecs"], &["ffmpeg codecs", "list codecs"]));
        }
        "ffprobe" => {
            actions.push(cli_action("probe", "Inspect media file metadata as JSON", "read_only", &["-v", "quiet", "-print_format", "json", "-show_format", "-show_streams", "{{arg}}"], &["probe media", "media info", "video info"]));
        }
        "gh" => {
            actions.push(cli_action("auth_status", "Check GitHub CLI auth status", "read_only", &["auth", "status"], &["gh auth", "github status"]));
            actions.push(cli_action("repo_list", "List GitHub repositories", "read_only", &["repo", "list", "--limit", "15"], &["gh repos", "list repos"]));
            actions.push(cli_action("pr_list", "List open pull requests", "read_only", &["pr", "list"], &["gh prs", "list pull requests"]));
            actions.push(cli_action("issue_list", "List open issues", "read_only", &["issue", "list"], &["gh issues", "list issues"]));
        }
        "cargo" => {
            actions.push(cli_action("check", "Run cargo check", "read_only", &["check", "--offline"], &["cargo check"]));
            actions.push(cli_action("test", "Run cargo test", "read_only", &["test", "--offline"], &["cargo test"]));
        }
        "sqlite3" => {
            actions.push(cli_action("tables", "List tables in a SQLite database", "read_only", &["{{arg}}", ".tables"], &["sqlite tables", "list tables"]));
            actions.push(cli_action("schema", "Show SQLite database schema", "read_only", &["{{arg}}", ".schema"], &["sqlite schema", "show schema"]));
        }
        "jq" => {
            actions.push(cli_action("pretty", "Pretty-print a JSON file", "read_only", &[".", "{{arg}}"], &["pretty json", "format json", "jq pretty"]));
            actions.push(cli_action("keys", "List top-level keys of a JSON file", "read_only", &["keys", "{{arg}}"], &["json keys", "jq keys"]));
        }
        _ => {}
    }

    DroneDna {
        name: slug.to_string(),
        app: tool.to_string(),
        description: format!(
            "Queen-hatched CLI drone for `{tool}` ({} actions, {} --help tokens parsed)",
            actions.len(),
            help_subs.len()
        ),
        kind: "cli".to_string(),
        binary: Some(bin.to_string_lossy().to_string()),
        actions,
    }
}

fn generate_drone_tsv(dna: &DroneDna, out_path: &Path, count: usize) -> Result<usize, EngineError> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    let app_low = dna.app.to_ascii_lowercase();
    for act in &dna.actions {
        let json_cmd = json!({ "cmd": "run", "action": act.name }).to_string();
        pairs.push((format!("{} in {}", act.name.replace('_', " "), app_low), json_cmd.clone()));
        pairs.push((format!("{} {}", app_low, act.name.replace('_', " ")), json_cmd.clone()));
        for p in &act.phrases {
            pairs.push((p.to_ascii_lowercase(), json_cmd.clone()));
            if !p.to_ascii_lowercase().contains(&app_low) {
                pairs.push((format!("{} in {}", p.to_ascii_lowercase(), app_low), json_cmd.clone()));
            }
        }
    }
    if pairs.is_empty() {
        pairs.push((format!("{app_low} status"), r#"{"cmd":"run","action":"status"}"#.to_string()));
    }

    let file = File::create(out_path)
        .map_err(|e| EngineError::io(format!("create tsv {}: {e}", out_path.display())))?;
    let mut w = BufWriter::new(file);
    for i in 0..count {
        let (prompt, target) = &pairs[i % pairs.len()];
        writeln!(w, "{prompt}\t{target}")
            .map_err(|e| EngineError::io(format!("write tsv: {e}")))?;
    }
    w.flush().map_err(|e| EngineError::io(format!("flush tsv: {e}")))?;
    Ok(count)
}

fn train_and_quantize(
    micro_ai_bin: &Path,
    tsv_path: &Path,
    mai_out: &Path,
    steps: usize,
) -> Result<(), EngineError> {
    let tmp_f32 = mai_out.with_extension("f32.tmp.mai");
    let train_out = Command::new(micro_ai_bin)
        .args([
            "train",
            "--data",
            &tsv_path.to_string_lossy(),
            "--preset",
            "nano",
            "--steps",
            &steps.to_string(),
            "--grad-accum",
            "8",
            "--lr",
            "0.004",
            "--out",
            &tmp_f32.to_string_lossy(),
        ])
        .output()
        .map_err(|e| EngineError::io(format!("invoke micro-ai train: {e}")))?;
    if !train_out.status.success() {
        let err = String::from_utf8_lossy(&train_out.stderr);
        return Err(EngineError::io(format!("micro-ai train failed: {err}")));
    }

    let quant_out = Command::new(micro_ai_bin)
        .args([
            "quantize",
            "--in",
            &tmp_f32.to_string_lossy(),
            "--out",
            &mai_out.to_string_lossy(),
        ])
        .output()
        .map_err(|e| EngineError::io(format!("invoke micro-ai quantize: {e}")))?;
    let _ = fs::remove_file(&tmp_f32);
    if !quant_out.status.success() {
        let err = String::from_utf8_lossy(&quant_out.stderr);
        return Err(EngineError::io(format!("micro-ai quantize failed: {err}")));
    }
    Ok(())
}

impl AiEngine for QueenEngine {
    type Scene = QueenScene;
    type Command = QueenCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-queen",
            env!("CARGO_PKG_VERSION"),
            "queen",
            "Queen Ant: inspects macOS apps (.sdef), hatches DNA-driven micro-AI drones, trains .mai models & registers them in probation",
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
            QueenCmd::Info => Ok(json!({
                "engine": "aiep-queen",
                "registry_dir": self.registry_dir.to_string_lossy(),
                "drone_bin": self.drone_bin.to_string_lossy(),
                "hatched_this_session": self.hatched_count,
            })),
            QueenCmd::DiscoverApps => Ok(self.exec_discover_apps()),
            QueenCmd::DiscoverCli => Ok(self.exec_discover_cli()),
            QueenCmd::InspectApp { app } => self.exec_inspect_app(&app),
            QueenCmd::InspectCli { tool } => self.exec_inspect_cli(&tool),
            QueenCmd::ListDrones => Ok(self.exec_list_drones()),
            QueenCmd::Hatch {
                app,
                name,
                train,
                steps,
            } => self.exec_hatch(&app, name.as_deref(), train, steps),
            QueenCmd::HatchCli {
                tool,
                name,
                train,
                steps,
            } => self.exec_hatch_cli(&tool, name.as_deref(), train, steps),
            QueenCmd::Retire { name } => self.exec_retire(&name),
            QueenCmd::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "queen".to_string(),
            summary: json!({
                "registry_dir": self.registry_dir.to_string_lossy(),
                "hatched_this_session": self.hatched_count,
                "last_birth": self.last_birth,
            }),
            nodes: vec![NodeReport {
                id: "queen".to_string(),
                kind: "nursery".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "hatched": self.hatched_count }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&self.exec_list_drones())
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len() }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut eng = QueenEngine::from_env();
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-queen must conform to AIEP v0.2");
    }

    #[test]
    fn parses_sdef_commands_and_hatches_in_temp_dir() {
        let sample_xml = r#"<suite name="Test"><command name="play" description="Start playback"/><command name="pause" description="Pause"/></suite>"#;
        let cmds = parse_sdef_commands(sample_xml);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].name, "play");

        let tmp = std::env::temp_dir().join("aiep_queen_test_reg");
        let _ = fs::remove_dir_all(&tmp);
        let mut q = QueenEngine::with_paths(
            tmp.clone(),
            PathBuf::from("/usr/bin/true"),
            PathBuf::from("/nonexistent/micro-ai"),
        );
        let res = q
            .exec_command(QueenCmd::Hatch {
                app: "Notes".to_string(),
                name: Some("notes".to_string()),
                train: false,
                steps: 100,
            })
            .unwrap();
        assert_eq!(res["hatched"], true);
        assert_eq!(res["maturity"], "probation");
        assert!(tmp.join("notes/dna.json").is_file());
        assert!(tmp.join("notes/engine.json").is_file());
        assert!(tmp.join("notes/specialists/notes.json").is_file());
        assert!(tmp.join("notes/specialists/notes.tsv").is_file());
        let _ = fs::remove_dir_all(&tmp);
    }
}
