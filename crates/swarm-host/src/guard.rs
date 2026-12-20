use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aiep_core::EventEnvelope;

use crate::config::GuardSpec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuardDecision {
    Allow,
    Blocked(String),
}

/// Deterministic loop-protection and kill-switch guard for reactive triggers and runs.
pub struct SwarmGuard {
    dedup_window: Duration,
    max_actions_per_minute: usize,
    max_hops: usize,
    halt_file: PathBuf,
    seen: HashMap<String, Instant>,
    recent_actions: VecDeque<Instant>,
}

impl SwarmGuard {
    pub fn from_spec(spec: &GuardSpec) -> Self {
        Self {
            dedup_window: Duration::from_secs(spec.dedup_window_secs),
            max_actions_per_minute: spec.max_actions_per_minute,
            max_hops: spec.max_hops,
            halt_file: resolve_halt_file(spec.halt_file.as_deref()),
            seen: HashMap::new(),
            recent_actions: VecDeque::new(),
        }
    }

    pub fn halt_file(&self) -> &Path {
        &self.halt_file
    }

    pub fn is_halted(&self) -> bool {
        self.halt_file.exists()
    }

    pub fn halt(&self, reason: &str) -> Result<(), String> {
        if let Some(parent) = self.halt_file.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create halt dir {}: {e}", parent.display()))?;
            }
        }
        fs::write(&self.halt_file, format!("{reason}\n"))
            .map_err(|e| format!("failed to write halt file {}: {e}", self.halt_file.display()))
    }

    pub fn resume(&self) -> Result<bool, String> {
        if !self.halt_file.exists() {
            return Ok(false);
        }
        fs::remove_file(&self.halt_file)
            .map_err(|e| format!("failed to remove halt file {}: {e}", self.halt_file.display()))?;
        Ok(true)
    }

    /// Check whether a reactive trigger firing on `ev` at `hop` depth is allowed.
    /// Records the event/action timestamp when allowed.
    pub fn check_event(&mut self, trigger_name: &str, ev: &EventEnvelope, hop: usize) -> GuardDecision {
        if self.is_halted() {
            return GuardDecision::Blocked(format!(
                "swarm is HALTED ({} exists; run `swarm-host resume`)",
                self.halt_file.display()
            ));
        }

        if hop > self.max_hops {
            return GuardDecision::Blocked(format!(
                "hop count {hop} exceeds max_hops {}",
                self.max_hops
            ));
        }

        let now = Instant::now();

        // Dedup window check.
        if !self.dedup_window.is_zero() {
            self.seen.retain(|_, ts| now.duration_since(*ts) < self.dedup_window);
            let key = format!("{trigger_name}|{}|{}", ev.event, ev.data);
            if self.seen.contains_key(&key) {
                return GuardDecision::Blocked(format!(
                    "duplicate event '{}' within {}s dedup window",
                    ev.event,
                    self.dedup_window.as_secs()
                ));
            }
            self.seen.insert(key, now);
        }

        // Sliding 60-second action budget.
        let minute = Duration::from_secs(60);
        while self
            .recent_actions
            .front()
            .is_some_and(|ts| now.duration_since(*ts) >= minute)
        {
            self.recent_actions.pop_front();
        }
        if self.max_actions_per_minute > 0 && self.recent_actions.len() >= self.max_actions_per_minute {
            return GuardDecision::Blocked(format!(
                "action budget exceeded ({}/min)",
                self.max_actions_per_minute
            ));
        }
        self.recent_actions.push_back(now);

        GuardDecision::Allow
    }
}

pub fn resolve_halt_file(configured: Option<&Path>) -> PathBuf {
    if let Ok(env_path) = std::env::var("AIEP_SWARM_HALT") {
        if !env_path.trim().is_empty() {
            return PathBuf::from(env_path);
        }
    }
    if let Some(p) = configured {
        return p.to_path_buf();
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/aiep-swarm/HALT");
    }
    PathBuf::from(".aiep-swarm-halt")
}

/// Match an event name against a pattern (`"fs.created"` or wildcard prefix `"fs.*"` or `"*"`).
pub fn event_matches(pattern: &str, event_name: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        event_name.starts_with(prefix)
    } else {
        pattern == event_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn enforces_dedup_budget_hops_and_halt() {
        let halt_path = std::env::temp_dir().join(format!("aiep_guard_halt_{}", std::process::id()));
        let _ = fs::remove_file(&halt_path);
        let spec = GuardSpec {
            dedup_window_secs: 30,
            max_actions_per_minute: 2,
            max_hops: 2,
            halt_file: Some(halt_path.clone()),
        };
        let mut guard = SwarmGuard::from_spec(&spec);

        let ev1 = EventEnvelope::now("fs.created", "test", json!({"path":"/a"}));
        let ev2 = EventEnvelope::now("fs.created", "test", json!({"path":"/b"}));
        let ev3 = EventEnvelope::now("fs.created", "test", json!({"path":"/c"}));

        assert_eq!(guard.check_event("t", &ev1, 1), GuardDecision::Allow);
        // Duplicate within window
        assert!(matches!(guard.check_event("t", &ev1, 1), GuardDecision::Blocked(_)));
        // Hop exceeded
        assert!(matches!(guard.check_event("t", &ev2, 3), GuardDecision::Blocked(_)));
        // Second unique event allowed (reaches budget 2/min)
        assert_eq!(guard.check_event("t", &ev2, 1), GuardDecision::Allow);
        // Third exceeds budget
        assert!(matches!(guard.check_event("t", &ev3, 1), GuardDecision::Blocked(_)));

        // Halt file blocks everything
        guard.halt("emergency").unwrap();
        assert!(guard.is_halted());
        assert!(matches!(guard.check_event("t", &ev3, 1), GuardDecision::Blocked(_)));
        assert!(guard.resume().unwrap());
        assert!(!guard.is_halted());
    }

    #[test]
    fn wildcard_event_matching() {
        assert!(event_matches("*", "fs.created"));
        assert!(event_matches("fs.*", "fs.created"));
        assert!(!event_matches("fs.*", "sys.battery_low"));
        assert!(event_matches("sys.battery_low", "sys.battery_low"));
    }
}
