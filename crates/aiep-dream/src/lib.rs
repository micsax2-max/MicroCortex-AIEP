use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use aiep_drone::{validate_dna, DroneCmd, DroneDna, DroneEngine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-dream — AIEP v0.2 Colony Nurse / Dreamer
Domain: dream | Runs while your Mac is idle (or on demand) to replay failed logs, dedup/tighten .mai models, and promote proven probation drones to active.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:          { "cmd":"info" }
- status:        { "cmd":"status" }
- review_failed: { "cmd":"review_failed", "limit":20 }

Write:
- promote:       { "cmd":"promote", "drone":"notes", "all":false, "dry_run":false }
- tighten:       { "cmd":"tighten", "drone":"notes", "steps":500 }
- dream:         { "cmd":"dream", "min_idle_secs":0, "promote_probation":true, "tighten_models":false, "max_retrain":2 }
- nl:            { "cmd":"nl", "text":"dream now and promote proven drones" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DreamScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_limit() -> usize {
    20
}

fn default_steps() -> usize {
    500
}

fn default_true() -> bool {
    true
}

fn default_max_retrain() -> usize {
    2
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DreamCmd {
    Info,
    Status,
    ReviewFailed {
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Promote {
        #[serde(default)]
        drone: Option<String>,
        #[serde(default)]
        all: bool,
        #[serde(default)]
        dry_run: bool,
    },
    Tighten {
        drone: String,
        #[serde(default = "default_steps")]
        steps: usize,
    },
    Dream {
        #[serde(default)]
        min_idle_secs: u64,
        #[serde(default = "default_true")]
        promote_probation: bool,
        #[serde(default)]
        tighten_models: bool,
        #[serde(default = "default_max_retrain")]
        max_retrain: usize,
        #[serde(default = "default_steps")]
        steps: usize,
    },
    Nl {
        text: String,
    },
}

pub struct DreamEngine {
    root_dir: PathBuf,
    registry_dir: PathBuf,
    audit_log: PathBuf,
    flywheel_dir: PathBuf,
    mem_path: PathBuf,
    micro_ai_bin: PathBuf,
    cycles: usize,
    last_dream: Option<Value>,
}

impl Default for DreamEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl DreamEngine {
    pub fn from_env() -> Self {
        let root_dir = std::env::var("AIEP_SWARM_ROOT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm")
            });

        let registry_dir = std::env::var("AIEP_REGISTRY_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("registry"));

        let audit_log = root_dir.join("audit.jsonl");
        let flywheel_dir = root_dir.join("flywheel_logs");

        let mem_path = std::env::var("AIEP_MEM_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join(".config/aiep-swarm/memory.jsonl"))
                    .unwrap_or_else(|_| PathBuf::from("memory.jsonl"))
            });

        let micro_ai_bin = std::env::var("AIEP_MICRO_AI_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/micro-ai")
            });

        Self {
            root_dir,
            registry_dir,
            audit_log,
            flywheel_dir,
            mem_path,
            micro_ai_bin,
            cycles: 0,
            last_dream: None,
        }
    }

    pub fn with_paths(
        root_dir: PathBuf,
        registry_dir: PathBuf,
        audit_log: PathBuf,
        mem_path: PathBuf,
        micro_ai_bin: PathBuf,
    ) -> Self {
        let flywheel_dir = root_dir.join("flywheel_logs");
        Self {
            root_dir,
            registry_dir,
            audit_log,
            flywheel_dir,
            mem_path,
            micro_ai_bin,
            cycles: 0,
            last_dream: None,
        }
    }

    fn list_probation_and_active(&self) -> (Vec<String>, Vec<String>) {
        let mut probation = Vec::new();
        let mut active = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.registry_dir) {
            for ent in entries.flatten() {
                let dir = ent.path();
                if !dir.is_dir() || !dir.join("dna.json").is_file() {
                    continue;
                }
                let Some(slug) = dir.file_name().and_then(|s| s.to_str()).map(String::from) else {
                    continue;
                };
                let spec_path = dir.join("specialists").join(format!("{slug}.json"));
                let mat = fs::read_to_string(&spec_path)
                    .ok()
                    .and_then(|r| serde_json::from_str::<Value>(&r).ok())
                    .and_then(|v| v.get("maturity").and_then(Value::as_str).map(String::from))
                    .unwrap_or_else(|| "probation".to_string());
                if mat.eq_ignore_ascii_case("active") {
                    active.push(slug);
                } else {
                    probation.push(slug);
                }
            }
        }
        probation.sort();
        active.sort();
        (probation, active)
    }

    fn exec_status(&self) -> Value {
        let (probation, active) = self.list_probation_and_active();
        let idle_secs = macos_idle_secs();
        let failed_count = read_failed_audit_entries(&self.audit_log, 200).len();
        json!({
            "os": std::env::consts::OS,
            "idle_secs": idle_secs,
            "probation_drones": probation,
            "probation_count": probation.len(),
            "active_drones": active,
            "active_count": active.len(),
            "recent_audit_failures": failed_count,
            "dream_cycles_run": self.cycles,
        })
    }

    fn verify_drone_for_promotion(&self, slug: &str) -> Result<usize, String> {
        let dna_path = self.registry_dir.join(slug).join("dna.json");
        let raw = fs::read_to_string(&dna_path).map_err(|e| format!("read dna.json: {e}"))?;
        let dna: DroneDna = serde_json::from_str(&raw).map_err(|e| format!("parse dna.json: {e}"))?;
        validate_dna(&dna)?;

        let mut eng = DroneEngine::from_dna(dna.clone())?;
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .map_err(|e| format!("conformance failed: {e}"))?;

        for act in &dna.actions {
            let res = eng
                .exec_command(DroneCmd::Run {
                    action: act.name.clone(),
                    arg: Some("nurse_check".to_string()),
                    dry_run: true,
                })
                .map_err(|e| format!("dry_run '{}' failed: {}", act.name, e.message))?;
            if res
                .get("script")
                .and_then(Value::as_str)
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
            {
                return Err(format!("action '{}' rendered empty script", act.name));
            }
        }
        Ok(dna.actions.len())
    }

    fn exec_promote(
        &self,
        drone: Option<&str>,
        all: bool,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        let (probation, _) = self.list_probation_and_active();
        let targets: Vec<String> = if let Some(name) = drone {
            vec![name.trim().to_ascii_lowercase()]
        } else if all {
            probation
        } else {
            return Err(EngineError::invalid(
                "specify `drone` name or set `all: true`",
            ));
        };

        let mut promoted = Vec::new();
        let mut rejected = Vec::new();

        for slug in targets {
            let spec_path = self
                .registry_dir
                .join(&slug)
                .join("specialists")
                .join(format!("{slug}.json"));
            if !spec_path.is_file() {
                rejected.push(json!({ "drone": slug, "reason": "specialist json not found" }));
                continue;
            }
            match self.verify_drone_for_promotion(&slug) {
                Ok(actions_ok) => {
                    if !dry_run {
                        let raw = fs::read_to_string(&spec_path)
                            .map_err(|e| EngineError::io(e.to_string()))?;
                        let mut val: Value = serde_json::from_str(&raw)
                            .map_err(|e| EngineError::invalid(e.to_string()))?;
                        val["maturity"] = json!("active");
                        fs::write(
                            &spec_path,
                            serde_json::to_string_pretty(&val).unwrap(),
                        )
                        .map_err(|e| EngineError::io(e.to_string()))?;
                    }
                    promoted.push(json!({
                        "drone": slug,
                        "maturity": if dry_run { "probation (dry_run)" } else { "active" },
                        "actions_verified": actions_ok,
                    }));
                }
                Err(reason) => {
                    rejected.push(json!({ "drone": slug, "reason": reason }));
                }
            }
        }

        Ok(json!({
            "dry_run": dry_run,
            "promoted_count": promoted.len(),
            "rejected_count": rejected.len(),
            "promoted": promoted,
            "rejected": rejected,
        }))
    }

    fn exec_tighten(&self, drone: &str, steps: usize) -> Result<Value, EngineError> {
        let slug = drone.trim().to_ascii_lowercase();
        let spec_dir = self.registry_dir.join(&slug).join("specialists");
        let tsv_path = spec_dir.join(format!("{slug}.tsv"));
        let mai_path = spec_dir.join(format!("{slug}.mai"));
        if !tsv_path.is_file() {
            return Err(EngineError::not_found(format!(
                "training dataset not found: {}",
                tsv_path.display()
            )));
        }
        let (before, after) = dedup_tsv(&tsv_path)?;
        if !self.micro_ai_bin.is_file() {
            return Err(EngineError::not_found(format!(
                "micro-ai binary not found at {}",
                self.micro_ai_bin.display()
            )));
        }
        train_and_quantize(&self.micro_ai_bin, &tsv_path, &mai_path, steps)?;
        let size_bytes = fs::metadata(&mai_path).map(|m| m.len()).unwrap_or(0);
        Ok(json!({
            "drone": slug,
            "tsv_rows_before": before,
            "tsv_rows_after_dedup": after,
            "steps": steps,
            "model_path": mai_path.to_string_lossy(),
            "model_bytes": size_bytes,
            "tightened": true,
        }))
    }

    fn exec_dream(
        &mut self,
        min_idle_secs: u64,
        promote_probation: bool,
        tighten_models: bool,
        max_retrain: usize,
        steps: usize,
    ) -> Result<Value, EngineError> {
        let idle = macos_idle_secs();
        if min_idle_secs > 0 {
            if let Some(actual) = idle {
                if actual < min_idle_secs {
                    return Ok(json!({
                        "skipped": true,
                        "reason": format!("system active (idle {actual}s < required {min_idle_secs}s)"),
                        "idle_secs": actual,
                    }));
                }
            }
        }

        // 1. Replay & summarize recent failures from audit.jsonl
        let failures = read_failed_audit_entries(&self.audit_log, 25);

        // 2. Deduplicate any flywheel logs
        let mut deduped_logs = 0usize;
        if let Ok(entries) = fs::read_dir(&self.flywheel_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) == Some("tsv") {
                    if dedup_tsv(&p).is_ok() {
                        deduped_logs += 1;
                    }
                }
            }
        }

        // 3. Promote proven probation drones to active
        let promotion_report = if promote_probation {
            self.exec_promote(None, true, false)?
        } else {
            json!({ "promoted_count": 0, "promoted": [], "rejected": [] })
        };

        // 4. Optionally tighten up to `max_retrain` drone models
        let mut tightened = Vec::new();
        if tighten_models && self.micro_ai_bin.is_file() {
            let (_, active) = self.list_probation_and_active();
            for slug in active.into_iter().take(max_retrain) {
                if let Ok(rep) = self.exec_tighten(&slug, steps) {
                    tightened.push(rep);
                }
            }
        }

        self.cycles += 1;
        let report = json!({
            "dream_cycle": self.cycles,
            "idle_secs": idle,
            "audit_failures_reviewed": failures.len(),
            "flywheel_logs_deduped": deduped_logs,
            "promoted_count": promotion_report["promoted_count"],
            "promoted": promotion_report["promoted"],
            "rejected": promotion_report["rejected"],
            "models_tightened": tightened.len(),
            "tightened": tightened,
        });
        let _ = self.log_dream_memory(&report);
        self.last_dream = Some(report.clone());
        Ok(report)
    }

    fn log_dream_memory(&self, report: &Value) -> Result<(), String> {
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
            "id": format!("bc_dream_{now}"),
            "key": format!("dream.cycle.{}", self.cycles),
            "value": {
                "promoted_count": report["promoted_count"],
                "models_tightened": report["models_tightened"],
                "audit_failures_reviewed": report["audit_failures_reviewed"],
            },
            "tags": ["dream", "nurse", "maintenance"],
            "source": "aiep-dream",
            "strength": 1.2,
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

        if low.contains("status") || low.contains("idle") && !low.contains("dream") {
            return Ok(self.exec_status());
        }
        if low.contains("review failed") || low.contains("failed log") || low.contains("replay failed") {
            let fails = read_failed_audit_entries(&self.audit_log, 20);
            return Ok(json!({ "failed_count": fails.len(), "failures": fails }));
        }
        if low.starts_with("tighten ") || low.contains("retrain drone ") {
            let target = trimmed
                .split_whitespace()
                .last()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            if !target.is_empty() {
                return self.exec_tighten(target, default_steps());
            }
        }
        if low.starts_with("promote ") {
            if low.contains("all") || low.contains("probation") {
                return self.exec_promote(None, true, low.contains("dry"));
            }
            let target = trimmed
                .split_whitespace()
                .last()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            if !target.is_empty() {
                return self.exec_promote(Some(target), false, low.contains("dry"));
            }
        }

        let tighten = low.contains("tighten") || low.contains("retrain") || low.contains("deep");
        let min_idle = if low.contains("when idle") || low.contains("if idle") {
            120
        } else {
            0
        };
        self.exec_dream(min_idle, true, tighten, default_max_retrain(), default_steps())
    }
}

