use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "DerivedData",
    "Pods",
    ".Trash",
    "Caches",
    "Cache",
    "__pycache__",
    ".venv",
    ".cargo",
    ".rustup",
    "cargo-targets",
];

const SCHEMA: &str = r#"# aiep-medic — AIEP v0.2 Colony Medic (Self-Healing Recovery Engine)
Domain: medic | Diagnoses why a file wasn't found/opened, runs fuzzy & unindexed recovery, and stores solutions.

## Scene (render)
{ "task": "find missing file", "error": "not found" }

## Commands (`cmd`)
Read-only:
- recall_solutions: { "cmd":"recall_solutions", "query":"aurora" }
- stats:            { "cmd":"stats" }

Write (stores learned solutions in memory):
- diagnose:         { "cmd":"diagnose", "engine":"find", "task":"find foo", "error":"no matches", "path":null }
- nl:               { "cmd":"nl", "text":"why couldn't we find foo.png" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct MedicScene {
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub error: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum MedicCommand {
    Diagnose {
        #[serde(default)]
        engine: String,
        task: String,
        #[serde(default)]
        error: String,
        #[serde(default)]
        path: Option<String>,
    },
    RecallSolutions {
        #[serde(default)]
        query: String,
    },
    Stats,
    Nl {
        text: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredSolution {
    pub id: String,
    pub key: String,
    pub value: Value,
    pub tags: Vec<String>,
    pub source: String,
    pub strength: f64,
    pub hits: u64,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub pinned: bool,
}

pub struct MedicEngine {
    mem_path: PathBuf,
    search_roots: Vec<PathBuf>,
    quarantine_dir: PathBuf,
    last_diagnosis: Option<Value>,
    solutions_stored: usize,
}

impl MedicEngine {
    pub fn open(mem_path: PathBuf, search_roots: Vec<PathBuf>, quarantine_dir: PathBuf) -> Self {
        Self {
            mem_path,
            search_roots,
            quarantine_dir,
            last_diagnosis: None,
            solutions_stored: 0,
        }
    }

    pub fn from_env() -> Self {
        let home = std::env::var("HOME").ok().map(PathBuf::from);
        let mem_path = std::env::var("AIEP_MEM_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                home.as_ref()
                    .map(|h| h.join(".config/aiep-swarm/memory.jsonl"))
                    .unwrap_or_else(|| PathBuf::from("memory.jsonl"))
            });

        let search_roots = if let Ok(raw) = std::env::var("AIEP_MEDIC_ROOTS") {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(expand_tilde)
                .collect()
        } else if let Some(ref h) = home {
            let candidates = [
                h.join("Downloads"),
                h.join("Desktop"),
                h.join("Documents"),
                h.join("Pictures"),
                h.join(".gemini/antigravity/scratch"),
                PathBuf::from("/tmp"),
            ];
            candidates.into_iter().filter(|p| p.is_dir()).collect()
        } else {
            vec![PathBuf::from("/tmp")]
        };

        let quarantine_dir = home
            .as_ref()
            .map(|h| h.join(".config/aiep-swarm/quarantine"))
            .unwrap_or_else(|| PathBuf::from("./quarantine"));

        Self::open(mem_path, search_roots, quarantine_dir)
    }

    fn diagnose(
        &mut self,
        engine: &str,
        task: &str,
        error: &str,
        explicit_path: Option<&str>,
    ) -> Result<Value, EngineError> {
        let mut reasons = Vec::new();
        let mut suggestions = Vec::new();
        let mut recovered_path: Option<String> = None;
        let mut candidates: Vec<(i64, String)> = Vec::new();
        let mut from_memory = false;

        let failure_class = classify_failure(engine, error, explicit_path);

        // Fast-path A: macOS / OS Permission error (never waste time scanning files!)
        if failure_class == "permission_denied" {
            let err_low = error.to_ascii_lowercase();
            let pane = if err_low.contains("screen") || err_low.contains("display") {
                "System Settings → Privacy & Security → Screen & System Audio Recording"
            } else if err_low.contains("assistive") || err_low.contains("accessibility") {
                "System Settings → Privacy & Security → Accessibility"
            } else {
                "System Settings → Privacy & Security → Automation"
            };
            reasons.push(format!("OS permission blocked '{engine}': {error}"));
            suggestions.push(format!("Enable permission for SwarmWidget / Terminal in {pane}"));
            let report = json!({
                "failure_class": failure_class,
                "recovered": false,
                "retry_recommended": false,
                "recovered_path": Value::Null,
                "from_memory": false,
                "stored_solution_key": Value::Null,
                "query": "",
                "reasons": reasons,
                "suggestions": suggestions,
                "candidates": [],
            });
            self.last_diagnosis = Some(report.clone());
            return Ok(report);
        }

        // Fast-path B: Target app not running / needs launch -> auto-heal by launching the app!
        if failure_class == "app_not_running" {
            let app_name = infer_app_name(engine, error);
            let mut launched = false;
            if let Some(ref app) = app_name {
                #[cfg(target_os = "macos")]
                {
                    if let Ok(status) = std::process::Command::new("/usr/bin/open")
                        .arg("-a")
                        .arg(app)
                        .status()
                    {
                        if status.success() {
                            std::thread::sleep(std::time::Duration::from_millis(450));
                            launched = true;
                        }
                    }
                }
                if launched {
                    reasons.push(format!("'{app}' was not running; auto-launched it for retry"));
                    suggestions.push(format!("retrying '{engine}' now that '{app}' is open"));
                } else {
                    reasons.push(format!("'{app}' appears closed or has no open document ({error})"));
                    suggestions.push(format!("Open '{app}' (with a document if editing) and retry"));
                }
            } else {
                reasons.push(format!("target app not running or no active document ({error})"));
                suggestions.push("Open the target application and retry".to_string());
            }
            let report = json!({
                "failure_class": failure_class,
                "recovered": launched,
                "auto_repaired": launched,
                "retry_recommended": launched,
                "repair_action": app_name.map(|a| format!("open -a {a}")),
                "recovered_path": Value::Null,
                "from_memory": false,
                "stored_solution_key": Value::Null,
                "query": "",
                "reasons": reasons,
                "suggestions": suggestions,
                "candidates": [],
            });
            self.last_diagnosis = Some(report.clone());
            return Ok(report);
        }

        // Fast-path C: Network / web / peer lookup failure (never scan local disk!)
        if failure_class == "network_error" {
            reasons.push(format!("network or web lookup failed for '{engine}': {error}"));
            suggestions.push("Check internet/LAN connectivity, try `google <topic>`, or run `ping peers`".to_string());
            let report = json!({
                "failure_class": failure_class,
                "recovered": false,
                "retry_recommended": false,
                "recovered_path": Value::Null,
                "from_memory": false,
                "stored_solution_key": Value::Null,
                "query": "",
                "reasons": reasons,
                "suggestions": suggestions,
                "candidates": [],
            });
            self.last_diagnosis = Some(report.clone());
            return Ok(report);
        }

        // Fast-path D: Invalid input / non-file command error (don't scan disk for JSON!)
        if failure_class == "invalid_command" {
            reasons.push(format!("command rejected by '{engine}': {error}"));
            suggestions.push("Rephrase the command or prefix with `plan:` to inspect how the swarm splits it".to_string());
            let report = json!({
                "failure_class": failure_class,
                "recovered": false,
                "retry_recommended": false,
                "recovered_path": Value::Null,
                "from_memory": false,
                "stored_solution_key": Value::Null,
                "query": "",
                "reasons": reasons,
                "suggestions": suggestions,
                "candidates": [],
            });
            self.last_diagnosis = Some(report.clone());
            return Ok(report);
        }

        let needle = extract_needle(task, explicit_path);

        // 1. Check stored Medic solutions in memory.jsonl first.
        if !needle.is_empty() {
            if let Some(prev) = self.find_stored_solution(&needle) {
                if let Some(p) = prev.value.get("recovered_path").and_then(Value::as_str) {
                    if Path::new(p).exists() {
                        recovered_path = Some(p.to_string());
                        from_memory = true;
                        reasons.push(format!(
                            "recalled previously learned solution from memory ({})",
                            prev.key
                        ));
                    }
                }
            }
        }

        // 2. If an explicit path failed, diagnose why (missing parent, quarantined, sibling typo).
        if let Some(raw_p) = explicit_path {
            let p = expand_tilde(raw_p);
            if p.exists() {
                reasons.push(format!("path '{}' exists; failure may be app/permission related ({error})", p.display()));
            } else {
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() && !parent.exists() {
                        reasons.push(format!("parent directory '{}' does not exist", parent.display()));
                        suggestions.push("check for typos in folder path or run `mkdir`".to_string());
                    } else if parent.is_dir() {
                        // Look for near-match siblings in the same directory.
                        if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                            let tokens = tokenize_needle(fname);
                            scan_dir_fuzzy(parent, 0, 1, &tokens, &mut candidates, 500);
                            if !candidates.is_empty() {
                                reasons.push(format!(
                                    "exact filename '{}' not in '{}', but similar sibling(s) exist",
                                    fname,
                                    parent.display()
                                ));
                            }
                        }
                    }
                }
            }
        }

        // 3. Check if the file was moved to quarantine by aiep-guard!
        if recovered_path.is_none() && !needle.is_empty() && self.quarantine_dir.is_dir() {
            let n_low = needle.to_ascii_lowercase();
            if let Ok(read) = fs::read_dir(&self.quarantine_dir) {
                for item in read.flatten() {
                    let name = item.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.contains(&n_low) {
                        reasons.push(format!(
                            "file matching '{}' is currently in QUARANTINE at {}",
                            needle,
                            item.path().display()
                        ));
                        suggestions.push("inspect quarantine reason.json before restoring".to_string());
                    }
                }
            }
        }

        // 4. Live unindexed + fuzzy search across user folders (handles stale index, missing root,
        //    underscores vs spaces, partial tokens, and 1-2 character typos).
        if recovered_path.is_none() && !needle.is_empty() {
            let tokens = tokenize_needle(&needle);
            let mut visited = 0usize;
            for root in &self.search_roots {
                if visited >= 15_000 {
                    break;
                }
                if root.is_dir() {
                    let before = candidates.len();
                    scan_dir_fuzzy(root, 0, 6, &tokens, &mut candidates, 15_000 - visited);
                    visited += (candidates.len() - before).max(1);
                }
            }
            candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            candidates.dedup_by(|a, b| a.1 == b.1);

            if let Some((best_score, best_path)) = candidates.first() {
                if *best_score >= 60 {
                    recovered_path = Some(best_path.clone());
                    reasons.push(format!(
                        "located via live unindexed/fuzzy scan (score={best_score}): file may have been added after last index or had a slight name mismatch"
                    ));
                    suggestions.push("run `@find reindex files` so future searches hit the 0ms index".to_string());
                } else {
                    reasons.push(format!(
                        "only weak fuzzy matches found (top score={best_score}) for '{needle}'"
                    ));
                }
            } else {
                reasons.push(format!(
                    "no file matching '{needle}' found across {:?}",
                    self.search_roots
                ));
                suggestions.push(
                    "file may live outside default roots (e.g. external drive or iCloud); set AIEP_FIND_ROOTS or pass full path".to_string(),
                );
            }
        }

        // 5. Store the learned solution in memory.jsonl so future runs recall it immediately!
        let mut stored_key: Option<String> = None;
        if let Some(ref rec) = recovered_path {
            if !from_memory && !needle.is_empty() {
                let key = format!("medic.solution.{}", slugify(&needle));
                let val = json!({
                    "query": needle,
                    "engine": engine,
                    "original_error": error,
                    "recovered_path": rec,
                    "reasons": reasons,
                });
                if self.store_solution(&key, val).is_ok() {
                    self.solutions_stored += 1;
                    stored_key = Some(key);
                }
            }
        }

        let top_candidates: Vec<Value> = candidates
            .into_iter()
            .take(5)
            .map(|(score, path)| json!({ "score": score, "path": path }))
            .collect();

        let report = json!({
            "failure_class": failure_class,
            "recovered": recovered_path.is_some(),
            "retry_recommended": recovered_path.is_some(),
            "recovered_path": recovered_path,
            "from_memory": from_memory,
            "stored_solution_key": stored_key,
            "query": needle,
            "reasons": reasons,
            "suggestions": suggestions,
            "candidates": top_candidates,
        });
        self.last_diagnosis = Some(report.clone());
        Ok(report)
    }

    fn find_stored_solution(&self, needle: &str) -> Option<StoredSolution> {
        let raw = fs::read_to_string(&self.mem_path).ok()?;
        let target_key = format!("medic.solution.{}", slugify(needle));
        let n_low = needle.to_ascii_lowercase();
        let mut best: Option<StoredSolution> = None;
        for line in raw.lines() {
            let Ok(sol) = serde_json::from_str::<StoredSolution>(line.trim()) else {
                continue;
            };
            if !sol.key.starts_with("medic.solution.") {
                continue;
            }
            if sol.key == target_key
                || sol
                    .value
                    .get("query")
                    .and_then(Value::as_str)
                    .is_some_and(|q| q.to_ascii_lowercase() == n_low)
            {
                best = Some(sol);
            }
        }
        best
    }

    fn store_solution(&self, key: &str, value: Value) -> Result<(), String> {
        if let Some(parent) = self.mem_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let now = now_ms();
        let entry = StoredSolution {
            id: format!("bc_medic_{now}"),
            key: key.to_string(),
            value,
            tags: vec!["medic".to_string(), "solution".to_string()],
            source: "aiep-medic".to_string(),
            strength: 2.0,
            hits: 1,
            created_ms: now,
            updated_ms: now,
            pinned: false,
        };
        let line = serde_json::to_string(&entry).map_err(|e| e.to_string())?;
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.mem_path)
            .map_err(|e| e.to_string())?;
        writeln!(f, "{line}").map_err(|e| e.to_string())
    }

    fn recall_solutions(&self, query: &str) -> Result<Value, EngineError> {
        let q = query.trim().to_ascii_lowercase();
        let mut list = Vec::new();
        if let Ok(raw) = fs::read_to_string(&self.mem_path) {
            for line in raw.lines() {
                let Ok(sol) = serde_json::from_str::<StoredSolution>(line.trim()) else {
                    continue;
                };
                if !sol.key.starts_with("medic.solution.") {
                    continue;
                }
                if q.is_empty()
                    || sol.key.to_ascii_lowercase().contains(&q)
                    || sol.value.to_string().to_ascii_lowercase().contains(&q)
                {
                    list.push(sol);
                }
            }
        }
        Ok(json!({ "count": list.len(), "solutions": list }))
    }
}

