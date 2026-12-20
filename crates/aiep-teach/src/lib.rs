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
use aiep_drone::{validate_dna, DroneDna};
use aiep_queen::{slugify, QueenCmd, QueenEngine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-teach — AIEP v0.2 Colony Teacher / Scholar
Domain: teach | Researches facts (app .sdef dictionaries, memory, Wikipedia) and teaches drones by enriching their DNA phrases, training datasets, and .mai models.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:       { "cmd":"info" }

Write:
- research:   { "cmd":"research", "topic":"Notes", "use_web":true }
- teach_drone:{ "cmd":"teach_drone", "drone":"notes", "retrain":true, "steps":500 }
- add_phrase: { "cmd":"add_phrase", "drone":"notes", "action":"new_note", "phrase":"jot a memo", "retrain":true }
- curriculum: { "cmd":"curriculum", "limit":3, "retrain":true, "steps":400 }
- nl:         { "cmd":"nl", "text":"teach notes new lessons" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct TeachScene {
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

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum TeachCmd {
    Info,
    Research {
        topic: String,
        #[serde(default = "default_true")]
        use_web: bool,
    },
    TeachDrone {
        drone: String,
        #[serde(default)]
        facts: Vec<String>,
        #[serde(default = "default_true")]
        retrain: bool,
        #[serde(default = "default_steps")]
        steps: usize,
    },
    AddPhrase {
        drone: String,
        action: String,
        phrase: String,
        #[serde(default = "default_true")]
        retrain: bool,
        #[serde(default = "default_steps")]
        steps: usize,
    },
    Curriculum {
        #[serde(default = "default_limit")]
        limit: usize,
        #[serde(default = "default_true")]
        retrain: bool,
        #[serde(default = "default_steps")]
        steps: usize,
    },
    Nl {
        text: String,
    },
}

pub struct TeachEngine {
    registry_dir: PathBuf,
    mem_path: PathBuf,
    micro_ai_bin: PathBuf,
    queen: QueenEngine,
    lessons_given: usize,
    last_lesson: Option<Value>,
}

impl Default for TeachEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl TeachEngine {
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

        let micro_ai_bin = std::env::var("AIEP_MICRO_AI_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/micro-ai")
            });

        Self {
            registry_dir,
            mem_path,
            micro_ai_bin,
            queen: QueenEngine::from_env(),
            lessons_given: 0,
            last_lesson: None,
        }
    }

    pub fn with_paths(
        registry_dir: PathBuf,
        mem_path: PathBuf,
        micro_ai_bin: PathBuf,
        queen: QueenEngine,
    ) -> Self {
        Self {
            registry_dir,
            mem_path,
            micro_ai_bin,
            queen,
            lessons_given: 0,
            last_lesson: None,
        }
    }

    fn exec_research(&mut self, topic: &str, use_web: bool) -> Result<Value, EngineError> {
        let trimmed = topic.trim();
        if trimmed.is_empty() {
            return Err(EngineError::invalid("`topic` must not be empty"));
        }

        let mut facts = Vec::new();
        let mut sources = Vec::new();

        // 1. Check local macOS app .sdef dictionary via Queen
        if let Ok(app_info) = self.queen.exec_command(QueenCmd::InspectApp {
            app: trimmed.to_string(),
        }) {
            let cmd_count = app_info["command_count"].as_u64().unwrap_or(0);
            let app_name = app_info["app"].as_str().unwrap_or(trimmed);
            facts.push(format!(
                "{app_name} is installed locally with {cmd_count} native AppleScript commands."
            ));
            if let Some(arr) = app_info["commands"].as_array() {
                let sample: Vec<&str> = arr
                    .iter()
                    .filter_map(|c| c.get("name").and_then(Value::as_str))
                    .take(12)
                    .collect();
                if !sample.is_empty() {
                    facts.push(format!("Native commands include: {}", sample.join(", ")));
                }
            }
            sources.push("local_sdef");
        }

        // 2. Check local breadcrumb memory
        let mem_hits = recall_memory_facts(&self.mem_path, trimmed, 3);
        if !mem_hits.is_empty() {
            facts.extend(mem_hits);
            sources.push("colony_memory");
        }

        // 3. Optional Wikipedia REST summary lookup (zero API key, graceful offline fallback)
        if use_web {
            if let Some(summary) = fetch_wikipedia_summary(trimmed) {
                facts.push(summary);
                sources.push("wikipedia");
            }
        }

        let slug = slugify(trimmed);
        let _ = self.store_fact_memory(&slug, trimmed, &facts, &sources);

        Ok(json!({
            "topic": trimmed,
            "sources": sources,
            "fact_count": facts.len(),
            "facts": facts,
            "stored_in_memory": true,
        }))
    }

    fn exec_add_phrase(
        &mut self,
        drone: &str,
        action: &str,
        phrase: &str,
        retrain: bool,
        steps: usize,
    ) -> Result<Value, EngineError> {
        let slug = slugify(drone);
        let dna_path = self.registry_dir.join(&slug).join("dna.json");
        if !dna_path.is_file() {
            return Err(EngineError::not_found(format!(
                "drone '{slug}' not found at {}",
                dna_path.display()
            )));
        }
        let mut dna: DroneDna = serde_json::from_str(
            &fs::read_to_string(&dna_path).map_err(|e| EngineError::io(e.to_string()))?,
        )
        .map_err(|e| EngineError::invalid(e.to_string()))?;

        let act = dna
            .actions
            .iter_mut()
            .find(|a| a.name.eq_ignore_ascii_case(action.trim()))
            .ok_or_else(|| {
                EngineError::invalid(format!("action '{action}' not found in drone '{slug}'"))
            })?;

        let clean_phrase = phrase.trim().to_ascii_lowercase();
        if !clean_phrase.is_empty() && !act.phrases.iter().any(|p| p.eq_ignore_ascii_case(&clean_phrase)) {
            act.phrases.push(clean_phrase.clone());
        }
        validate_dna(&dna).map_err(EngineError::invalid)?;
        fs::write(&dna_path, serde_json::to_string_pretty(&dna).unwrap())
            .map_err(|e| EngineError::io(e.to_string()))?;

        let spec_dir = self.registry_dir.join(&slug).join("specialists");
        let tsv_path = spec_dir.join(format!("{slug}.tsv"));
        let added_rows = append_lesson_rows(&dna, &tsv_path)?;

        let mut retrained = false;
        if retrain && self.micro_ai_bin.is_file() {
            let mai_path = spec_dir.join(format!("{slug}.mai"));
            train_and_quantize(&self.micro_ai_bin, &tsv_path, &mai_path, steps)?;
            retrained = true;
        }

        self.lessons_given += 1;
        let out = json!({
            "drone": slug,
            "action": action,
            "phrase_added": clean_phrase,
            "tsv_total_rows": added_rows,
            "retrained": retrained,
        });
        self.last_lesson = Some(out.clone());
        Ok(out)
    }

    fn exec_teach_drone(
        &mut self,
        drone: &str,
        extra_facts: &[String],
        retrain: bool,
        steps: usize,
    ) -> Result<Value, EngineError> {
        let slug = slugify(drone);
        let dna_path = self.registry_dir.join(&slug).join("dna.json");
        if !dna_path.is_file() {
            return Err(EngineError::not_found(format!(
                "drone '{slug}' not found at {}",
                dna_path.display()
            )));
        }
        let mut dna: DroneDna = serde_json::from_str(
            &fs::read_to_string(&dna_path).map_err(|e| EngineError::io(e.to_string()))?,
        )
        .map_err(|e| EngineError::invalid(e.to_string()))?;

        // 1. Research facts about the drone's target app (offline-safe: uses .sdef + memory + optional web)
        let research = self.exec_research(&dna.app, false)?;

        // 2. Enrich each action with natural-language synonym phrases
        let app_low = dna.app.to_ascii_lowercase();
        let mut new_phrases_count = 0usize;
        for act in &mut dna.actions {
            let extras = generate_natural_synonyms(&act.name, &app_low);
            for ex in extras {
                if !act.phrases.iter().any(|p| p.eq_ignore_ascii_case(&ex)) {
                    act.phrases.push(ex);
                    new_phrases_count += 1;
                }
            }
        }
        validate_dna(&dna).map_err(EngineError::invalid)?;
        fs::write(&dna_path, serde_json::to_string_pretty(&dna).unwrap())
            .map_err(|e| EngineError::io(e.to_string()))?;

        // 3. Append deduplicated lesson rows to `<slug>.tsv`
        let spec_dir = self.registry_dir.join(&slug).join("specialists");
        let tsv_path = spec_dir.join(format!("{slug}.tsv"));
        let total_rows = append_lesson_rows(&dna, &tsv_path)?;

        // 4. Retrain & quantize `<slug>.mai` so the drone internalizes the new lessons
        let mut retrained = false;
        let mai_path = spec_dir.join(format!("{slug}.mai"));
        if retrain && self.micro_ai_bin.is_file() {
            train_and_quantize(&self.micro_ai_bin, &tsv_path, &mai_path, steps)?;
            retrained = true;
        }

        // 5. Store any user-provided facts + lesson summary in memory
        if !extra_facts.is_empty() {
            let _ = self.store_fact_memory(&slug, &dna.app, extra_facts, &["user_taught"]);
        }

        self.lessons_given += 1;
        let report = json!({
            "taught": true,
            "drone": slug,
            "app": dna.app,
            "facts_found": research["fact_count"],
            "new_phrases_taught": new_phrases_count,
            "tsv_total_rows": total_rows,
            "retrained": retrained,
            "steps": if retrained { steps } else { 0 },
            "model_path": if mai_path.is_file() { json!(mai_path.to_string_lossy()) } else { Value::Null },
        });
        self.last_lesson = Some(report.clone());
        Ok(report)
    }

    fn exec_curriculum(
        &mut self,
        limit: usize,
        retrain: bool,
        steps: usize,
    ) -> Result<Value, EngineError> {
        let mut slugs = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.registry_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() && p.join("dna.json").is_file() {
                    if let Some(s) = p.file_name().and_then(|n| n.to_str()) {
                        slugs.push(s.to_string());
                    }
                }
            }
        }
        slugs.sort();
        let cap = if limit == 0 { slugs.len() } else { limit };
        let mut results = Vec::new();
        for slug in slugs.into_iter().take(cap) {
            if let Ok(rep) = self.exec_teach_drone(&slug, &[], retrain, steps) {
                results.push(rep);
            }
        }
        Ok(json!({
            "drones_taught": results.len(),
            "lessons": results,
        }))
    }

    fn store_fact_memory(
        &self,
        slug: &str,
        topic: &str,
        facts: &[String],
        sources: &[&str],
    ) -> Result<(), String> {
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
            "id": format!("bc_teach_{slug}_{now}"),
            "key": format!("teach.fact.{slug}"),
            "value": { "topic": topic, "facts": facts, "sources": sources },
            "tags": ["teach", "fact", slug],
            "source": "aiep-teach",
            "strength": 1.6,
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

        if low.contains("teach all") || low.contains("curriculum") {
            return self.exec_curriculum(default_limit(), true, default_steps());
        }
        for pref in ["research ", "learn about ", "find facts about ", "study "] {
            if let Some(idx) = low.find(pref) {
                let topic = trimmed[idx + pref.len()..].trim();
                if !topic.is_empty() {
                    return self.exec_research(topic, true);
                }
            }
        }
        // "teach <drone> that '<phrase>' means <action>"
        if low.starts_with("teach ") && low.contains(" means ") {
            if let Some(means_idx) = low.find(" means ") {
                let action = trimmed[means_idx + 7..].trim().to_string();
                let before = trimmed[6..means_idx].trim();
                let drone = before.split_whitespace().next().unwrap_or("").to_string();
                let phrase = if let Some(s) = before.find('\'').or_else(|| before.find('"')) {
                    before[s + 1..]
                        .trim_end_matches(|c| c == '\'' || c == '"')
                        .trim()
                        .to_string()
                } else {
                    before.trim_start_matches(&drone).trim().trim_start_matches("that ").trim().to_string()
                };
                if !drone.is_empty() && !action.is_empty() && !phrase.is_empty() {
                    return self.exec_add_phrase(&drone, &action, &phrase, true, default_steps());
                }
            }
        }
        if let Some(rest) = low.strip_prefix("teach ") {
            let drone = rest
                .trim_start_matches("drone ")
                .split_whitespace()
                .next()
                .unwrap_or("");
            if !drone.is_empty() {
                return self.exec_teach_drone(drone, &[], true, default_steps());
            }
        }

        self.exec_curriculum(default_limit(), true, default_steps())
    }
}

