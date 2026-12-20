use std::collections::HashMap;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use aiep_core::EngineInfo;
use micro_ai::MicroAi;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::audit::AuditLogger;
use crate::blackboard::Blackboard;
use crate::config::{EngineSpec, EscalationKind, EscalationSpec, RouterKind, SwarmConfig};
use crate::escalation::run_escalation;
use crate::flywheel::FlywheelLogger;
use crate::guard::{resolve_halt_file, SwarmGuard};
use crate::model_pool::ModelPool;
use crate::pipe_client::{probe_info, PipeClient};
use crate::policy::{evaluate, PolicyDecision};
use crate::quorum::{vote_parallel, QuorumReport};
use crate::registry::{load_registry, RegistryTree};
use crate::router::{HierarchicalRouter, MicroAiRouter, RouteStep, Router, RuleRouter};
use crate::safety::{
    check_file_hash, effective_max_auto_tier, ColonyState, MaturityTier, PinLockfile, PinStatus,
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ExecOptions {
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub auto_confirm: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StepOutcome {
    Executed { result: Option<Value> },
    DryRun,
    EngineError { code: String, message: String },
    NeedsConfirm { reason: String },
    Denied { reason: String },
    Failed { message: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepReport {
    pub index: usize,
    pub target: String,
    pub task: String,
    pub raw_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_json: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<PolicyDecision>,
    pub outcome: StepOutcome,
    pub attempts: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub escalated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quorum: Option<QuorumReport>,
    pub elapsed_ms: u128,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SwarmReport {
    pub ok: bool,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub steps: Vec<StepReport>,
    pub elapsed_ms: u128,
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineCheck {
    pub name: String,
    pub enabled: bool,
    pub model_status: String,
    pub binary_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<EngineInfo>,
}

pub struct SwarmHost {
    config: SwarmConfig,
    router: Box<dyn Router>,
    models: ModelPool,
    pipes: HashMap<String, PipeClient>,
    flywheel: FlywheelLogger,
    audit: AuditLogger,
    colony_state: ColonyState,
}

impl SwarmHost {
    /// Initialize the host with lazy-loaded specialist models (LRU pool) and lazy-spawned pipes.
    /// Automatically merges specialists discovered in `config.registry_dir` if set.
    pub fn from_config(mut config: SwarmConfig) -> Result<Self, String> {
        let registry_tree = if let Some(reg_dir) = &config.registry_dir {
            let (tree, discovered) = load_registry(reg_dir)?;
            for spec in discovered {
                if config.find_engine(&spec.name).is_none() {
                    config.engines.push(spec);
                }
            }
            tree
        } else {
            RegistryTree::default()
        };

        let lockfile = config
            .safety
            .lockfile
            .as_deref()
            .and_then(PinLockfile::load);

        let mut models = ModelPool::new(config.max_loaded_models)
            .with_require_pins(config.safety.require_pins);
        let mut pipes = HashMap::new();

        for eng in &config.engines {
            if !eng.enabled {
                continue;
            }
            let pin = eng.model_sha256.clone().or_else(|| {
                lockfile
                    .as_ref()
                    .and_then(|l| l.engines.get(&eng.name))
                    .and_then(|r| r.model_sha256.clone())
            });
            if let Some(model_path) = &eng.model {
                models.register_with_pin(eng.name.clone(), model_path.clone(), pin);
            }
            for (v_idx, v_path) in eng.quorum.voters.iter().enumerate() {
                models.register(format!("__voter:{}:{v_idx}", eng.name), v_path.clone());
            }
            pipes.insert(
                eng.name.clone(),
                PipeClient::new(eng.command.clone(), eng.args.clone()),
            );
        }

        let router: Box<dyn Router> = match config.router.kind {
            RouterKind::Rules => Box::new(RuleRouter::new(config.router.fallback_engine.clone())),
            RouterKind::MicroAi => {
                let path = config
                    .router
                    .model
                    .as_ref()
                    .ok_or_else(|| "router.kind is 'micro_ai' but router.model is not set".to_string())?;
                if let Some(expected) = lockfile.as_ref().and_then(|l| l.router_sha256.as_deref()) {
                    if let PinStatus::Tampered { expected, actual } = check_file_hash(path, expected) {
                        if config.safety.halt_on_tamper {
                            let guard = SwarmGuard::from_spec(&config.guard);
                            let _ = guard.halt(&format!("router model tampered: {}", path.display()));
                        }
                        return Err(format!(
                            "TAMPERED ROUTER MODEL ({}): expected sha256={expected}, got {actual}",
                            path.display()
                        ));
                    }
                }
                let ai = MicroAi::load(path)
                    .map_err(|e| format!("failed to load router model ({}): {e}", path.display()))?;
                Box::new(MicroAiRouter::new(
                    Arc::new(ai),
                    config.router.max_tokens,
                    config.router.fallback_engine.clone(),
                ))
            }
            RouterKind::Hierarchical => Box::new(HierarchicalRouter::from_tree(
                &registry_tree,
                config.router.max_tokens,
                config.router.fallback_engine.clone(),
            )),
        };

        let flywheel = FlywheelLogger::new(config.flywheel_dir.clone());
        let audit = AuditLogger::new(config.audit_log.clone(), config.audit_max_bytes);
        let colony_state = config
            .safety
            .state_file
            .as_deref()
            .map(ColonyState::load)
            .unwrap_or_default();

        Ok(Self {
            config,
            router,
            models,
            pipes,
            flywheel,
            audit,
            colony_state,
        })
    }

    pub fn config(&self) -> &SwarmConfig {
        &self.config
    }

    pub fn has_model(&self, engine_name: &str) -> bool {
        self.models.has_registered(engine_name)
    }

    pub fn model_pool(&self) -> &ModelPool {
        &self.models
    }

    /// Close any `PipeClient` child processes idle longer than `config.idle_timeout_secs`.
    pub fn reap_idle_pipes(&mut self) -> usize {
        if self.config.idle_timeout_secs == 0 {
            return 0;
        }
        let timeout = Duration::from_secs(self.config.idle_timeout_secs);
        let mut closed = 0usize;
        for client in self.pipes.values_mut() {
            if client.shutdown_if_idle(timeout) {
                closed += 1;
            }
        }
        closed
    }

    /// Check manifest engines without crashing on missing binaries or models.
    pub fn check_config(config: &SwarmConfig) -> Vec<EngineCheck> {
        let mut results = Vec::with_capacity(config.engines.len());
        for eng in &config.engines {
            let model_status = match &eng.model {
                None => "none (raw JSON only)".to_string(),
                Some(p) if !eng.enabled => format!("skipped (disabled): {}", p.display()),
                Some(p) => match MicroAi::load(p) {
                    Ok(_) => format!("ok: {}", p.display()),
                    Err(e) => format!("error: {} ({e})", p.display()),
                },
            };

            let (binary_status, info) = if !eng.enabled {
                (format!("skipped (disabled): {}", eng.command.display()), None)
            } else {
                match probe_info(&eng.command) {
                    Ok(i) => (format!("ok (aiep v{})", i.aiep_version), Some(i)),
                    Err(e) => (format!("error: {e}"), None),
                }
            };

            results.push(EngineCheck {
                name: eng.name.clone(),
                enabled: eng.enabled,
                model_status,
                binary_status,
                info,
            });
        }
        results
    }

    pub fn execute(&mut self, prompt: &str, opts: &ExecOptions) -> SwarmReport {
        self.execute_interactive(prompt, opts, None)
    }

    pub fn execute_interactive(
        &mut self,
        prompt: &str,
        opts: &ExecOptions,
        confirm: Option<&mut dyn FnMut(&str, &Value, &str) -> bool>,
    ) -> SwarmReport {
        let total_start = Instant::now();
        let plan = match self.router.route(prompt, &self.config.engines) {
            Ok(p) => p,
            Err(e) => {
                return SwarmReport {
                    ok: false,
                    prompt: prompt.to_string(),
                    error: Some(e),
                    steps: Vec::new(),
                    elapsed_ms: total_start.elapsed().as_millis(),
                };
            }
        };

        self.execute_plan_with_label(prompt.to_string(), plan, opts, confirm)
    }

    pub fn execute_plan(&mut self, steps: Vec<RouteStep>, opts: &ExecOptions) -> SwarmReport {
        self.execute_plan_interactive(steps, opts, None)
    }

    pub fn execute_plan_interactive(
        &mut self,
        steps: Vec<RouteStep>,
        opts: &ExecOptions,
        confirm: Option<&mut dyn FnMut(&str, &Value, &str) -> bool>,
    ) -> SwarmReport {
        self.execute_plan_with_label(format!("<plan: {} steps>", steps.len()), steps, opts, confirm)
    }

    fn execute_plan_with_label(
        &mut self,
        label: String,
        plan: Vec<RouteStep>,
        opts: &ExecOptions,
        mut confirm: Option<&mut dyn FnMut(&str, &Value, &str) -> bool>,
    ) -> SwarmReport {
        let halt_path = resolve_halt_file(self.config.guard.halt_file.as_deref());
        if halt_path.exists() {
            return SwarmReport {
                ok: false,
                prompt: label,
                error: Some(format!(
                    "swarm is HALTED ({} exists; run `swarm-host resume`)",
                    halt_path.display()
                )),
                steps: Vec::new(),
                elapsed_ms: 0,
            };
        }
        self.reap_idle_pipes();
        let total_start = Instant::now();
        let mut blackboard = Blackboard::new();
        let mut reports = Vec::new();
        let mut all_ok = true;

        for (i, step) in plan.into_iter().take(self.config.max_steps).enumerate() {
            let step_idx = i + 1;
            if !step.parallel.is_empty() {
                let group_reports = self.run_parallel_group(
                    step_idx,
                    &step.parallel,
                    step.save_as.as_deref(),
                    &mut blackboard,
                    opts,
                );
                let group_ok = group_reports.iter().all(|r| {
                    matches!(r.outcome, StepOutcome::Executed { .. } | StepOutcome::DryRun)
                });
                reports.extend(group_reports);
                if !group_ok {
                    all_ok = false;
                    break;
                }
                continue;
            }
            let save_alias = step.save_as.clone();
            let mut report = self.run_step(step_idx, step, &mut blackboard, opts, &mut confirm);
            let mut succeeded = matches!(
                report.outcome,
                StepOutcome::Executed { .. } | StepOutcome::DryRun
            );

            // Colony Medic auto-recovery hook: don't give up on the first try!
            if !opts.dry_run {
                if let Some(medic_name) = self.config.medic_engine.clone() {
                    if report.target != medic_name && self.config.find_engine(&medic_name).is_some_and(|e| e.enabled) {
                        // Case A: `find` succeeded with 0 matches -> ask Medic to locate & store solution.
                        let zero_matches = report.target == "find"
                            && matches!(
                                &report.outcome,
                                StepOutcome::Executed { result: Some(v) }
                                    if v.get("total_matches").and_then(Value::as_u64) == Some(0)
                            );
                        if zero_matches {
                            let diag_cmd = json!({
                                "cmd": "diagnose",
                                "engine": report.target,
                                "task": report.task,
                                "error": "no matches found in index",
                            })
                            .to_string();
                            let medic_step = RouteStep {
                                target: medic_name.clone(),
                                task: diag_cmd,
                                save_as: None,
                                parallel: Vec::new(),
                            };
                            let medic_rep = self.run_step(step_idx, medic_step, &mut blackboard, opts, &mut confirm);
                            if let StepOutcome::Executed { result: Some(ref mv) } = medic_rep.outcome {
                                if let Some(rec_path) = mv.get("recovered_path").and_then(Value::as_str) {
                                    let patched = json!({
                                        "total_matches": 1,
                                        "top_path": rec_path,
                                        "recovered_by_medic": true,
                                    });
                                    blackboard.insert(step_idx.to_string(), patched.clone());
                                    if let Some(ref alias) = save_alias {
                                        blackboard.insert(alias.clone(), patched);
                                    }
                                }
                            }
                            reports.push(report);
                            reports.push(medic_rep);
                            continue;
                        }

                        // Case B: step hit an EngineError (e.g. NotFound on open/fs) -> diagnose & retry if recovered.
                        if let StepOutcome::EngineError { ref code, ref message } = report.outcome {
                            let failed_path = report
                                .command_json
                                .as_ref()
                                .and_then(|v| v.get("path").or_else(|| v.get("src")).and_then(Value::as_str))
                                .map(String::from);
                            let diag_cmd = json!({
                                "cmd": "diagnose",
                                "engine": report.target,
                                "task": report.task,
                                "error": format!("{code}: {message}"),
                                "path": failed_path,
                            })
                            .to_string();
                            let medic_step = RouteStep {
                                target: medic_name,
                                task: diag_cmd,
                                save_as: None,
                                parallel: Vec::new(),
                            };
                            let medic_rep = self.run_step(step_idx, medic_step, &mut blackboard, opts, &mut confirm);
                            let recovered_path = match &medic_rep.outcome {
                                StepOutcome::Executed { result: Some(mv) } => {
                                    mv.get("recovered_path").and_then(Value::as_str).map(String::from)
                                }
                                _ => None,
                            };

                            if let (Some(rec_path), Some(mut orig_json)) = (recovered_path, report.command_json.clone()) {
                                if orig_json.get("path").is_some() {
                                    orig_json["path"] = json!(rec_path);
                                } else if orig_json.get("src").is_some() {
                                    orig_json["src"] = json!(rec_path);
                                }
                                let retry_step = RouteStep {
                                    target: report.target.clone(),
                                    task: orig_json.to_string(),
                                    save_as: save_alias.clone(),
                                    parallel: Vec::new(),
                                };
                                reports.push(report);
                                reports.push(medic_rep);
                                report = self.run_step(step_idx, retry_step, &mut blackboard, opts, &mut confirm);
                                succeeded = matches!(
                                    report.outcome,
                                    StepOutcome::Executed { .. } | StepOutcome::DryRun
                                );
                            } else {
                                reports.push(report);
                                reports.push(medic_rep);
                                all_ok = false;
                                break;
                            }
                        }
                    }
                }
            }

            reports.push(report);
            if !succeeded {
                all_ok = false;
                break;
            }
        }

        let report = SwarmReport {
            ok: all_ok,
            prompt: label,
            error: None,
            steps: reports,
            elapsed_ms: total_start.elapsed().as_millis(),
        };
        if !opts.dry_run {
            self.audit.record(&report);
        }
        report
    }

    fn effective_escalation(&self, spec: &EngineSpec) -> (EscalationSpec, String) {
        if spec.escalation.kind != EscalationKind::None {
            (spec.escalation.clone(), format!("__esc:{}", spec.name))
        } else {
            (self.config.escalation.clone(), "__esc:global".to_string())
        }
    }

    fn run_step(
        &mut self,
        index: usize,
        step: RouteStep,
        blackboard: &mut Blackboard,
        opts: &ExecOptions,
        confirm: &mut Option<&mut dyn FnMut(&str, &Value, &str) -> bool>,
    ) -> StepReport {
        let start = Instant::now();
        let resolved_task = blackboard.resolve_template(&step.task);
        let raw_mode = resolved_task.trim_start().starts_with('{');

        let Some(spec) = self.config.find_engine(&step.target).cloned() else {
            return failed_step(
                index,
                &step.target,
                resolved_task,
                raw_mode,
                1,
                false,
                start,
                format!("unknown engine '{}'", step.target),
            );
        };

        if !spec.enabled {
            return failed_step(
                index,
                &step.target,
                resolved_task,
                raw_mode,
                1,
                false,
                start,
                format!("engine '{}' is disabled in config", step.target),
            );
        }

        let max_attempts = if raw_mode { 1 } else { 1 + self.config.max_retries };

        let mut last_error_hint: Option<String> = None;
        let mut final_raw: Option<String> = None;
        let mut final_json: Option<Value> = None;
        let mut final_policy: Option<PolicyDecision> = None;
        let mut final_outcome = StepOutcome::Failed {
            message: "no attempts executed".to_string(),
        };
        let mut attempts = 0usize;
        let mut escalated = false;
        let mut last_quorum: Option<QuorumReport> = None;

        for attempt in 1..=max_attempts {
            attempts = attempt;
            let prompt_for_attempt = match &last_error_hint {
                Some(hint) => format!("{resolved_task} | fix error: {hint}"),
                None => resolved_task.clone(),
            };
            let temp = if attempt == 1 {
                spec.temperature
            } else if spec.temperature <= 1e-4 {
                0.2
            } else {
                spec.temperature
            };

            let (raw_output, q_rep) = match self.synthesize_json(&spec, &prompt_for_attempt, raw_mode, temp) {
                Ok(pair) => pair,
                Err((msg, q_rep)) => {
                    last_quorum = q_rep;
                    final_outcome = StepOutcome::Failed { message: msg.clone() };
                    last_error_hint = Some(msg);
                    break;
                }
            };
            last_quorum = q_rep;

            // Slot-preservation guard: if the prompt contains an unseen literal (filename/ID/path)
            // that the tiny `.mai` dropped or mangled, bypass directly to `nl_fallback_cmd`.
            if !raw_mode
                && spec.nl_fallback_cmd.is_some()
                && literal_slot_dropped(&resolved_task, &raw_output)
            {
                final_raw = Some(raw_output);
                final_outcome = StepOutcome::Failed {
                    message: "specialist dropped literal filename/ID; routing to nl_fallback_cmd".to_string(),
                };
                last_error_hint = Some("dropped literal slot".to_string());
                break;
            }

            match self.eval_and_run_payload(
                &spec,
                index,
                step.save_as.as_deref(),
                &resolved_task,
                raw_mode,
                raw_output,
                blackboard,
                opts,
                confirm,
            ) {
                EvalResult { raw, json, policy, outcome, retryable_err } => {
                    final_raw = Some(raw);
                    final_json = json;
                    final_policy = policy;
                    final_outcome = outcome;
                    if let Some(err) = retryable_err {
                        last_error_hint = Some(err);
                    } else {
                        break;
                    }
                }
            }
        }

        // Optional escalation if specialist exhausted retries with a JSON/engine error.
        let needs_escalation = !raw_mode
            && matches!(
                final_outcome,
                StepOutcome::Failed { .. } | StepOutcome::EngineError { .. }
            );
        if needs_escalation {
            let (esc_spec, pool_key) = self.effective_escalation(&spec);
            let hint = last_error_hint.as_deref().unwrap_or("specialist failed");
            if let Ok(Some(esc_raw)) = run_escalation(
                &esc_spec,
                &pool_key,
                &mut self.models,
                &spec.name,
                &resolved_task,
                hint,
            ) {
                attempts += 1;
                escalated = true;
                let res = self.eval_and_run_payload(
                    &spec,
                    index,
                    step.save_as.as_deref(),
                    &resolved_task,
                    false,
                    esc_raw,
                    blackboard,
                    opts,
                    confirm,
                );
                final_raw = Some(res.raw);
                final_json = res.json.clone();
                final_policy = res.policy;
                if matches!(res.outcome, StepOutcome::Executed { .. }) {
                    if let (Some(fw_dir), Some(payload)) = (&self.config.flywheel_dir, &res.json) {
                        let esc_path = fw_dir.join("escalated").join(format!("{}.tsv", spec.name.replace('/', "_")));
                        if let Ok(compact) = serde_json::to_string(payload) {
                            let _ = self.flywheel.record(&spec.name, Some(&esc_path), &resolved_task, &compact);
                        }
                    }
                }
                final_outcome = res.outcome;
            }
        }

        // Optional lossless natural-language fallback (e.g. `{"cmd":"nl","text":...}`)
        // when a tiny `.mai` drops a literal filename/ID or fails JSON synthesis.
        if !raw_mode
            && matches!(final_outcome, StepOutcome::Failed { .. })
        {
            if let Some(ref nl_cmd) = spec.nl_fallback_cmd {
                let fallback_raw = json!({ "cmd": nl_cmd, "text": resolved_task }).to_string();
                let res = self.eval_and_run_payload(
                    &spec,
                    index,
                    step.save_as.as_deref(),
                    &resolved_task,
                    true, // don't log raw NL fallback as a specialist JSON example
                    fallback_raw,
                    blackboard,
                    opts,
                    confirm,
                );
                final_raw = Some(res.raw);
                final_json = res.json;
                final_policy = res.policy;
                final_outcome = res.outcome;
            }
        }

        let report = StepReport {
            index,
            target: spec.name.clone(),
            task: resolved_task,
            raw_mode,
            raw_output: final_raw,
            command_json: final_json,
            policy: final_policy,
            outcome: final_outcome,
            attempts,
            escalated,
            quorum: last_quorum,
            elapsed_ms: start.elapsed().as_millis(),
        };
        self.update_colony_health(&spec, &report, opts.dry_run);
        report
    }

    fn current_maturity(&self, spec: &EngineSpec) -> MaturityTier {
        self.colony_state
            .engines
            .get(&spec.name)
            .map(|h| h.maturity)
            .unwrap_or(spec.maturity)
    }

    fn update_colony_health(&mut self, spec: &EngineSpec, report: &StepReport, requested_dry_run: bool) {
        let maturity = self.current_maturity(spec);
        match &report.outcome {
            StepOutcome::Executed { .. } => {
                if let Some(msg) = self.colony_state.record_ok(
                    &spec.name,
                    spec.maturity,
                    self.config.safety.promote_after_ok,
                ) {
                    eprintln!("[colony] {msg}");
                }
            }
            StepOutcome::DryRun if maturity == MaturityTier::Shadow && !requested_dry_run => {
                if let Some(msg) = self.colony_state.record_ok(
                    &spec.name,
                    spec.maturity,
                    self.config.safety.promote_after_ok,
                ) {
                    eprintln!("[colony] {msg}");
                }
            }
            StepOutcome::Failed { message } => {
                if message.starts_with("TAMPERED MODEL") && self.config.safety.halt_on_tamper {
                    let guard = SwarmGuard::from_spec(&self.config.guard);
                    let _ = guard.halt(message);
                    eprintln!("[ALARM] {message} — global HALT triggered!");
                }
                if let Some(alarm) = self.colony_state.record_error(
                    &spec.name,
                    spec.maturity,
                    message,
                    &self.config.safety,
                ) {
                    eprintln!("[colony] {alarm}");
                }
            }
            StepOutcome::EngineError { code, message } => {
                let err_str = format!("{code}: {message}");
                if let Some(alarm) = self.colony_state.record_error(
                    &spec.name,
                    spec.maturity,
                    &err_str,
                    &self.config.safety,
                ) {
                    eprintln!("[colony] {alarm}");
                }
            }
            StepOutcome::Denied { reason } => {
                if let Some(alarm) = self.colony_state.record_error(
                    &spec.name,
                    spec.maturity,
                    reason,
                    &self.config.safety,
                ) {
                    eprintln!("[colony] {alarm}");
                }
            }
            _ => {}
        }
        if let Some(path) = &self.config.safety.state_file {
            let _ = self.colony_state.save(path);
        }
    }

    fn run_parallel_group(
        &mut self,
        group_index: usize,
        branches: &[RouteStep],
        group_save_as: Option<&str>,
        blackboard: &mut Blackboard,
        opts: &ExecOptions,
    ) -> Vec<StepReport> {
        struct PreparedBranch {
            spec: Option<EngineSpec>,
            target: String,
            task: String,
            save_as: Option<String>,
            raw_mode: bool,
            voters: Vec<Arc<MicroAi>>,
            load_err: Option<String>,
        }

        let mut prepared = Vec::with_capacity(branches.len());
        for b in branches {
            let resolved_task = blackboard.resolve_template(&b.task);
            let raw_mode = resolved_task.trim_start().starts_with('{');
            let spec = self.config.find_engine(&b.target).cloned();
            let mut voters = Vec::new();
            let mut load_err = None;
            if let Some(ref sp) = spec {
                if sp.enabled && !raw_mode {
                    match self.load_voters(sp) {
                        Ok(v) => voters = v,
                        Err(e) => load_err = Some(e),
                    }
                }
            }
            prepared.push(PreparedBranch {
                spec,
                target: b.target.clone(),
                task: resolved_task,
                save_as: b.save_as.clone(),
                raw_mode,
                voters,
                load_err,
            });
        }

        let dry_run = opts.dry_run;
        let auto_confirm = opts.auto_confirm;

        let branch_outputs: Vec<(StepReport, Option<String>, Option<EngineSpec>)> = thread::scope(|s| {
            let handles: Vec<_> = prepared
                .into_iter()
                .map(|pb| {
                    s.spawn(move || {
                        let start = Instant::now();
                        let Some(spec) = pb.spec else {
                            return (
                                failed_step(
                                    group_index,
                                    &pb.target,
                                    pb.task,
                                    pb.raw_mode,
                                    1,
                                    false,
                                    start,
                                    format!("unknown engine '{}'", pb.target),
                                ),
                                pb.save_as,
                                None,
                            );
                        };
                        if !spec.enabled {
                            return (
                                failed_step(
                                    group_index,
                                    &spec.name,
                                    pb.task,
                                    pb.raw_mode,
                                    1,
                                    false,
                                    start,
                                    format!("engine '{}' is disabled in config", spec.name),
                                ),
                                pb.save_as,
                                Some(spec),
                            );
                        }
                        if let Some(err) = pb.load_err {
                            return (
                                failed_step(
                                    group_index,
                                    &spec.name,
                                    pb.task,
                                    pb.raw_mode,
                                    1,
                                    false,
                                    start,
                                    err,
                                ),
                                pb.save_as,
                                Some(spec),
                            );
                        }

                        let (raw_output, q_rep) = if pb.raw_mode {
                            (pb.task.trim().to_string(), None)
                        } else if pb.voters.len() > 1 {
                            let q = vote_parallel(
                                &pb.voters,
                                &pb.task,
                                spec.max_tokens,
                                spec.temperature,
                                spec.quorum.min_agree,
                            );
                            match q.winning_json {
                                Some(w) => (w, Some(q.report)),
                                None => {
                                    return (
                                        StepReport {
                                            index: group_index,
                                            target: spec.name.clone(),
                                            task: pb.task,
                                            raw_mode: false,
                                            raw_output: q.raw_outputs.first().cloned(),
                                            command_json: None,
                                            policy: None,
                                            outcome: StepOutcome::Failed {
                                                message: format!(
                                                    "quorum split ({}/{} agreed, need {})",
                                                    q.report.agreeing,
                                                    q.report.total_voters,
                                                    q.report.required
                                                ),
                                            },
                                            attempts: 1,
                                            escalated: false,
                                            quorum: Some(q.report),
                                            elapsed_ms: start.elapsed().as_millis(),
                                        },
                                        pb.save_as,
                                        Some(spec),
                                    );
                                }
                            }
                        } else if let Some(model) = pb.voters.first() {
                            (model.complete(&pb.task, spec.max_tokens, spec.temperature), None)
                        } else {
                            return (
                                failed_step(
                                    group_index,
                                    &spec.name,
                                    pb.task,
                                    false,
                                    1,
                                    false,
                                    start,
                                    format!("engine '{}' has no .mai model configured", spec.name),
                                ),
                                pb.save_as,
                                Some(spec),
                            );
                        };

                        let command_json: Value = match serde_json::from_str(raw_output.trim()) {
                            Ok(v) => v,
                            Err(e) => {
                                return (
                                    StepReport {
                                        index: group_index,
                                        target: spec.name.clone(),
                                        task: pb.task,
                                        raw_mode: pb.raw_mode,
                                        raw_output: Some(raw_output),
                                        command_json: None,
                                        policy: None,
                                        outcome: StepOutcome::Failed {
                                            message: format!("invalid AIEP JSON: {e}"),
                                        },
                                        attempts: 1,
                                        escalated: false,
                                        quorum: q_rep,
                                        elapsed_ms: start.elapsed().as_millis(),
                                    },
                                    pb.save_as,
                                    Some(spec),
                                );
                            }
                        };

                        let decision = evaluate(&spec.policy, &command_json);
                        let outcome = match &decision {
                            PolicyDecision::Deny { reason } => StepOutcome::Denied {
                                reason: reason.clone(),
                            },
                            PolicyDecision::NeedsConfirm { reason, .. } if !auto_confirm && !dry_run => {
                                StepOutcome::NeedsConfirm {
                                    reason: reason.clone(),
                                }
                            }
                            PolicyDecision::Allow { .. } | PolicyDecision::NeedsConfirm { .. } => {
                                if dry_run {
                                    StepOutcome::DryRun
                                } else {
                                    let mut client = PipeClient::new(spec.command.clone(), spec.args.clone());
                                    match client.send(&command_json) {
                                        Ok(resp) if resp.ok => StepOutcome::Executed { result: resp.result },
                                        Ok(resp) => {
                                            let (code, message) = match resp.error {
                                                Some(e) => (format!("{:?}", e.code), e.message),
                                                None => ("unknown".into(), "engine returned ok=false".into()),
                                            };
                                            StepOutcome::EngineError { code, message }
                                        }
                                        Err(message) => StepOutcome::Failed { message },
                                    }
                                }
                            }
                        };

                        (
                            StepReport {
                                index: group_index,
                                target: spec.name.clone(),
                                task: pb.task,
                                raw_mode: pb.raw_mode,
                                raw_output: Some(raw_output),
                                command_json: Some(command_json),
                                policy: Some(decision),
                                outcome,
                                attempts: 1,
                                escalated: false,
                                quorum: q_rep,
                                elapsed_ms: start.elapsed().as_millis(),
                            },
                            pb.save_as,
                            Some(spec),
                        )
                    })
                })
                .collect();

            handles
                .into_iter()
                .map(|h| h.join().expect("parallel branch thread panicked"))
                .collect()
        });

        let mut merged_results = Vec::new();
        let mut final_reports = Vec::with_capacity(branch_outputs.len());
        for (rep, save_as, spec_opt) in branch_outputs {
            if let StepOutcome::Executed { result: Some(ref val) } = rep.outcome {
                merged_results.push(val.clone());
                if let Some(alias) = save_as {
                    blackboard.insert(alias, val.clone());
                }
                if !rep.raw_mode {
                    if let (Some(spec), Some(payload)) = (spec_opt.as_ref(), rep.command_json.as_ref()) {
                        if let Ok(compact) = serde_json::to_string(payload) {
                            let _ = self.flywheel.record(
                                &spec.name,
                                spec.log_tsv.as_deref(),
                                &rep.task,
                                &compact,
                            );
                        }
                    }
                }
            }
            final_reports.push(rep);
        }

        let arr = json!(merged_results);
        blackboard.insert(group_index.to_string(), arr.clone());
        if let Some(alias) = group_save_as {
            blackboard.insert(alias.to_string(), arr);
        }

        final_reports
    }

    fn load_voters(&mut self, spec: &EngineSpec) -> Result<Vec<Arc<MicroAi>>, String> {
        let mut voters = Vec::new();
        if let Some(primary) = self.models.get_or_load(&spec.name)? {
            voters.push(primary);
        }
        for i in 0..spec.quorum.voters.len() {
            let key = format!("__voter:{}:{i}", spec.name);
            if let Some(v) = self.models.get_or_load(&key)? {
                voters.push(v);
            }
        }
        Ok(voters)
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_and_run_payload(
        &mut self,
        spec: &EngineSpec,
        index: usize,
        save_as: Option<&str>,
        resolved_task: &str,
        raw_mode: bool,
        raw_output: String,
        blackboard: &mut Blackboard,
        opts: &ExecOptions,
        confirm: &mut Option<&mut dyn FnMut(&str, &Value, &str) -> bool>,
    ) -> EvalResult {
        let command_json: Value = match serde_json::from_str(raw_output.trim()) {
            Ok(v) => v,
            Err(e) => {
                let msg = format!("invalid AIEP JSON: {e}");
                return EvalResult {
                    raw: raw_output,
                    json: None,
                    policy: None,
                    outcome: StepOutcome::Failed { message: msg.clone() },
                    retryable_err: Some(msg),
                };
            }
        };

        let maturity = self.current_maturity(spec);
        let mut effective_policy = spec.policy.clone();
        effective_policy.max_auto_tier =
            effective_max_auto_tier(spec.policy.max_auto_tier, maturity);
        let effective_dry_run = opts.dry_run || maturity == MaturityTier::Shadow;

        let decision = evaluate(&effective_policy, &command_json);
        let outcome = match &decision {
            PolicyDecision::Deny { reason } => StepOutcome::Denied {
                reason: reason.clone(),
            },
            PolicyDecision::NeedsConfirm { reason, .. } if !opts.auto_confirm && !effective_dry_run => {
                let approved = confirm
                    .as_mut()
                    .map(|cb| cb(&spec.name, &command_json, reason))
                    .unwrap_or(false);
                if approved {
                    self.dispatch_to_pipe(
                        spec,
                        index,
                        save_as,
                        resolved_task,
                        raw_mode,
                        &command_json,
                        blackboard,
                    )
                } else {
                    StepOutcome::NeedsConfirm {
                        reason: reason.clone(),
                    }
                }
            }
            PolicyDecision::Allow { .. } | PolicyDecision::NeedsConfirm { .. } => {
                if effective_dry_run {
                    StepOutcome::DryRun
                } else {
                    self.dispatch_to_pipe(
                        spec,
                        index,
                        save_as,
                        resolved_task,
                        raw_mode,
                        &command_json,
                        blackboard,
                    )
                }
            }
        };

        let retryable_err = match &outcome {
            StepOutcome::EngineError { code, message } => Some(format!("{code}: {message}")),
            _ => None,
        };

        EvalResult {
            raw: raw_output,
            json: Some(command_json),
            policy: Some(decision),
            outcome,
            retryable_err,
        }
    }

    fn synthesize_json(
        &mut self,
        spec: &EngineSpec,
        task: &str,
        raw_mode: bool,
        temperature: f32,
    ) -> Result<(String, Option<QuorumReport>), (String, Option<QuorumReport>)> {
        if raw_mode {
            return Ok((task.trim().to_string(), None));
        }
        let voters = self.load_voters(spec).map_err(|e| (e, None))?;
        if voters.is_empty() {
            return Err((
                format!(
                    "engine '{}' has no .mai model configured; pass raw JSON or set `model` in swarm.json",
                    spec.name
                ),
                None,
            ));
        }
        if voters.len() > 1 {
            let q = vote_parallel(&voters, task, spec.max_tokens, temperature, spec.quorum.min_agree);
            match q.winning_json {
                Some(winning) => Ok((winning, Some(q.report))),
                None => Err((
                    format!(
                        "quorum split ({}/{} agreed, need {})",
                        q.report.agreeing, q.report.total_voters, q.report.required
                    ),
                    Some(q.report),
                )),
            }
        } else {
            Ok((voters[0].complete(task, spec.max_tokens, temperature), None))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_to_pipe(
        &mut self,
        spec: &EngineSpec,
        index: usize,
        save_as: Option<&str>,
        task: &str,
        raw_mode: bool,
        payload: &Value,
        blackboard: &mut Blackboard,
    ) -> StepOutcome {
        let Some(client) = self.pipes.get_mut(&spec.name) else {
            return StepOutcome::Failed {
                message: format!("no pipe client registered for '{}'", spec.name),
            };
        };

        match client.send(payload) {
            Ok(resp) if resp.ok => {
                if let Some(val) = &resp.result {
                    blackboard.insert(index.to_string(), val.clone());
                    if let Some(alias) = save_as {
                        blackboard.insert(alias.to_string(), val.clone());
                    }
                }
                if !raw_mode {
                    if let Ok(compact) = serde_json::to_string(payload) {
                        let _ = self.flywheel.record(
                            &spec.name,
                            spec.log_tsv.as_deref(),
                            task,
                            &compact,
                        );
                    }
                }
                StepOutcome::Executed { result: resp.result }
            }
            Ok(resp) => {
                let (code, message) = match resp.error {
                    Some(e) => (format!("{:?}", e.code), e.message),
                    None => ("unknown".to_string(), "engine returned ok=false".to_string()),
                };
                StepOutcome::EngineError { code, message }
            }
            Err(message) => StepOutcome::Failed { message },
        }
    }
}

struct EvalResult {
    raw: String,
    json: Option<Value>,
    policy: Option<PolicyDecision>,
    outcome: StepOutcome,
    retryable_err: Option<String>,
}

/// Detect high-entropy literal tokens (filenames with `_`/`.`/`/`, long identifiers, or mixed
/// letter+digit IDs like `Gemini_Generated_Image_d7s76yd7s76yd7s7`) that a tiny `.mai` dropped.
fn literal_slot_dropped(prompt: &str, generated: &str) -> bool {
    let gen_lower = generated.to_ascii_lowercase();
    for raw in prompt.split_whitespace() {
        let tok = raw.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '?' | '!' | '(' | ')'));
        if tok.len() < 4 {
            continue;
        }
        let has_alpha = tok.chars().any(|c| c.is_ascii_alphabetic());
        let has_digit = tok.chars().any(|c| c.is_ascii_digit());
        let is_size_unit = tok.to_ascii_lowercase().ends_with("mb") || tok.to_ascii_lowercase().ends_with("gb");
        let is_literal = tok.contains('_')
            || tok.contains('/')
            || tok.len() >= 14
            || (has_alpha && has_digit && !is_size_unit);
        if is_literal && !gen_lower.contains(&tok.to_ascii_lowercase()) {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn failed_step(
    index: usize,
    target: &str,
    task: String,
    raw_mode: bool,
    attempts: usize,
    escalated: bool,
    start: Instant,
    message: String,
) -> StepReport {
    StepReport {
        index,
        target: target.to_string(),
        task,
        raw_mode,
        raw_output: None,
        command_json: None,
        policy: None,
        outcome: StepOutcome::Failed { message },
        attempts,
        escalated,
        quorum: None,
        elapsed_ms: start.elapsed().as_millis(),
    }
}
