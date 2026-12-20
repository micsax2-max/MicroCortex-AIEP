use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use aiep_drone::{validate_dna, DroneCmd, DroneDna, DroneEngine};
use aiep_queen::{slugify, QueenCmd, QueenEngine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-scout — AIEP v0.2 Scout Ant (Autonomous OS App Forager & Integrator)
Domain: scout | Scans any OS for unintegrated scriptable apps, calls aiep-queen to hatch drones, runs safe dry-run tests, and logs pheromone trails.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:       { "cmd":"info" }
- scan:       { "cmd":"scan", "include_integrated":false }
- test_drone: { "cmd":"test_drone", "name":"notes" }

Write (hatches missing drones in probation & tests them safely):
- forage:     { "cmd":"forage", "limit":3, "train":true, "steps":500 }
- nl:         { "cmd":"nl", "text":"scout this machine and hatch 2 new drones" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ScoutScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_limit() -> usize {
    3
}

fn default_true() -> bool {
    true
}

fn default_steps() -> usize {
    500
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ScoutCmd {
    Info,
    Scan {
        #[serde(default)]
        include_integrated: bool,
    },
    ScanCli {
        #[serde(default)]
        include_integrated: bool,
    },
    TestDrone {
        name: String,
    },
    Forage {
        #[serde(default = "default_limit")]
        limit: usize,
        #[serde(default = "default_true")]
        train: bool,
        #[serde(default = "default_steps")]
        steps: usize,
        #[serde(default)]
        only_app: Option<String>,
    },
    ForageCli {
        #[serde(default = "default_limit")]
        limit: usize,
        #[serde(default = "default_true")]
        train: bool,
        #[serde(default = "default_steps")]
        steps: usize,
        #[serde(default)]
        only_tool: Option<String>,
    },
    Nl {
        text: String,
    },
}

pub struct ScoutEngine {
    registry_dir: PathBuf,
    mem_path: PathBuf,
    queen: QueenEngine,
    last_report: Option<Value>,
    runs: usize,
}

impl Default for ScoutEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl ScoutEngine {
    pub fn from_env() -> Self {
        let registry_dir = std::env::var("AIEP_REGISTRY_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm/registry")
            });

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
            registry_dir,
            mem_path,
            queen: QueenEngine::from_env(),
            last_report: None,
            runs: 0,
        }
    }

    pub fn with_paths(registry_dir: PathBuf, mem_path: PathBuf, queen: QueenEngine) -> Self {
        Self {
            registry_dir,
            mem_path,
            queen,
            last_report: None,
            runs: 0,
        }
    }

    fn integrated_slugs(&self) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        // Built-in dedicated specialists that already have custom Rust engines.
        set.insert("pixelmator_pro".to_string());
        set.insert("system_settings".to_string());

        if let Ok(entries) = fs::read_dir(&self.registry_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() && p.join("dna.json").is_file() {
                    if let Some(slug) = p.file_name().and_then(|s| s.to_str()) {
                        set.insert(slug.to_ascii_lowercase());
                    }
                }
            }
        }
        set
    }

    fn discover_candidates(&mut self) -> Result<Vec<(String, String, usize)>, EngineError> {
        // Leverage Queen's OS app discovery (macOS .sdef apps)
        let disc = self.queen.exec_command(QueenCmd::DiscoverApps)?;
        let mut out = Vec::new();
        if let Some(arr) = disc.get("apps").and_then(Value::as_array) {
            for item in arr {
                let app = item.get("app").and_then(Value::as_str).unwrap_or("").to_string();
                let cmds = item.get("commands_found").and_then(Value::as_u64).unwrap_or(0) as usize;
                let slug = slugify(&app);
                if !app.is_empty() && !slug.is_empty() {
                    out.push((app, slug, cmds));
                }
            }
        }
        Ok(out)
    }

    fn exec_scan(&mut self, include_integrated: bool) -> Result<Value, EngineError> {
        let integrated = self.integrated_slugs();
        let candidates = self.discover_candidates()?;
        let mut integrated_list = Vec::new();
        let mut unintegrated_list = Vec::new();

        for (app, slug, cmds) in candidates {
            let is_done = integrated.contains(&slug);
            let entry = json!({
                "app": app,
                "slug": slug,
                "sdef_commands": cmds,
                "integrated": is_done,
            });
            if is_done {
                integrated_list.push(entry);
            } else {
                unintegrated_list.push(entry);
            }
        }

        let mut report = json!({
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "total_scriptable_apps": integrated_list.len() + unintegrated_list.len(),
            "already_integrated_count": integrated_list.len(),
            "unintegrated_count": unintegrated_list.len(),
            "unintegrated": unintegrated_list,
        });
        if include_integrated {
            report["already_integrated"] = json!(integrated_list);
        }
        Ok(report)
    }

    /// Safe 3-part verification suite on any hatched drone (zero side effects on user apps/files).
    pub fn test_hatched_drone(&self, name: &str) -> Result<Value, EngineError> {
        let slug = slugify(name);
        let dna_path = self.registry_dir.join(&slug).join("dna.json");
        if !dna_path.is_file() {
            return Err(EngineError::not_found(format!(
                "drone '{slug}' not found at {}",
                dna_path.display()
            )));
        }

        let raw = fs::read_to_string(&dna_path)
            .map_err(|e| EngineError::io(format!("read dna.json: {e}")))?;
        let dna: DroneDna = serde_json::from_str(&raw)
            .map_err(|e| EngineError::invalid(format!("parse dna.json: {e}")))?;

        // 1. Colony Guard safety check
        validate_dna(&dna).map_err(EngineError::invalid)?;

        // 2. Load into DroneEngine & run AIEP v0.2 conformance
        let mut engine = DroneEngine::from_dna(dna.clone()).map_err(EngineError::invalid)?;
        aiep_core::conformance::verify_engine(&mut engine, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .map_err(|e| EngineError::invalid(format!("conformance failed: {e}")))?;

        // 3. Dry-run every action in the DNA to verify template rendering
        let mut tested_actions = Vec::new();
        for act in &dna.actions {
            let res = engine.exec_command(DroneCmd::Run {
                action: act.name.clone(),
                arg: Some("test_sample".to_string()),
                dry_run: true,
            })?;
            let has_script = res
                .get("script")
                .and_then(Value::as_str)
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !has_script {
                return Err(EngineError::invalid(format!(
                    "action '{}' produced empty script",
                    act.name
                )));
            }
            tested_actions.push(act.name.clone());
        }

        let mai_path = self
            .registry_dir
            .join(&slug)
            .join("specialists")
            .join(format!("{slug}.mai"));

        Ok(json!({
            "drone": slug,
            "app": dna.app,
            "passed": true,
            "guard_ok": true,
            "conformance_ok": true,
            "actions_tested": tested_actions.len(),
            "actions": tested_actions,
            "model_present": mai_path.is_file(),
        }))
    }

    fn exec_forage(
        &mut self,
        limit: usize,
        train: bool,
        steps: usize,
        only_app: Option<&str>,
    ) -> Result<Value, EngineError> {
        let integrated = self.integrated_slugs();
        let candidates = self.discover_candidates()?;

        let mut to_hatch: Vec<(String, String)> = Vec::new();
        if let Some(target_app) = only_app {
            let s = slugify(target_app);
            if !integrated.contains(&s) {
                to_hatch.push((target_app.to_string(), s));
            }
        } else {
            // Prioritize rich apps (more .sdef commands first) and well-known Apple productivity apps.
            let mut unintegrated: Vec<(String, String, usize)> = candidates
                .into_iter()
                .filter(|(_, slug, _)| !integrated.contains(slug))
                .collect();
            unintegrated.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

            let cap = if limit == 0 { unintegrated.len() } else { limit };
            for (app, slug, _) in unintegrated.into_iter().take(cap) {
                to_hatch.push((app, slug));
            }
        }

        let mut hatched_ok = Vec::new();
        let mut failed = Vec::new();

        for (app, slug) in to_hatch {
            let hatch_res = self.queen.exec_command(QueenCmd::Hatch {
                app: app.clone(),
                name: Some(slug.clone()),
                train,
                steps,
            });
            match hatch_res {
                Ok(birth) => match self.test_hatched_drone(&slug) {
                    Ok(test_report) => {
                        let _ = self.log_pheromone(&slug, &app, true);
                        hatched_ok.push(json!({
                            "app": app,
                            "drone": slug,
                            "target_id": format!("{slug}/{slug}"),
                            "maturity": "probation",
                            "trained": birth.get("trained").and_then(Value::as_bool).unwrap_or(false),
                            "actions_tested": test_report["actions_tested"],
                            "passed": true,
                        }));
                    }
                    Err(e) => {
                        // Auto-quarantine/retire broken newborn drone!
                        let _ = self.queen.exec_command(QueenCmd::Retire { name: slug.clone() });
                        let _ = self.log_pheromone(&slug, &app, false);
                        failed.push(json!({
                            "app": app,
                            "drone": slug,
                            "reason": format!("self-test failed (auto-retired): {}", e.message),
                        }));
                    }
                },
                Err(e) => {
                    failed.push(json!({
                        "app": app,
                        "drone": slug,
                        "reason": format!("hatch failed: {}", e.message),
                    }));
                }
            }
        }

        Ok(json!({
            "os": std::env::consts::OS,
            "hatched_and_verified": hatched_ok.len(),
            "failed": failed.len(),
            "drones": hatched_ok,
            "errors": failed,
            "note": "All newly hatched drones start in `probation` maturity (read-only auto, confirm-before-write) for Colony Safety."
        }))
    }

    fn exec_scan_cli(&mut self, include_integrated: bool) -> Result<Value, EngineError> {
        let integrated = self.integrated_slugs();
        let disc = self.queen.exec_command(QueenCmd::DiscoverCli)?;
        let mut integrated_list = Vec::new();
        let mut unintegrated_list = Vec::new();

        if let Some(arr) = disc.get("tools").and_then(Value::as_array) {
            for item in arr {
                let tool = item.get("tool").and_then(Value::as_str).unwrap_or("").to_string();
                let bin = item.get("binary").and_then(Value::as_str).unwrap_or("").to_string();
                let help_tokens = item.get("help_tokens").and_then(Value::as_u64).unwrap_or(0);
                let slug = slugify(&tool);
                if tool.is_empty() || slug.is_empty() {
                    continue;
                }
                let is_done = integrated.contains(&slug);
                let entry = json!({
                    "tool": tool,
                    "slug": slug,
                    "binary": bin,
                    "help_tokens": help_tokens,
                    "integrated": is_done,
                });
                if is_done {
                    integrated_list.push(entry);
                } else {
                    unintegrated_list.push(entry);
                }
            }
        }

        let mut report = json!({
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "total_cli_tools": integrated_list.len() + unintegrated_list.len(),
            "already_integrated_count": integrated_list.len(),
            "unintegrated_count": unintegrated_list.len(),
            "unintegrated": unintegrated_list,
        });
        if include_integrated {
            report["already_integrated"] = json!(integrated_list);
        }
        Ok(report)
    }

    fn exec_forage_cli(
        &mut self,
        limit: usize,
        train: bool,
        steps: usize,
        only_tool: Option<&str>,
    ) -> Result<Value, EngineError> {
        let integrated = self.integrated_slugs();
        let mut to_hatch: Vec<(String, String)> = Vec::new();

        if let Some(t) = only_tool {
            let s = slugify(t);
            if !integrated.contains(&s) {
                to_hatch.push((t.to_string(), s));
            }
        } else {
            let disc = self.queen.exec_command(QueenCmd::DiscoverCli)?;
            if let Some(arr) = disc.get("tools").and_then(Value::as_array) {
                let mut unintegrated: Vec<(String, String)> = arr
                    .iter()
                    .filter_map(|item| {
                        let tool = item.get("tool").and_then(Value::as_str)?;
                        let slug = slugify(tool);
                        if !integrated.contains(&slug) {
                            Some((tool.to_string(), slug))
                        } else {
                            None
                        }
                    })
                    .collect();
                let cap = if limit == 0 { unintegrated.len() } else { limit };
                unintegrated.truncate(cap);
                to_hatch = unintegrated;
            }
        }

        let mut hatched_ok = Vec::new();
        let mut failed = Vec::new();

        for (tool, slug) in to_hatch {
            match self.queen.exec_command(QueenCmd::HatchCli {
                tool: tool.clone(),
                name: Some(slug.clone()),
                train,
                steps,
            }) {
                Ok(birth) => match self.test_hatched_drone(&slug) {
                    Ok(test_report) => {
                        let _ = self.log_pheromone(&slug, &tool, true);
                        hatched_ok.push(json!({
                            "tool": tool,
                            "drone": slug,
                            "kind": "cli",
                            "target_id": format!("{slug}/{slug}"),
                            "maturity": "probation",
                            "trained": birth.get("trained").and_then(Value::as_bool).unwrap_or(false),
                            "actions_tested": test_report["actions_tested"],
                            "passed": true,
                        }));
                    }
                    Err(e) => {
                        let _ = self.queen.exec_command(QueenCmd::Retire { name: slug.clone() });
                        let _ = self.log_pheromone(&slug, &tool, false);
                        failed.push(json!({
                            "tool": tool,
                            "drone": slug,
                            "reason": format!("CLI self-test failed (auto-retired): {}", e.message),
                        }));
                    }
                },
                Err(e) => {
                    failed.push(json!({
                        "tool": tool,
                        "drone": slug,
                        "reason": format!("CLI hatch failed: {}", e.message),
                    }));
                }
            }
        }

        Ok(json!({
            "os": std::env::consts::OS,
            "kind": "cli",
            "hatched_and_verified": hatched_ok.len(),
            "failed": failed.len(),
            "drones": hatched_ok,
            "errors": failed,
            "note": "All newly hatched CLI drones run direct argv (no shell) and start in `probation` maturity for Colony Safety."
        }))
    }

    fn log_pheromone(&self, slug: &str, app: &str, ok: bool) -> Result<(), String> {
        if let Some(parent) = self.mem_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let entry = json!({
            "id": format!("bc_scout_{slug}_{now}"),
            "key": format!("scout.integrated.{slug}"),
            "value": { "app": app, "drone": slug, "verified": ok, "os": std::env::consts::OS },
            "tags": ["scout", "forage", if ok { "verified" } else { "retired" }],
            "source": "aiep-scout",
            "strength": if ok { 1.5 } else { 0.5 },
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

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low.contains("test drone ") {
            if let Some(idx) = low.find("test drone ") {
                let name = trimmed[idx + 11..].trim();
                if !name.is_empty() {
                    return self.test_hatched_drone(name);
                }
            }
        }
        let is_cli = low.contains("cli") || low.contains("dev tool") || low.contains("command line") || low.contains("terminal tool");
        if (low.contains("scan") || low.contains("what apps") || low.contains("unintegrated") || low == "scout cli" || low == "scout dev tools")
            && !low.contains("hatch")
            && !low.contains("integrate")
            && !low.contains("forage")
        {
            return if is_cli {
                self.exec_scan_cli(low.contains("all") || low.contains("include"))
            } else {
                self.exec_scan(low.contains("all") || low.contains("include"))
            };
        }

        // Check for explicit count like "scout 2 apps" or "hatch 5 drones" or "all apps"
        let limit = if low.contains(" all ") || low.ends_with(" all") || low.contains("every app") || low.contains("all cli") {
            0
        } else {
            trimmed
                .split_whitespace()
                .find_map(|tok| tok.parse::<usize>().ok())
                .unwrap_or(default_limit())
        };

        if is_cli {
            return self.exec_forage_cli(limit, true, default_steps(), None);
        }
        self.exec_forage(limit, true, default_steps(), None)
    }
}

impl AiEngine for ScoutEngine {
    type Scene = ScoutScene;
    type Command = ScoutCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-scout",
            env!("CARGO_PKG_VERSION"),
            "scout",
            "Scout Ant: forages OS apps, calls Queen to hatch missing drones, runs safe dry-run tests & logs pheromone trails",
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
        let out = match command {
            ScoutCmd::Info => Ok(json!({
                "engine": "aiep-scout",
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "registry_dir": self.registry_dir.to_string_lossy(),
                "integrated_count": self.integrated_slugs().len(),
            })),
            ScoutCmd::Scan { include_integrated } => self.exec_scan(include_integrated),
            ScoutCmd::ScanCli { include_integrated } => self.exec_scan_cli(include_integrated),
            ScoutCmd::TestDrone { name } => self.test_hatched_drone(&name),
            ScoutCmd::Forage {
                limit,
                train,
                steps,
                only_app,
            } => self.exec_forage(limit, train, steps, only_app.as_deref()),
            ScoutCmd::ForageCli {
                limit,
                train,
                steps,
                only_tool,
            } => self.exec_forage_cli(limit, train, steps, only_tool.as_deref()),
            ScoutCmd::Nl { text } => self.exec_nl(&text),
        }?;
        self.runs += 1;
        self.last_report = Some(out.clone());
        Ok(out)
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "scout".to_string(),
            summary: json!({
                "os": std::env::consts::OS,
                "runs": self.runs,
                "last_report": self.last_report,
            }),
            nodes: vec![NodeReport {
                id: "scout".to_string(),
                kind: "forager".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "runs": self.runs }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&json!({
            "os": std::env::consts::OS,
            "runs": self.runs,
            "last_report": self.last_report,
        }))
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
        let mut eng = ScoutEngine::from_env();
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-scout must conform to AIEP v0.2");
    }

    #[test]
    fn hatches_and_self_tests_drone_in_temp_registry() {
        let tmp = std::env::temp_dir().join("aiep_scout_test_reg");
        let _ = fs::remove_dir_all(&tmp);
        let mem = tmp.join("memory.jsonl");
        let queen = QueenEngine::with_paths(
            tmp.clone(),
            PathBuf::from("/usr/bin/true"),
            PathBuf::from("/nonexistent/micro-ai"),
        );
        let mut scout = ScoutEngine::with_paths(tmp.clone(), mem.clone(), queen);
        let rep = scout
            .exec_command(ScoutCmd::Forage {
                limit: 1,
                train: false,
                steps: 50,
                only_app: Some("Safari".to_string()),
            })
            .unwrap();
        assert_eq!(rep["hatched_and_verified"], 1);
        assert_eq!(rep["failed"], 0);
        assert!(mem.is_file());
        let _ = fs::remove_dir_all(&tmp);
    }
}