fn macos_idle_secs() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("/usr/sbin/ioreg")
            .args(["-c", "IOHIDSystem"])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if line.contains("HIDIdleTime") {
                if let Some(num) = line.split('=').nth(1) {
                    if let Ok(ns) = num.trim().parse::<u64>() {
                        return Some(ns / 1_000_000_000);
                    }
                }
            }
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn read_failed_audit_entries(path: &Path, limit: usize) -> Vec<Value> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut fails = Vec::new();
    for line in raw.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("ok").and_then(Value::as_bool) == Some(false) {
            fails.push(json!({
                "prompt": v.get("prompt").cloned().unwrap_or(Value::Null),
                "ts_ms": v.get("ts_ms").cloned().unwrap_or(Value::Null),
                "steps": v.get("steps").cloned().unwrap_or(Value::Null),
            }));
            if fails.len() >= limit {
                break;
            }
        }
    }
    fails
}

fn dedup_tsv(path: &Path) -> Result<(usize, usize), EngineError> {
    let raw = fs::read_to_string(path)
        .map_err(|e| EngineError::io(format!("read {}: {e}", path.display())))?;
    let mut seen = BTreeSet::new();
    let mut kept = Vec::new();
    let mut before = 0usize;
    for line in raw.lines() {
        if !line.contains('\t') {
            continue;
        }
        before += 1;
        if seen.insert(line.to_string()) {
            kept.push(line);
        }
    }
    let after = kept.len();
    let mut out = kept.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    fs::write(path, out).map_err(|e| EngineError::io(format!("write {}: {e}", path.display())))?;
    Ok((before, after))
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

impl AiEngine for DreamEngine {
    type Scene = DreamScene;
    type Command = DreamCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-dream",
            env!("CARGO_PKG_VERSION"),
            "dream",
            "Colony Nurse / Dreamer: replays failed logs while idle, tightens .mai models, and promotes proven probation drones to active",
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
            DreamCmd::Info => Ok(json!({
                "engine": "aiep-dream",
                "root_dir": self.root_dir.to_string_lossy(),
                "registry_dir": self.registry_dir.to_string_lossy(),
                "cycles": self.cycles,
            })),
            DreamCmd::Status => Ok(self.exec_status()),
            DreamCmd::ReviewFailed { limit } => {
                let fails = read_failed_audit_entries(&self.audit_log, limit);
                Ok(json!({ "failed_count": fails.len(), "failures": fails }))
            }
            DreamCmd::Promote {
                drone,
                all,
                dry_run,
            } => self.exec_promote(drone.as_deref(), all, dry_run),
            DreamCmd::Tighten { drone, steps } => self.exec_tighten(&drone, steps),
            DreamCmd::Dream {
                min_idle_secs,
                promote_probation,
                tighten_models,
                max_retrain,
                steps,
            } => self.exec_dream(
                min_idle_secs,
                promote_probation,
                tighten_models,
                max_retrain,
                steps,
            ),
            DreamCmd::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "dream".to_string(),
            summary: json!({
                "cycles": self.cycles,
                "last_dream": self.last_dream,
            }),
            nodes: vec![NodeReport {
                id: "dream".to_string(),
                kind: "nurse".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "cycles": self.cycles }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&self.exec_status())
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
        let mut eng = DreamEngine::from_env();
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-dream must conform to AIEP v0.2");
    }

    #[test]
    fn promotes_verified_probation_drone_to_active() {
        let tmp = std::env::temp_dir().join("aiep_dream_test_reg");
        let _ = fs::remove_dir_all(&tmp);
        let reg = tmp.join("registry");
        let spec_dir = reg.join("demo/specialists");
        fs::create_dir_all(&spec_dir).unwrap();
        let dna = DroneDna::default();
        fs::write(
            reg.join("demo/dna.json"),
            serde_json::to_string_pretty(&dna).unwrap(),
        )
        .unwrap();
        fs::write(
            spec_dir.join("demo.json"),
            r#"{"maturity":"probation","enabled":true}"#,
        )
        .unwrap();

        let mut nurse = DreamEngine::with_paths(
            tmp.clone(),
            reg.clone(),
            tmp.join("audit.jsonl"),
            tmp.join("memory.jsonl"),
            PathBuf::from("/nonexistent/micro-ai"),
        );
        let rep = nurse
            .exec_command(DreamCmd::Dream {
                min_idle_secs: 0,
                promote_probation: true,
                tighten_models: false,
                max_retrain: 1,
                steps: 100,
            })
            .unwrap();
        assert_eq!(rep["promoted_count"], 1);
        let updated: Value =
            serde_json::from_str(&fs::read_to_string(spec_dir.join("demo.json")).unwrap()).unwrap();
        assert_eq!(updated["maturity"], "active");
        let _ = fs::remove_dir_all(&tmp);
    }
}
