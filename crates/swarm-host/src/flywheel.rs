use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::config::SwarmConfig;

#[derive(Clone, Debug, Serialize)]
pub struct FlywheelStat {
    pub engine: String,
    pub path: PathBuf,
    pub total_rows: usize,
    pub unique_rows: usize,
    pub bytes: u64,
}

/// Appends verified `prompt<TAB>aiep_json` rows to per-engine TSV files so `micro-ai train`
/// can distil and retrain specialist models over time.
#[derive(Clone, Debug, Default)]
pub struct FlywheelLogger {
    base_dir: Option<PathBuf>,
}

impl FlywheelLogger {
    pub fn new(base_dir: Option<PathBuf>) -> Self {
        Self { base_dir }
    }

    pub fn resolve_path(&self, engine_name: &str, override_path: Option<&Path>) -> Option<PathBuf> {
        match override_path {
            Some(p) => Some(p.to_path_buf()),
            None => self.base_dir.as_ref().map(|d| d.join(format!("{engine_name}.tsv"))),
        }
    }

    pub fn record(
        &self,
        engine_name: &str,
        override_path: Option<&Path>,
        prompt: &str,
        aiep_json: &str,
    ) -> Result<(), String> {
        let Some(target) = self.resolve_path(engine_name, override_path) else {
            return Ok(());
        };

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create flywheel dir {}: {e}", parent.display()))?;
        }

        let clean_prompt = sanitize_tsv(prompt);
        let clean_json = sanitize_tsv(aiep_json);

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&target)
            .map_err(|e| format!("failed to open flywheel log {}: {e}", target.display()))?;

        writeln!(file, "{clean_prompt}\t{clean_json}")
            .map_err(|e| format!("failed to write flywheel log {}: {e}", target.display()))
    }
}

pub fn collect_stats(config: &SwarmConfig) -> Vec<FlywheelStat> {
    let logger = FlywheelLogger::new(config.flywheel_dir.clone());
    let mut stats = Vec::new();
    for eng in &config.engines {
        let Some(path) = logger.resolve_path(&eng.name, eng.log_tsv.as_deref()) else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else { continue };
        let bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let lines: Vec<&str> = raw.lines().filter(|l| l.contains('\t')).collect();
        let unique: BTreeSet<&str> = lines.iter().copied().collect();
        stats.push(FlywheelStat {
            engine: eng.name.clone(),
            path,
            total_rows: lines.len(),
            unique_rows: unique.len(),
            bytes,
        });
    }
    stats
}

pub fn dedup_file(path: &Path) -> Result<(usize, usize), String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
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
    fs::write(path, out).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    Ok((before, after))
}

pub fn retrain_specialist(
    config: &SwarmConfig,
    engine_name: &str,
    data_override: Option<&Path>,
    preset: &str,
    steps: usize,
) -> Result<(), String> {
    let eng = config
        .find_engine(engine_name)
        .ok_or_else(|| format!("unknown engine '{engine_name}'"))?;
    let model_out = eng
        .model
        .as_ref()
        .ok_or_else(|| format!("engine '{engine_name}' has no `model` path in config"))?;
    let micro_ai_bin = config
        .micro_ai_bin
        .as_ref()
        .map(PathBuf::as_path)
        .unwrap_or_else(|| Path::new("micro-ai"));

    let logger = FlywheelLogger::new(config.flywheel_dir.clone());
    let data_path = match data_override {
        Some(p) => p.to_path_buf(),
        None => logger
            .resolve_path(engine_name, eng.log_tsv.as_deref())
            .ok_or_else(|| "no flywheel_dir or --data path configured".to_string())?,
    };
    if !data_path.is_file() {
        return Err(format!("training TSV not found: {}", data_path.display()));
    }

    let is_q8 = model_out
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with("_q8.mai"));
    let f32_path = if is_q8 {
        model_out.with_extension("f32.tmp.mai")
    } else {
        model_out.clone()
    };

    if let Some(parent) = model_out.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create model dir {}: {e}", parent.display()))?;
    }

    let status = Command::new(micro_ai_bin)
        .args([
            "train",
            "--data",
            &data_path.to_string_lossy(),
            "--preset",
            preset,
            "--steps",
            &steps.to_string(),
            "--grad-accum",
            "8",
            "--lr",
            "0.004",
            "--out",
            &f32_path.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("failed to spawn {}: {e}", micro_ai_bin.display()))?;
    if !status.success() {
        return Err(format!("micro-ai train exited with {status}"));
    }

    if is_q8 {
        let q_status = Command::new(micro_ai_bin)
            .args([
                "quantize",
                "--in",
                &f32_path.to_string_lossy(),
                "--out",
                &model_out.to_string_lossy(),
            ])
            .status()
            .map_err(|e| format!("failed to spawn {} quantize: {e}", micro_ai_bin.display()))?;
        let _ = fs::remove_file(&f32_path);
        if !q_status.success() {
            return Err(format!("micro-ai quantize exited with {q_status}"));
        }
    }

    Ok(())
}

fn sanitize_tsv(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ").trim().to_string()
}
