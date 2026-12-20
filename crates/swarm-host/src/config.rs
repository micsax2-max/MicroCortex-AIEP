use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::safety::MaturityTier;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    #[default]
    ReadOnly,
    Write,
    Destructive,
}

impl std::fmt::Display for RiskTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RiskTier::ReadOnly => write!(f, "read_only"),
            RiskTier::Write => write!(f, "write"),
            RiskTier::Destructive => write!(f, "destructive"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PolicySpec {
    #[serde(default = "default_write_tier")]
    pub default_tier: RiskTier,
    #[serde(default = "default_readonly_tier")]
    pub max_auto_tier: RiskTier,
    #[serde(default)]
    pub command_tiers: BTreeMap<String, RiskTier>,
    #[serde(default)]
    pub deny_commands: Vec<String>,
    /// If non-empty, any command referencing a path field must stay inside one of these prefixes.
    #[serde(default)]
    pub allowed_paths: Vec<PathBuf>,
}

fn default_write_tier() -> RiskTier {
    RiskTier::Write
}

fn default_readonly_tier() -> RiskTier {
    RiskTier::ReadOnly
}

impl Default for PolicySpec {
    fn default() -> Self {
        Self {
            default_tier: RiskTier::Write,
            max_auto_tier: RiskTier::ReadOnly,
            command_tiers: BTreeMap::new(),
            deny_commands: Vec::new(),
            allowed_paths: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SafetySpec {
    /// Optional lockfile storing trusted SHA-256 hashes (e.g. `./swarm.lock.json`).
    #[serde(default)]
    pub lockfile: Option<PathBuf>,
    /// If true, refuse to load any `.mai` model that has no SHA-256 pin.
    #[serde(default)]
    pub require_pins: bool,
    /// Directory where quarantined `.mai` models are moved.
    #[serde(default)]
    pub quarantine_dir: Option<PathBuf>,
    /// Persistent maturity & health state file (e.g. `./colony_state.json`).
    #[serde(default)]
    pub state_file: Option<PathBuf>,
    /// Consecutive `ok` runs needed to auto-promote `shadow -> probation -> active`.
    #[serde(default = "default_promote_after_ok")]
    pub promote_after_ok: usize,
    /// Errors within `alarm_window_secs` before firing an alarm pheromone & demoting.
    #[serde(default = "default_alarm_threshold")]
    pub alarm_error_threshold: usize,
    #[serde(default = "default_alarm_window")]
    pub alarm_window_secs: u64,
    /// If true, a SHA-256 tamper detection immediately triggers the global `HALT` file.
    #[serde(default = "default_true")]
    pub halt_on_tamper: bool,
}

fn default_promote_after_ok() -> usize {
    10
}

fn default_alarm_threshold() -> usize {
    3
}

fn default_alarm_window() -> u64 {
    60
}

impl Default for SafetySpec {
    fn default() -> Self {
        Self {
            lockfile: None,
            require_pins: false,
            quarantine_dir: None,
            state_file: None,
            promote_after_ok: default_promote_after_ok(),
            alarm_error_threshold: default_alarm_threshold(),
            alarm_window_secs: default_alarm_window(),
            halt_on_tamper: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct QuorumSpec {
    /// Additional `.mai` voter models run in parallel alongside the engine's primary `model`.
    #[serde(default)]
    pub voters: Vec<PathBuf>,
    /// Minimum agreeing voters required (defaults to strict majority `total / 2 + 1`).
    #[serde(default)]
    pub min_agree: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EngineSpec {
    pub name: String,
    pub domain: String,
    #[serde(default)]
    pub description: String,
    pub command: PathBuf,
    #[serde(default = "default_pipe_args")]
    pub args: Vec<String>,
    /// Optional `.mai` specialist model file for translating natural language -> AIEP JSON.
    #[serde(default)]
    pub model: Option<PathBuf>,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: usize,
    #[serde(default)]
    pub temperature: f32,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub policy: PolicySpec,
    /// Optional per-engine TSV path for verified (prompt, aiep_json) logging.
    #[serde(default)]
    pub log_tsv: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional per-engine escalation target when the specialist fails after `max_retries`.
    #[serde(default)]
    pub escalation: EscalationSpec,
    /// Optional multi-model quorum voting configuration.
    #[serde(default)]
    pub quorum: QuorumSpec,
    /// Optional SHA-256 pin for this engine's `.mai` model (nestmate identity).
    #[serde(default)]
    pub model_sha256: Option<String>,
    /// Optional SHA-256 pin for this engine's binary.
    #[serde(default)]
    pub binary_sha256: Option<String>,
    /// Initial maturity tier (`shadow`, `probation`, or `active`).
    #[serde(default)]
    pub maturity: MaturityTier,
    /// Optional engine command (e.g. `"nl"` or `"fix"`) that accepts `{"cmd": ..., "text": <prompt>}`
    /// when a tiny `.mai` model drops a literal filename/ID or fails JSON validation.
    #[serde(default)]
    pub nl_fallback_cmd: Option<String>,
}

fn default_pipe_args() -> Vec<String> {
    vec!["pipe".to_string()]
}

fn default_max_tokens() -> usize {
    128
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RouterKind {
    #[default]
    Rules,
    MicroAi,
    /// Multi-level L1 domain -> L2 group -> L3 specialist router tree over `registry_dir`.
    Hierarchical,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct RouterSpec {
    #[serde(default)]
    pub kind: RouterKind,
    #[serde(default)]
    pub model: Option<PathBuf>,
    #[serde(default)]
    pub fallback_engine: Option<String>,
    #[serde(default = "default_router_tokens")]
    pub max_tokens: usize,
}

fn default_router_tokens() -> usize {
    192
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EscalationKind {
    #[default]
    None,
    /// Fall back to a larger local `.mai` model (e.g. `mini` or `small`).
    MicroAi,
    /// Spawn an external command (e.g. LLM/MCP bridge). Receives `{"engine","task","error"}` on stdin.
    Command,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EscalationSpec {
    #[serde(default)]
    pub kind: EscalationKind,
    #[serde(default)]
    pub model: Option<PathBuf>,
    #[serde(default)]
    pub command: Option<PathBuf>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: usize,
}

impl Default for EscalationSpec {
    fn default() -> Self {
        Self {
            kind: EscalationKind::None,
            model: None,
            command: None,
            args: Vec::new(),
            max_tokens: default_max_tokens(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuardSpec {
    #[serde(default = "default_dedup_secs")]
    pub dedup_window_secs: u64,
    #[serde(default = "default_max_actions_per_min")]
    pub max_actions_per_minute: usize,
    #[serde(default = "default_max_hops")]
    pub max_hops: usize,
    #[serde(default)]
    pub halt_file: Option<PathBuf>,
}

fn default_dedup_secs() -> u64 {
    10
}

fn default_max_actions_per_min() -> usize {
    30
}

fn default_max_hops() -> usize {
    4
}

impl Default for GuardSpec {
    fn default() -> Self {
        Self {
            dedup_window_secs: default_dedup_secs(),
            max_actions_per_minute: default_max_actions_per_min(),
            max_hops: default_max_hops(),
            halt_file: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventSourceSpec {
    pub name: String,
    pub command: PathBuf,
    #[serde(default = "default_events_args")]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_events_args() -> Vec<String> {
    vec!["events".to_string()]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TriggerSpec {
    pub name: String,
    /// Event name or wildcard prefix (e.g. `"fs.created"`, `"fs.*"`, `"*"`).
    pub event: String,
    /// Optional substring that must appear in serialized `event.data` JSON.
    #[serde(default)]
    pub match_contains: Option<String>,
    /// Prompt template with `{{event.data.path}}` or `{{event.data.path|json}}` placeholders.
    pub prompt: String,
    #[serde(default)]
    pub auto_confirm: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SwarmConfig {
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default = "default_max_steps")]
    pub max_steps: usize,
    #[serde(default = "default_max_retries")]
    pub max_retries: usize,
    /// Maximum number of `.mai` specialist models kept resident in RAM (LRU eviction).
    #[serde(default = "default_max_loaded_models")]
    pub max_loaded_models: usize,
    /// Close idle engine `pipe` child processes after this many seconds (0 disables).
    #[serde(default = "default_idle_timeout_secs")]
    pub idle_timeout_secs: u64,
    #[serde(default)]
    pub flywheel_dir: Option<PathBuf>,
    /// Optional `registry/` directory for auto-discovered domains, routers, and specialists.
    #[serde(default)]
    pub registry_dir: Option<PathBuf>,
    /// Optional path to rotating JSONL audit log (e.g. `./audit.jsonl`).
    #[serde(default)]
    pub audit_log: Option<PathBuf>,
    /// Rotate `audit_log` -> `audit_log.1` when size reaches this many bytes (default 1 MB).
    #[serde(default = "default_audit_max_bytes")]
    pub audit_max_bytes: u64,
    /// Optional path to the `micro-ai` CLI binary used by `swarm-host flywheel train`.
    #[serde(default)]
    pub micro_ai_bin: Option<PathBuf>,
    /// Optional default escalation backend when an engine does not define its own.
    #[serde(default)]
    pub escalation: EscalationSpec,
    /// Optional Colony Medic engine name (e.g. `"medic"`) invoked automatically when `find`
    /// returns 0 matches or `open`/`fs` hits an error.
    #[serde(default)]
    pub medic_engine: Option<String>,
    #[serde(default)]
    pub router: RouterSpec,
    #[serde(default)]
    pub guard: GuardSpec,
    #[serde(default)]
    pub safety: SafetySpec,
    #[serde(default)]
    pub event_sources: Vec<EventSourceSpec>,
    #[serde(default)]
    pub triggers: Vec<TriggerSpec>,
    #[serde(default)]
    pub engines: Vec<EngineSpec>,
}

fn default_version() -> String {
    "0.1".to_string()
}

fn default_max_steps() -> usize {
    8
}

fn default_max_retries() -> usize {
    1
}

fn default_max_loaded_models() -> usize {
    32
}

fn default_idle_timeout_secs() -> u64 {
    60
}

fn default_audit_max_bytes() -> u64 {
    1_048_576
}

impl Default for SwarmConfig {
    fn default() -> Self {
        Self {
            version: default_version(),
            max_steps: default_max_steps(),
            max_retries: default_max_retries(),
            max_loaded_models: default_max_loaded_models(),
            idle_timeout_secs: default_idle_timeout_secs(),
            flywheel_dir: None,
            registry_dir: None,
            audit_log: None,
            audit_max_bytes: default_audit_max_bytes(),
            micro_ai_bin: None,
            escalation: EscalationSpec::default(),
            medic_engine: None,
            router: RouterSpec::default(),
            guard: GuardSpec::default(),
            safety: SafetySpec::default(),
            event_sources: Vec::new(),
            triggers: Vec::new(),
            engines: Vec::new(),
        }
    }
}

impl SwarmConfig {
    /// Load a JSON manifest and resolve relative paths against the manifest's directory.
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let path = path.as_ref();
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read config {}: {e}", path.display()))?;
        let mut cfg: SwarmConfig = serde_json::from_str(&raw)
            .map_err(|e| format!("failed to parse config {}: {e}", path.display()))?;

        let base = path.parent().unwrap_or_else(|| Path::new("."));
        cfg.resolve_paths(base);
        Ok(cfg)
    }

    pub fn resolve_paths(&mut self, base: &Path) {
        if let Some(dir) = &mut self.flywheel_dir {
            *dir = resolve_rel(base, dir);
        }
        if let Some(dir) = &mut self.registry_dir {
            *dir = resolve_rel(base, dir);
        }
        if let Some(log) = &mut self.audit_log {
            *log = resolve_rel(base, log);
        }
        if let Some(bin) = &mut self.micro_ai_bin {
            let s = bin.to_string_lossy();
            if s.contains('/') || s.contains('\\') {
                *bin = resolve_rel(base, bin);
            }
        }
        resolve_escalation(base, &mut self.escalation);
        if let Some(m) = &mut self.router.model {
            *m = resolve_rel(base, m);
        }
        if let Some(h) = &mut self.guard.halt_file {
            *h = resolve_rel(base, h);
        }
        if let Some(p) = &mut self.safety.lockfile {
            *p = resolve_rel(base, p);
        }
        if let Some(p) = &mut self.safety.quarantine_dir {
            *p = resolve_rel(base, p);
        }
        if let Some(p) = &mut self.safety.state_file {
            *p = resolve_rel(base, p);
        }
        for src in &mut self.event_sources {
            let s = src.command.to_string_lossy();
            if s.contains('/') || s.contains('\\') {
                src.command = resolve_rel(base, &src.command);
            }
        }
        for eng in &mut self.engines {
            // Only resolve `command` when it looks like a relative path (contains a separator).
            // Bare binary names (e.g. "pcai") are left for PATH lookup.
            let cmd_str = eng.command.to_string_lossy();
            if cmd_str.contains('/') || cmd_str.contains('\\') {
                eng.command = resolve_rel(base, &eng.command);
            }
            if let Some(m) = &mut eng.model {
                *m = resolve_rel(base, m);
            }
            if let Some(tsv) = &mut eng.log_tsv {
                *tsv = resolve_rel(base, tsv);
            }
            for p in &mut eng.policy.allowed_paths {
                *p = resolve_rel(base, p);
            }
            resolve_escalation(base, &mut eng.escalation);
            for v in &mut eng.quorum.voters {
                *v = resolve_rel(base, v);
            }
        }
    }

    pub fn find_engine(&self, name: &str) -> Option<&EngineSpec> {
        self.engines.iter().find(|e| e.name == name)
    }
}

fn resolve_escalation(base: &Path, esc: &mut EscalationSpec) {
    if let Some(m) = &mut esc.model {
        *m = resolve_rel(base, m);
    }
    if let Some(c) = &mut esc.command {
        let s = c.to_string_lossy();
        if s.contains('/') || s.contains('\\') {
            *c = resolve_rel(base, c);
        }
    }
}

fn resolve_rel(base: &Path, p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}
