use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::SwarmConfig;
use crate::host::SwarmReport;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditEntry {
    pub ts_ms: u64,
    pub ok: bool,
    pub prompt: String,
    pub elapsed_ms: u128,
    pub steps_count: usize,
    pub engines: Vec<String>,
    #[serde(default)]
    pub escalated: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct AuditStats {
    pub total_runs: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub escalated_runs: usize,
    pub avg_ms: f64,
    pub p50_ms: u128,
    pub p95_ms: u128,
    pub engine_calls: BTreeMap<String, usize>,
    pub registered_models: usize,
    pub total_model_bytes: u64,
    pub audit_path: Option<PathBuf>,
}

/// Append-only JSONL audit logger with single-file size rotation (`audit.jsonl` -> `audit.jsonl.1`).
#[derive(Clone, Debug)]
pub struct AuditLogger {
    path: Option<PathBuf>,
    max_bytes: u64,
}

impl AuditLogger {
    pub fn new(path: Option<PathBuf>, max_bytes: u64) -> Self {
        Self {
            path,
            max_bytes: max_bytes.max(1024),
        }
    }

    pub fn record(&self, report: &SwarmReport) {
        let Some(path) = &self.path else { return };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        if let Ok(meta) = fs::metadata(path) {
            if meta.len() >= self.max_bytes {
                let rotated = rotated_path(path);
                let _ = fs::rename(path, rotated);
            }
        }
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let entry = AuditEntry {
            ts_ms,
            ok: report.ok,
            prompt: report.prompt.clone(),
            elapsed_ms: report.elapsed_ms,
            steps_count: report.steps.len(),
            engines: report.steps.iter().map(|s| s.target.clone()).collect(),
            escalated: report.steps.iter().any(|s| s.escalated),
        };
        if let Ok(line) = serde_json::to_string(&entry) {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{line}");
            }
        }
    }
}

fn rotated_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".1");
    PathBuf::from(s)
}

pub fn summarize(config: &SwarmConfig) -> AuditStats {
    let mut stats = AuditStats {
        audit_path: config.audit_log.clone(),
        ..Default::default()
    };

    for eng in &config.engines {
        if eng.enabled {
            if let Some(m) = &eng.model {
                stats.registered_models += 1;
                if let Ok(meta) = fs::metadata(m) {
                    stats.total_model_bytes += meta.len();
                }
            }
        }
    }
    if let Some(rm) = &config.router.model {
        if let Ok(meta) = fs::metadata(rm) {
            stats.registered_models += 1;
            stats.total_model_bytes += meta.len();
        }
    }

    let Some(path) = &config.audit_log else {
        return stats;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return stats;
    };

    let mut latencies = Vec::new();
    let mut sum_ms = 0u128;

    for line in raw.lines() {
        let Ok(entry) = serde_json::from_str::<AuditEntry>(line) else {
            continue;
        };
        stats.total_runs += 1;
        if entry.ok {
            stats.succeeded += 1;
        } else {
            stats.failed += 1;
        }
        if entry.escalated {
            stats.escalated_runs += 1;
        }
        sum_ms += entry.elapsed_ms;
        latencies.push(entry.elapsed_ms);
        for eng in entry.engines {
            *stats.engine_calls.entry(eng).or_insert(0) += 1;
        }
    }

    if !latencies.is_empty() {
        latencies.sort_unstable();
        stats.avg_ms = (sum_ms as f64) / (latencies.len() as f64);
        stats.p50_ms = latencies[latencies.len() / 2];
        let p95_idx = ((latencies.len() as f64) * 0.95).ceil() as usize;
        stats.p95_ms = latencies[p95_idx.saturating_sub(1).min(latencies.len() - 1)];
    }

    stats
}