fn generate_natural_synonyms(action_name: &str, app_low: &str) -> Vec<String> {
    match action_name {
        "status" => vec![
            format!("check {app_low}"),
            format!("check if {app_low} is open"),
            format!("is {app_low} open"),
        ],
        "activate" => vec![
            format!("start {app_low}"),
            format!("switch to {app_low}"),
            format!("bring up {app_low}"),
        ],
        "list_windows" => vec![
            format!("show {app_low} windows"),
            format!("which windows are open in {app_low}"),
        ],
        "new_note" => vec![
            "write a note".to_string(),
            "take a note".to_string(),
            "make a note".to_string(),
        ],
        "list_notes" => vec!["my notes".to_string(), "check my notes".to_string()],
        "play_pause" => vec!["toggle playback".to_string(), "resume music".to_string()],
        "now_playing" => vec!["what is playing".to_string(), "current song".to_string()],
        _ => vec![
            format!("run {} in {app_low}", action_name.replace('_', " ")),
            format!("please {} in {app_low}", action_name.replace('_', " ")),
        ],
    }
}

fn append_lesson_rows(dna: &DroneDna, tsv_path: &Path) -> Result<usize, EngineError> {
    let mut existing = BTreeSet::new();
    let mut lines = Vec::new();
    if let Ok(raw) = fs::read_to_string(tsv_path) {
        for line in raw.lines() {
            if line.contains('\t') && existing.insert(line.to_string()) {
                lines.push(line.to_string());
            }
        }
    }
    let app_low = dna.app.to_ascii_lowercase();
    for act in &dna.actions {
        let target = json!({ "cmd": "run", "action": act.name }).to_string();
        for p in &act.phrases {
            let pl = p.to_ascii_lowercase();
            for prompt in [
                pl.clone(),
                format!("{pl} in {app_low}"),
                format!("please {pl}"),
                format!("can you {pl}"),
            ] {
                let row = format!("{prompt}\t{target}");
                if existing.insert(row.clone()) {
                    lines.push(row);
                }
            }
        }
    }
    // Ensure at least 600 rows for smooth nano training convergence
    let base_len = lines.len().max(1);
    let mut out = String::new();
    let target_len = base_len.max(600);
    for i in 0..target_len {
        out.push_str(&lines[i % base_len]);
        out.push('\n');
    }
    if let Some(parent) = tsv_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(tsv_path, out).map_err(|e| EngineError::io(format!("write tsv: {e}")))?;
    Ok(target_len)
}