impl AiEngine for MedicEngine {
    type Scene = MedicScene;
    type Command = MedicCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-medic",
            env!("CARGO_PKG_VERSION"),
            "medic",
            "Self-healing Colony Medic: diagnoses failed lookups/opens and stores solutions",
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
        if !scene.task.is_empty() {
            let _ = self.diagnose("unknown", &scene.task, &scene.error, None);
        }
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            MedicCommand::Diagnose {
                engine,
                task,
                error,
                path,
            } => self.diagnose(&engine, &task, &error, path.as_deref()),
            MedicCommand::RecallSolutions { query } => self.recall_solutions(&query),
            MedicCommand::Stats => Ok(json!({
                "mem_path": self.mem_path.to_string_lossy(),
                "search_roots": self.search_roots,
                "solutions_stored_session": self.solutions_stored,
            })),
            MedicCommand::Nl { text } => {
                let low = text.to_ascii_lowercase();
                if low.contains("solution") || low.contains("learned") {
                    self.recall_solutions("")
                } else {
                    self.diagnose("nl", &text, "user diagnostic request", None)
                }
            }
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = self
            .last_diagnosis
            .iter()
            .map(|d| NodeReport {
                id: "last_diagnosis".to_string(),
                kind: "diagnosis".to_string(),
                visible: true,
                bounds: None,
                metrics: d.clone(),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "medic".to_string(),
            summary: self
                .last_diagnosis
                .clone()
                .unwrap_or_else(|| json!({ "status": "ready" })),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let encoded = serde_json::to_string_pretty(&self.last_diagnosis)
            .map_err(|e| EngineError::render(e.to_string()))?;
        fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({}),
        })
    }
}

