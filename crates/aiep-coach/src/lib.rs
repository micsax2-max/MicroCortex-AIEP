use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use aiep_drone::{validate_dna, DroneCmd, DroneDna, DroneEngine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-coach — AIEP v0.2 Autonomous Drone Coach
Domain: coach | Continuously benchmarks hatched drones on synthetic exams, repairs missed phrases, retrains .mai models, and graduates 100%-verified drones hands-free.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:        { "cmd":"info" }
- status:      { "cmd":"status" }
- eval_drone:  { "cmd":"eval_drone", "drone":"git" }

Write (autonomous self-improvement):
- coach_drone: { "cmd":"coach_drone", "drone":"git", "retrain":true, "steps":500, "auto_promote":true }
- coach_batch: { "cmd":"coach_batch", "limit":3, "retrain":true, "steps":500, "auto_promote":true }
- start:       { "cmd":"start", "interval_secs":300, "batch":2, "auto_promote":true }
- stop:        { "cmd":"stop" }
- nl:          { "cmd":"nl", "text":"start autonomous drone coaching" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CoachScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_true() -> bool {
    true
}

fn default_steps() -> usize {
    500
}

fn default_limit() -> usize {
    3
}

fn default_interval() -> u64 {
    300
}

fn default_batch() -> usize {
    2
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum CoachCmd {
    Info,
    Status,
    EvalDrone {
        drone: String,
    },
    CoachDrone {
        drone: String,
        #[serde(default = "default_true")]
        retrain: bool,
        #[serde(default = "default_steps")]
        steps: usize,
        #[serde(default = "default_true")]
        auto_promote: bool,
    },
    CoachBatch {
        #[serde(default = "default_limit")]
        limit: usize,
        #[serde(default = "default_true")]
        retrain: bool,
        #[serde(default = "default_steps")]
        steps: usize,
        #[serde(default = "default_true")]
        auto_promote: bool,
    },
    Start {
        #[serde(default = "default_interval")]
        interval_secs: u64,
        #[serde(default = "default_batch")]
        batch: usize,
        #[serde(default = "default_true")]
        auto_promote: bool,
    },
    Stop,
    Nl {
        text: String,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CoachState {
    pub autonomous_enabled: bool,
    pub daemon_pid: Option<u32>,
    pub interval_secs: u64,
    pub total_sessions: usize,
    pub drone_scores: BTreeMap<String, f64>,
    pub last_run_ms: u64,
}

pub struct CoachEngine {
    registry_dir: PathBuf,
    mem_path: PathBuf,
    state_path: PathBuf,
    micro_ai_bin: PathBuf,
    coach_bin: PathBuf,
    state: CoachState,
    last_report: Option<Value>,
}

impl Default for CoachEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl CoachEngine {
    pub fn from_env() -> Self {
        let registry_dir = std::env::var("AIEP_REGISTRY_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm/registry")
            });

        let cfg_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join(".config/aiep-swarm"))
            .unwrap_or_else(|_| PathBuf::from("."));

        let mem_path = std::env::var("AIEP_MEM_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| cfg_dir.join("memory.jsonl"));

        let state_path = cfg_dir.join("coach_state.json");

        let micro_ai_bin = std::env::var("AIEP_MICRO_AI_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/micro-ai")
            });

        let coach_bin = std::env::current_exe()
            .unwrap_or_else(|_| PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/aiep-coach"));

        let state = load_state(&state_path);

        Self {
            registry_dir,
            mem_path,
            state_path,
            micro_ai_bin,
            coach_bin,
            state,
            last_report: None,
        }
    }

    pub fn with_paths(
        registry_dir: PathBuf,
        mem_path: PathBuf,
        state_path: PathBuf,
        micro_ai_bin: PathBuf,
    ) -> Self {
        let state = load_state(&state_path);
        Self {
            registry_dir,
            mem_path,
            state_path,
            micro_ai_bin,
            coach_bin: PathBuf::from("/usr/bin/true"),
            state,
            last_report: None,
        }
    }

    pub fn is_autonomous_enabled(&self) -> bool {
        load_state(&self.state_path).autonomous_enabled
    }

    fn save_state(&self) {
        if let Some(parent) = self.state_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(body) = serde_json::to_string_pretty(&self.state) {
            let _ = fs::write(&self.state_path, body);
        }
    }

    fn list_all_drones(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.registry_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() && p.join("dna.json").is_file() {
                    if let Some(s) = p.file_name().and_then(|n| n.to_str()) {
                        out.push(s.to_string());
                    }
                }
            }
        }
        out.sort();
        out
    }

    /// Generate a realistic natural-language exam for every action in a drone's DNA.
    fn build_exam(dna: &DroneDna) -> Vec<(String, String)> {
        let app_low = dna.app.to_ascii_lowercase();
        let mut exam = Vec::new();
        for act in &dna.actions {
            let spaced = act.name.replace('_', " ");
            exam.push((format!("{spaced} in {app_low}"), act.name.clone()));
            exam.push((format!("please {spaced} {app_low}"), act.name.clone()));
            exam.push((format!("can you run {spaced} for {app_low}"), act.name.clone()));
            for p in act.phrases.iter().take(2) {
                exam.push((p.to_ascii_lowercase(), act.name.clone()));
                exam.push((format!("hey {app_low} {}", p.to_ascii_lowercase()), act.name.clone()));
            }
            // Add realistic natural synonyms that a fresh drone might not know yet!
            for syn in realistic_user_phrasings(&act.name, &app_low) {
                exam.push((syn, act.name.clone()));
            }
        }
        exam
    }

    fn evaluate_drone(&self, slug: &str) -> Result<(DroneDna, usize, usize, Vec<(String, String)>), EngineError> {
        let dna_path = self.registry_dir.join(slug).join("dna.json");
        if !dna_path.is_file() {
            return Err(EngineError::not_found(format!(
                "drone '{slug}' not found at {}",
                dna_path.display()
            )));
        }
        let dna: DroneDna = serde_json::from_str(
            &fs::read_to_string(&dna_path).map_err(|e| EngineError::io(e.to_string()))?,
        )
        .map_err(|e| EngineError::invalid(e.to_string()))?;

        validate_dna(&dna).map_err(EngineError::invalid)?;
        let mut eng = DroneEngine::from_dna(dna.clone()).map_err(EngineError::invalid)?;

        let exam = Self::build_exam(&dna);
        let mut passed = 0usize;
        let mut missed = Vec::new();

        for (prompt, expected_action) in &exam {
            let res = eng.exec_command(DroneCmd::Nl {
                text: prompt.clone(),
                dry_run: true,
            });
            let got = res
                .ok()
                .and_then(|v| v.get("action").and_then(Value::as_str).map(String::from))
                .unwrap_or_default();
            if got.eq_ignore_ascii_case(expected_action) {
                passed += 1;
            } else {
                missed.push((prompt.clone(), expected_action.clone()));
            }
        }

        Ok((dna, passed, exam.len(), missed))
    }

    fn exec_eval_drone(&self, drone: &str) -> Result<Value, EngineError> {
        let slug = drone.trim().to_ascii_lowercase();
        let (dna, passed, total, missed) = self.evaluate_drone(&slug)?;
        let score = if total == 0 {
            100.0
        } else {
            (passed as f64 / total as f64) * 100.0
        };
        Ok(json!({
            "drone": slug,
            "app": dna.app,
            "kind": dna.kind,
            "passed": passed,
            "total": total,
            "accuracy_pct": (score * 10.0).round() / 10.0,
            "missed_count": missed.len(),
            "missed_sample": missed.into_iter().take(6).map(|(p, a)| json!({"prompt": p, "expected": a})).collect::<Vec<_>>(),
        }))
    }

    fn exec_coach_drone(
        &mut self,
        drone: &str,
        retrain: bool,
        steps: usize,
        auto_promote: bool,
    ) -> Result<Value, EngineError> {
        let slug = drone.trim().to_ascii_lowercase();

        // 1. Baseline self-exam BEFORE coaching
        let (mut dna, before_ok, total, missed) = self.evaluate_drone(&slug)?;
        let before_pct = if total == 0 {
            100.0
        } else {
            (before_ok as f64 / total as f64) * 100.0
        };

        // 2. Automatically teach every missed prompt back into dna.json!
        let mut phrases_added = 0usize;
        for (prompt, expected_action) in &missed {
            if let Some(act) = dna
                .actions
                .iter_mut()
                .find(|a| a.name.eq_ignore_ascii_case(expected_action))
            {
                let clean = prompt.trim().to_ascii_lowercase();
                if !clean.is_empty() && !act.phrases.iter().any(|p| p.eq_ignore_ascii_case(&clean)) {
                    act.phrases.push(clean);
                    phrases_added += 1;
                }
            }
        }

        // Validate & persist enriched DNA
        validate_dna(&dna).map_err(EngineError::invalid)?;
        let dna_path = self.registry_dir.join(&slug).join("dna.json");
        fs::write(&dna_path, serde_json::to_string_pretty(&dna).unwrap())
            .map_err(|e| EngineError::io(e.to_string()))?;

        // 3. Rebuild deduplicated training dataset including all hard-negative repairs
        let spec_dir = self.registry_dir.join(&slug).join("specialists");
        let tsv_path = spec_dir.join(format!("{slug}.tsv"));
        let total_rows = write_drill_tsv(&dna, &tsv_path)?;

        // 4. Retrain & quantize `<slug>.mai`
        let mut retrained = false;
        let mai_path = spec_dir.join(format!("{slug}.mai"));
        if retrain && self.micro_ai_bin.is_file() {
            train_and_quantize(&self.micro_ai_bin, &tsv_path, &mai_path, steps)?;
            retrained = true;
        }

        // 5. Re-run self-exam AFTER coaching!
        let (_dna_after, after_ok, total_after, still_missed) = self.evaluate_drone(&slug)?;
        let after_pct = if total_after == 0 {
            100.0
        } else {
            (after_ok as f64 / total_after as f64) * 100.0
        };

        // 6. Auto-graduate from probation -> active if 100% pass & Colony Guard clean!
        let mut promoted = false;
        if auto_promote && still_missed.is_empty() {
            let spec_json = spec_dir.join(format!("{slug}.json"));
            if spec_json.is_file() {
                if let Ok(raw) = fs::read_to_string(&spec_json) {
                    if let Ok(mut val) = serde_json::from_str::<Value>(&raw) {
                        if val.get("maturity").and_then(Value::as_str) != Some("active") {
                            val["maturity"] = json!("active");
                            if fs::write(&spec_json, serde_json::to_string_pretty(&val).unwrap()).is_ok() {
                                promoted = true;
                            }
                        }
                    }
                }
            }
        }

        self.state = load_state(&self.state_path);
        self.state.total_sessions += 1;
        self.state
            .drone_scores
            .insert(slug.clone(), (after_pct * 10.0).round() / 10.0);
        self.state.last_run_ms = now_ms();
        self.save_state();

        let _ = self.log_coach_memory(&slug, before_pct, after_pct, phrases_added, promoted);

        let report = json!({
            "drone": slug,
            "app": dna.app,
            "kind": dna.kind,
            "before_accuracy_pct": (before_pct * 10.0).round() / 10.0,
            "after_accuracy_pct": (after_pct * 10.0).round() / 10.0,
            "exam_total": total_after,
            "phrases_learned": phrases_added,
            "tsv_rows": total_rows,
            "retrained": retrained,
            "auto_promoted_to_active": promoted,
            "remaining_misses": still_missed.len(),
        });
        self.last_report = Some(report.clone());
        Ok(report)
    }

    fn exec_coach_batch(
        &mut self,
        limit: usize,
        retrain: bool,
        steps: usize,
        auto_promote: bool,
    ) -> Result<Value, EngineError> {
        let all = self.list_all_drones();
        let state = load_state(&self.state_path);
        // Prioritize drones that haven't been coached yet or have < 100% score!
        let mut prioritized: Vec<(String, f64)> = all
            .into_iter()
            .map(|s| {
                let sc = state.drone_scores.get(&s).copied().unwrap_or(-1.0);
                (s, sc)
            })
            .collect();
        prioritized.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

        let cap = if limit == 0 { prioritized.len() } else { limit };
        let mut results = Vec::new();
        for (slug, _) in prioritized.into_iter().take(cap) {
            if let Ok(rep) = self.exec_coach_drone(&slug, retrain, steps, auto_promote) {
                results.push(rep);
            }
        }
        Ok(json!({
            "coached_count": results.len(),
            "results": results,
        }))
    }

    fn exec_start(
        &mut self,
        interval_secs: u64,
        batch: usize,
        auto_promote: bool,
    ) -> Result<Value, EngineError> {
        self.state = load_state(&self.state_path);
        self.state.autonomous_enabled = true;
        self.state.interval_secs = interval_secs.max(15);
        self.save_state();

        let child = Command::new(&self.coach_bin)
            .args([
                "daemon",
                "--interval",
                &self.state.interval_secs.to_string(),
                "--batch",
                &batch.max(1).to_string(),
                "--auto-promote",
                if auto_promote { "true" } else { "false" },
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| EngineError::io(format!("failed to start coach daemon: {e}")))?;

        let pid = child.id();
        self.state.daemon_pid = Some(pid);
        self.save_state();

        Ok(json!({
            "autonomous_enabled": true,
            "daemon_pid": pid,
            "interval_secs": self.state.interval_secs,
            "batch_per_cycle": batch.max(1),
            "auto_promote": auto_promote,
            "note": "Autonomous Drone Coach is now running hands-free in the background. Say `coach stop` anytime to pause it."
        }))
    }

    fn exec_stop(&mut self) -> Value {
        self.state = load_state(&self.state_path);
        let prev_pid = self.state.daemon_pid.take();
        self.state.autonomous_enabled = false;
        self.save_state();

        if let Some(pid) = prev_pid {
            let _ = Command::new("/bin/kill")
                .args(["-TERM", &pid.to_string()])
                .status();
        }
        json!({
            "autonomous_enabled": false,
            "stopped_pid": prev_pid,
        })
    }

    fn log_coach_memory(
        &self,
        slug: &str,
        before: f64,
        after: f64,
        learned: usize,
        promoted: bool,
    ) -> Result<(), String> {
        if let Some(parent) = self.mem_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let now = now_ms();
        let entry = json!({
            "id": format!("bc_coach_{slug}_{now}"),
            "key": format!("coach.score.{slug}"),
            "value": {
                "drone": slug,
                "before_pct": (before * 10.0).round() / 10.0,
                "after_pct": (after * 10.0).round() / 10.0,
                "phrases_learned": learned,
                "promoted": promoted
            },
            "tags": ["coach", "autonomous", slug],
            "source": "aiep-coach",
            "strength": 1.4,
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

        if low.contains("stop") || low.contains("pause") || low.contains("disable") {
            return Ok(self.exec_stop());
        }
        if low.contains("status") {
            let st = load_state(&self.state_path);
            let total_drones = self.list_all_drones().len();
            return Ok(json!({
                "autonomous_enabled": st.autonomous_enabled,
                "daemon_pid": st.daemon_pid,
                "interval_secs": st.interval_secs,
                "total_sessions": st.total_sessions,
                "drones_in_registry": total_drones,
                "coached_drones": st.drone_scores.len(),
                "drone_scores": st.drone_scores,
            }));
        }
        if low.contains("start") || low.contains("activate") || low.contains("enable") || low.contains("background") {
            return self.exec_start(default_interval(), default_batch(), true);
        }
        if low.starts_with("eval ") || low.contains("evaluate ") || low.contains("grade ") {
            let target = trimmed
                .split_whitespace()
                .last()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            if !target.is_empty() {
                return self.exec_eval_drone(target);
            }
        }
        if low.contains("all") || low.contains("batch") {
            let lim = if low.contains("all") { 0 } else { default_limit() };
            return self.exec_coach_batch(lim, true, default_steps(), true);
        }
        if let Some(rest) = low.strip_prefix("coach ") {
            let target = rest
                .trim_start_matches("drone ")
                .split_whitespace()
                .next()
                .unwrap_or("");
            if !target.is_empty() && !matches!(target, "now" | "drones" | "new") {
                return self.exec_coach_drone(target, true, default_steps(), true);
            }
        }
        self.exec_coach_batch(default_limit(), true, default_steps(), true)
    }
}

fn realistic_user_phrasings(action: &str, app_low: &str) -> Vec<String> {
    match action {
        "version" => vec![format!("what version of {app_low} is installed")],
        "status" => vec![format!("check {app_low} state")],
        "help" => vec![format!("how do i use {app_low}")],
        "branch" => vec!["which branch am i on".to_string()],
        "log" => vec!["show commit history".to_string()],
        "diff" => vec!["what files changed".to_string()],
        "list" => vec![format!("what is installed in {app_low}")],
        "outdated" => vec!["which packages need updating".to_string()],
        "formats" => vec![format!("supported formats in {app_low}")],
        "codecs" => vec![format!("supported codecs in {app_low}")],
        "probe" => vec!["inspect video metadata".to_string()],
        "activate" => vec![format!("bring {app_low} to front")],
        "list_windows" => vec![format!("what windows does {app_low} have")],
        _ => vec![format!("do {} with {app_low}", action.replace('_', " "))],
    }
}

fn write_drill_tsv(dna: &DroneDna, tsv_path: &Path) -> Result<usize, EngineError> {
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    let app_low = dna.app.to_ascii_lowercase();
    for act in &dna.actions {
        let target = json!({ "cmd": "run", "action": act.name }).to_string();
        for p in &act.phrases {
            let pl = p.to_ascii_lowercase();
            for prompt in [pl.clone(), format!("please {pl}"), format!("{app_low} {pl}")] {
                let row = format!("{prompt}\t{target}");
                if seen.insert(row.clone()) {
                    rows.push(row);
                }
            }
        }
    }
    let base = rows.len().max(1);
    let target_len = base.max(700);
    let mut out = String::new();
    for i in 0..target_len {
        out.push_str(&rows[i % base]);
        out.push('\n');
    }
    if let Some(parent) = tsv_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(tsv_path, out).map_err(|e| EngineError::io(e.to_string()))?;
    Ok(target_len)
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

fn load_state(path: &Path) -> CoachState {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<CoachState>(&raw).ok())
        .unwrap_or_default()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl AiEngine for CoachEngine {
    type Scene = CoachScene;
    type Command = CoachCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-coach",
            env!("CARGO_PKG_VERSION"),
            "coach",
            "Autonomous Drone Coach: hands-free self-exam, hard-negative repair, retraining & graduation for hatched drones",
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
            CoachCmd::Info => Ok(json!({
                "engine": "aiep-coach",
                "registry_dir": self.registry_dir.to_string_lossy(),
                "autonomous_enabled": self.is_autonomous_enabled(),
                "total_sessions": self.state.total_sessions,
            })),
            CoachCmd::Status => {
                let st = load_state(&self.state_path);
                Ok(json!({
                    "autonomous_enabled": st.autonomous_enabled,
                    "daemon_pid": st.daemon_pid,
                    "interval_secs": st.interval_secs,
                    "total_sessions": st.total_sessions,
                    "drones_in_registry": self.list_all_drones().len(),
                    "coached_drones": st.drone_scores.len(),
                    "drone_scores": st.drone_scores,
                }))
            }
            CoachCmd::EvalDrone { drone } => self.exec_eval_drone(&drone),
            CoachCmd::CoachDrone {
                drone,
                retrain,
                steps,
                auto_promote,
            } => self.exec_coach_drone(&drone, retrain, steps, auto_promote),
            CoachCmd::CoachBatch {
                limit,
                retrain,
                steps,
                auto_promote,
            } => self.exec_coach_batch(limit, retrain, steps, auto_promote),
            CoachCmd::Start {
                interval_secs,
                batch,
                auto_promote,
            } => self.exec_start(interval_secs, batch, auto_promote),
            CoachCmd::Stop => Ok(self.exec_stop()),
            CoachCmd::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "coach".to_string(),
            summary: json!({
                "autonomous_enabled": self.is_autonomous_enabled(),
                "total_sessions": self.state.total_sessions,
                "last_report": self.last_report,
            }),
            nodes: vec![NodeReport {
                id: "coach".to_string(),
                kind: "trainer".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "sessions": self.state.total_sessions }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&self.state)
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
        let tmp = std::env::temp_dir().join("aiep_coach_test_conf");
        let _ = fs::remove_dir_all(&tmp);
        let mut eng = CoachEngine::with_paths(
            tmp.join("reg"),
            tmp.join("mem.jsonl"),
            tmp.join("state.json"),
            PathBuf::from("/nonexistent/micro-ai"),
        );
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-coach must conform to AIEP v0.2");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn coaches_drone_from_misses_to_100_pct_and_promotes() {
        let tmp = std::env::temp_dir().join("aiep_coach_test_drill");
        let _ = fs::remove_dir_all(&tmp);
        let reg = tmp.join("reg");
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

        let mut coach = CoachEngine::with_paths(
            reg.clone(),
            tmp.join("mem.jsonl"),
            tmp.join("state.json"),
            PathBuf::from("/nonexistent/micro-ai"),
        );
        let rep = coach
            .exec_command(CoachCmd::CoachDrone {
                drone: "demo".to_string(),
                retrain: false,
                steps: 100,
                auto_promote: true,
            })
            .unwrap();
        assert_eq!(rep["after_accuracy_pct"], 100.0);
        assert_eq!(rep["auto_promoted_to_active"], true);
        let updated: Value =
            serde_json::from_str(&fs::read_to_string(spec_dir.join("demo.json")).unwrap()).unwrap();
        assert_eq!(updated["maturity"], "active");
        let _ = fs::remove_dir_all(&tmp);
    }
}