fn recall_memory_facts(mem_path: &Path, topic: &str, limit: usize) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(mem_path) else {
        return Vec::new();
    };
    let needle = topic.to_ascii_lowercase();
    let mut out = Vec::new();
    for line in raw.lines().rev() {
        if !line.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(val) = v.get("value") {
            out.push(val.to_string());
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn fetch_wikipedia_summary(topic: &str) -> Option<String> {
    let slug = topic.trim().replace(' ', "_");
    let url = format!("https://en.wikipedia.org/api/rest_v1/page/summary/{slug}");
    let out = Command::new("curl")
        .args(["-sS", "--max-time", "5", "-L", &url])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val: Value = serde_json::from_slice(&out.stdout).ok()?;
    val.get("extract")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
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

impl AiEngine for TeachEngine {
    type Scene = TeachScene;
    type Command = TeachCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-teach",
            env!("CARGO_PKG_VERSION"),
            "teach",
            "Colony Teacher / Scholar: researches facts (.sdef, memory, web) and teaches drones by enriching DNA, datasets, and .mai models",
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
            TeachCmd::Info => Ok(json!({
                "engine": "aiep-teach",
                "registry_dir": self.registry_dir.to_string_lossy(),
                "lessons_given": self.lessons_given,
            })),
            TeachCmd::Research { topic, use_web } => self.exec_research(&topic, use_web),
            TeachCmd::TeachDrone {
                drone,
                facts,
                retrain,
                steps,
            } => self.exec_teach_drone(&drone, &facts, retrain, steps),
            TeachCmd::AddPhrase {
                drone,
                action,
                phrase,
                retrain,
                steps,
            } => self.exec_add_phrase(&drone, &action, &phrase, retrain, steps),
            TeachCmd::Curriculum {
                limit,
                retrain,
                steps,
            } => self.exec_curriculum(limit, retrain, steps),
            TeachCmd::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "teach".to_string(),
            summary: json!({
                "lessons_given": self.lessons_given,
                "last_lesson": self.last_lesson,
            }),
            nodes: vec![NodeReport {
                id: "teach".to_string(),
                kind: "teacher".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "lessons_given": self.lessons_given }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&json!({
            "lessons_given": self.lessons_given,
            "last_lesson": self.last_lesson,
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
        let mut eng = TeachEngine::from_env();
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-teach must conform to AIEP v0.2");
    }

    #[test]
    fn teaches_drone_and_enriches_dna_and_tsv() {
        let tmp = std::env::temp_dir().join("aiep_teach_test_reg");
        let _ = fs::remove_dir_all(&tmp);
        let mem = tmp.join("memory.jsonl");
        let spec_dir = tmp.join("demo/specialists");
        fs::create_dir_all(&spec_dir).unwrap();
        let dna = DroneDna::default();
        fs::write(
            tmp.join("demo/dna.json"),
            serde_json::to_string_pretty(&dna).unwrap(),
        )
        .unwrap();

        let queen = QueenEngine::with_paths(
            tmp.clone(),
            PathBuf::from("/usr/bin/true"),
            PathBuf::from("/nonexistent/micro-ai"),
        );
        let mut teacher = TeachEngine::with_paths(
            tmp.clone(),
            mem.clone(),
            PathBuf::from("/nonexistent/micro-ai"),
            queen,
        );
        let rep = teacher
            .exec_command(TeachCmd::TeachDrone {
                drone: "demo".to_string(),
                facts: vec!["Finder manages macOS windows and files".to_string()],
                retrain: false,
                steps: 100,
            })
            .unwrap();
        assert_eq!(rep["taught"], true);
        assert!(rep["new_phrases_taught"].as_u64().unwrap() >= 1);
        assert!(spec_dir.join("demo.tsv").is_file());
        assert!(mem.is_file());
        let _ = fs::remove_dir_all(&tmp);
    }
}