fn extract_needle(task: &str, explicit_path: Option<&str>) -> String {
    if let Some(p) = explicit_path {
        if let Some(fname) = Path::new(p).file_name().and_then(|n| n.to_str()) {
            return fname.to_string();
        }
    }
    const STOP: &[&str] = &[
        "find", "locate", "search", "open", "reveal", "show", "a", "an", "the", "file", "files",
        "called", "named", "why", "couldn't", "couldnt", "cant", "can't", "we", "not", "found",
        "missing", "diagnose", "fix", "help", "with", "for", "in", "to", "and", "it", "please",
    ];
    let kept: Vec<&str> = task
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '?' | '!')))
        .filter(|t| !t.is_empty() && !STOP.contains(&t.to_ascii_lowercase().as_str()))
        .collect();
    kept.join(" ")
}

fn tokenize_needle(needle: &str) -> Vec<String> {
    needle
        .to_ascii_lowercase()
        .split(|c: char| c.is_whitespace() || c == '_' || c == '-' || c == '.')
        .filter(|s| s.len() >= 2)
        .map(String::from)
        .collect()
}

fn scan_dir_fuzzy(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    tokens: &[String],
    out: &mut Vec<(i64, String)>,
    budget: usize,
) {
    if depth >= max_depth || tokens.is_empty() || out.len() >= budget {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else { return };
    for item in read.flatten() {
        if out.len() >= budget {
            break;
        }
        let p = item.path();
        let Ok(ft) = item.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            scan_dir_fuzzy(&p, depth + 1, max_depth, tokens, out, budget);
        } else if ft.is_file() {
            let low = name.to_ascii_lowercase();
            let score = score_fuzzy(&low, tokens);
            if score >= 45 {
                out.push((score, p.to_string_lossy().into_owned()));
            }
        }
    }
}

fn score_fuzzy(name_lower: &str, tokens: &[String]) -> i64 {
    let mut matched = 0usize;
    let mut score = 0i64;
    let name_parts: Vec<&str> = name_lower
        .split(|c: char| c == '_' || c == '-' || c == '.' || c == ' ')
        .filter(|s| !s.is_empty())
        .collect();

    for tok in tokens {
        if name_lower.contains(tok.as_str()) {
            matched += 1;
            score += 40;
        } else if name_parts.iter().any(|p| edit_dist_le_2(p, tok)) {
            matched += 1;
            score += 25;
        }
    }
    if matched == 0 {
        return 0;
    }
    // Bonus when all (or most) tokens match.
    let ratio = (matched as f64) / (tokens.len() as f64);
    if ratio >= 0.99 {
        score += 40;
    } else if ratio >= 0.6 {
        score += 15;
    }
    score
}

fn edit_dist_le_2(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len().abs_diff(bb.len()) > 2 || ab.len() < 3 || bb.len() < 3 {
        return false;
    }
    let m = bb.len();
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut curr = vec![0usize; m + 1];
    for (i, &ac) in ab.iter().enumerate() {
        curr[0] = i + 1;
        let mut row_min = curr[0];
        for (j, &bc) in bb.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
            row_min = row_min.min(curr[j + 1]);
        }
        if row_min > 2 {
            return false;
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[m] <= 2
}

fn slugify(s: &str) -> String {
    s.to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(48)
        .collect()
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn classify_failure(engine: &str, error: &str, explicit_path: Option<&str>) -> &'static str {
    let err = error.to_ascii_lowercase();
    let eng = engine.to_ascii_lowercase();

    if err.contains("-1743")
        || err.contains("-10827")
        || err.contains("not authorized")
        || err.contains("operation not permitted")
        || err.contains("permission denied")
        || err.contains("screen recording")
        || err.contains("not allowed assistive")
        || err.contains("accessibility")
    {
        return "permission_denied";
    }

    if err.contains("isn't running")
        || err.contains("isn’t running")
        || err.contains("not running")
        || err.contains("-600")
        || err.contains("can't get document 1")
        || err.contains("can’t get document 1")
        || err.contains("no open document")
    {
        return "app_not_running";
    }

    if err.contains("no web summary")
        || err.contains("timed out")
        || err.contains("could not resolve host")
        || err.contains("connection refused")
        || err.contains("network")
        || err.contains("curl failed")
        || err.contains("offline")
        || matches!(eng.as_str(), "web" | "clip" | "ask" | "mesh")
    {
        return "network_error";
    }

    if explicit_path.is_some()
        || err.contains("no matches")
        || err.contains("no such file")
        || err.contains("notfound")
        || err.contains("not found")
        || matches!(eng.as_str(), "find" | "fs")
    {
        return "missing_file";
    }

    if err.contains("invalidinput")
        || err.contains("invalid ")
        || err.contains("unknown command")
        || err.contains("missing field")
        || err.contains("no file path found")
        || err.contains("parse")
    {
        return "invalid_command";
    }

    "missing_file"
}

fn infer_app_name(engine: &str, error: &str) -> Option<String> {
    let eng = engine.to_ascii_lowercase();
    let err = error.to_ascii_lowercase();
    if eng == "pixelmator" || err.contains("pixelmator") {
        return Some("Pixelmator Pro".to_string());
    }
    if eng.starts_with("notes") || err.contains("\"notes\"") {
        return Some("Notes".to_string());
    }
    if eng.starts_with("music") || err.contains("\"music\"") {
        return Some("Music".to_string());
    }
    if eng.starts_with("safari") || err.contains("\"safari\"") {
        return Some("Safari".to_string());
    }
    if eng.starts_with("finder") || err.contains("\"finder\"") {
        return Some("Finder".to_string());
    }
    if eng.starts_with("calendar") || err.contains("\"calendar\"") {
        return Some("Calendar".to_string());
    }
    if eng.starts_with("mail") || err.contains("\"mail\"") {
        return Some("Mail".to_string());
    }
    if let Some((_, name)) = engine.split_once('/') {
        let mut chars = name.chars();
        if let Some(first) = chars.next() {
            return Some(format!("{}{}", first.to_ascii_uppercase(), chars.as_str()));
        }
    }
    None
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mem = std::env::temp_dir().join(format!("aiep_medic_conf_{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&mem);
        let mut engine = MedicEngine::open(mem.clone(), vec![], PathBuf::from("/tmp"));
        aiep_core::conformance::verify_engine(&mut engine, r#"{"task":""}"#, r#"{"cmd":"stats"}"#)
            .expect("aiep-medic must conform to AIEP v0.2");
        let _ = fs::remove_file(&mem);
    }

    #[test]
    fn recovers_fuzzy_unindexed_file_and_stores_solution() {
        let dir = std::env::temp_dir().join(format!("aiep_medic_test_{}", std::process::id()));
        let mem = dir.join("mem.jsonl");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("nested")).unwrap();

        let real = dir.join("nested/Gemini_Generated_Image_d7s76yd7s76yd7s7.png");
        fs::write(&real, b"png").unwrap();

        let mut eng = MedicEngine::open(mem.clone(), vec![dir.clone()], dir.join("q"));
        // Slight typo (`Gemni` instead of `Gemini`)
        let res = eng
            .exec_command(MedicCommand::Diagnose {
                engine: "find".into(),
                task: "find Gemni_Generated_Image_d7s76yd7s76yd7s7".into(),
                error: "no matches".into(),
                path: None,
            })
            .unwrap();
        assert_eq!(res["recovered"], true);
        assert_eq!(res["recovered_path"], real.to_string_lossy().as_ref());
        assert!(res["stored_solution_key"].as_str().is_some());

        // Second call recalls the stored solution from memory immediately.
        let res2 = eng
            .exec_command(MedicCommand::Diagnose {
                engine: "find".into(),
                task: "find Gemni_Generated_Image_d7s76yd7s76yd7s7".into(),
                error: "no matches".into(),
                path: None,
            })
            .unwrap();
        assert_eq!(res2["from_memory"], true);
        assert_eq!(res2["recovered_path"], real.to_string_lossy().as_ref());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn classifies_non_file_errors_without_scanning_disk() {
        assert_eq!(
            classify_failure("wm", "IoError: osascript failed (-10827)", None),
            "permission_denied"
        );
        assert_eq!(
            classify_failure("screen", "Grant Screen Recording permission", None),
            "permission_denied"
        );
        assert_eq!(
            classify_failure("pixelmator", "Can't get document 1", None),
            "app_not_running"
        );
        assert_eq!(
            classify_failure("clip", "NotFound: no web summary found", None),
            "network_error"
        );
        assert_eq!(
            classify_failure("open", "InvalidInput: no file path found", None),
            "invalid_command"
        );
        assert_eq!(
            infer_app_name("pixelmator", "Can't get document 1").as_deref(),
            Some("Pixelmator Pro")
        );
    }
}
