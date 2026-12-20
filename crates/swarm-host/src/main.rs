use std::fs;
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::{Command as ProcCommand, ExitCode, Stdio};
use std::sync::mpsc;
use std::thread;

use aiep_core::EventEnvelope;
use clap::{Parser, Subcommand};
use serde::Deserialize;
use serde_json::{json, Value};
use swarm_host::audit;
use swarm_host::blackboard::Blackboard;
use swarm_host::flywheel::{collect_stats, dedup_file, retrain_specialist, FlywheelLogger};
use swarm_host::guard::{event_matches, GuardDecision, SwarmGuard};
use swarm_host::mcp;
use swarm_host::registry::load_registry;
use swarm_host::safety::{
    generate_lockfile, quarantine_model, verify_pins, ColonyState, MaturityTier, PinLockfile,
    PinStatus,
};
use swarm_host::skill_compiler::{compile_skill, train_branch_router, CompileOptions};
use swarm_host::{ExecOptions, RouteStep, StepOutcome, SwarmConfig, SwarmHost, SwarmReport};

#[derive(Parser)]
#[command(name = "swarm-host", about = "Orchestrate micro-ai specialists over AIEP engines")]
struct Cli {
    /// Path to the JSON swarm manifest
    #[arg(long, short, default_value = "swarm.json", global = true)]
    config: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List configured engines, domains, models, and policy tiers
    List,
    /// Validate manifest, test-load .mai models, and probe `<engine> info`
    Check,
    /// Route and execute a single prompt
    Run {
        /// User intent (or `@engine <task>` / `@engine {"cmd":...}`)
        prompt: String,
        /// Route, generate JSON, and evaluate policy without calling the engine
        #[arg(long)]
        dry_run: bool,
        /// Auto-approve commands that require confirmation
        #[arg(long, short = 'y')]
        yes: bool,
        /// Print full structured SwarmReport as JSON
        #[arg(long)]
        json: bool,
    },
    /// Execute an explicit JSON array of RouteSteps from a file (or `-` for stdin)
    Chain {
        /// Path to a JSON file containing `[{"target":"...","task":"..."}]`, or `-` for stdin
        plan: PathBuf,
        #[arg(long)]
        dry_run: bool,
        #[arg(long, short = 'y')]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    /// Interactive prompt loop
    Repl {
        #[arg(long)]
        dry_run: bool,
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Persistent NDJSON mode: 1 `{"prompt":"...","dry_run":false}` per line -> SwarmReport JSON
    Pipe,
    /// Inspect, deduplicate, and retrain specialists from flywheel TSV logs
    Flywheel {
        #[command(subcommand)]
        action: FlywheelAction,
    },
    /// Watch configured AIEP v0.2 event sources and fire matching trigger rules
    Watch {
        #[arg(long)]
        dry_run: bool,
        /// Optional limit on processed events (useful for testing/scripting)
        #[arg(long)]
        max_events: Option<usize>,
    },
    /// Global emergency kill-switch: block all swarm actions until `resume`
    Halt {
        #[arg(long, default_value = "manual halt")]
        reason: String,
    },
    /// Clear the emergency kill-switch created by `halt`
    Resume,
    /// Show audit-log run counts, latency percentiles, and registered model footprint
    Stats {
        #[arg(long)]
        json: bool,
    },
    /// Run `swarm-host` as a JSON-RPC 2.0 MCP stdio server
    Mcp,
    /// Manage auto-discovered `registry/` specialists, branch routers, and skill compilation
    Registry {
        #[command(subcommand)]
        action: RegistryAction,
    },
    /// Colony safety: SHA-256 nestmate pinning, verification, maturity tiers, and quarantine
    Safety {
        #[command(subcommand)]
        action: SafetyAction,
    },
}

#[derive(Subcommand)]
enum SafetyAction {
    /// Pin SHA-256 hashes of all enabled `.mai` models and binaries into the lockfile
    Pin,
    /// Verify all enabled `.mai` models and binaries against pinned SHA-256 hashes
    Verify,
    /// Show maturity tier, health counts, and rework flags for each engine
    Status,
    /// Manually promote an engine's maturity tier (`shadow -> probation -> active`)
    Promote { engine: String },
    /// Manually demote an engine to `probation` and flag it as needing rework
    Demote {
        engine: String,
        #[arg(long, default_value = "manual demotion")]
        reason: String,
    },
    /// Move a suspect or malfunctioning `.mai` model into `quarantine_dir`
    Quarantine {
        engine: String,
        #[arg(long, default_value = "manual quarantine")]
        reason: String,
    },
}

#[derive(Subcommand)]
enum RegistryAction {
    /// List discovered domains, routers, and specialists in `registry_dir`
    List,
    /// Compile repeated verified TSV pairs into a new Q8 specialist inside `registry/`
    Compile {
        /// Domain folder (e.g. `fs`, `image`, `sys`)
        domain: String,
        /// New specialist name (e.g. `blur`, `cleanup`)
        skill: String,
        /// Optional group subfolder (e.g. `filters` -> `image/filters/blur`)
        #[arg(long)]
        group: Option<String>,
        /// Source TSV (defaults to `flywheel_dir/escalated/<domain>.tsv` or `flywheel_dir/<domain>.tsv`)
        #[arg(long)]
        from: Option<PathBuf>,
        /// Minimum occurrence count in source TSV
        #[arg(long, default_value_t = 1)]
        min_count: usize,
        /// Target augmented row count for training
        #[arg(long, default_value_t = 200)]
        augment: usize,
        #[arg(long, default_value = "nano")]
        preset: String,
        #[arg(long, default_value_t = 400)]
        steps: usize,
        #[arg(long)]
        dry_run: bool,
    },
    /// Retrain a single branch router (`root`, `<domain>`, or `<domain>/<group>`)
    TrainRouter {
        branch: String,
        #[arg(long, default_value = "nano")]
        preset: String,
        #[arg(long, default_value_t = 400)]
        steps: usize,
    },
}

#[derive(Subcommand)]
enum FlywheelAction {
    /// Show logged row counts for each engine's flywheel TSV
    Status,
    /// Deduplicate flywheel TSV log(s) in place
    Dedup {
        /// Optional single engine name (omit to deduplicate all)
        engine: Option<String>,
    },
    /// Retrain (and quantize if ending in `_q8.mai`) a specialist via `micro-ai`
    Train {
        engine: String,
        /// Optional override TSV path instead of the flywheel log
        #[arg(long)]
        data: Option<PathBuf>,
        #[arg(long, default_value = "nano")]
        preset: String,
        #[arg(long, default_value_t = 1000)]
        steps: usize,
    },
}

#[derive(Deserialize)]
struct PipeRequest {
    prompt: String,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    auto_confirm: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let cfg = match SwarmConfig::load(&cli.config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    match cli.command {
        Commands::List => {
            println!("aiep-swarm v{} ({} engines)", cfg.version, cfg.engines.len());
            for eng in &cfg.engines {
                let state = if eng.enabled { "enabled" } else { "disabled" };
                let model = eng
                    .model
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "none".to_string());
                println!(
                    "  - {:<12} [{}] domain={:<8} model={:<24} default={} max_auto={}",
                    eng.name,
                    state,
                    eng.domain,
                    model,
                    eng.policy.default_tier,
                    eng.policy.max_auto_tier
                );
            }
            ExitCode::SUCCESS
        }
        Commands::Check => {
            let checks = SwarmHost::check_config(&cfg);
            let mut any_err = false;
            for c in checks {
                let tag = if !c.enabled {
                    "SKIP"
                } else if c.model_status.starts_with("error:") || c.binary_status.starts_with("error:") {
                    any_err = true;
                    "FAIL"
                } else {
                    "OK  "
                };
                println!("[{tag}] {}", c.name);
                println!("       model : {}", c.model_status);
                println!("       binary: {}", c.binary_status);
            }
            if any_err {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Commands::Run {
            prompt,
            dry_run,
            yes,
            json,
        } => {
            let mut host = match SwarmHost::from_config(cfg) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let opts = ExecOptions {
                dry_run,
                auto_confirm: yes,
            };
            let report = if !yes && !dry_run && !json && io::stdin().is_terminal() {
                let mut cb = prompt_confirm;
                host.execute_interactive(&prompt, &opts, Some(&mut cb))
            } else {
                host.execute(&prompt, &opts)
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
            } else {
                print_report(&report);
            }
            if report.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Commands::Chain {
            plan,
            dry_run,
            yes,
            json,
        } => {
            let raw = if plan.as_os_str() == "-" {
                let mut buf = String::new();
                if let Err(e) = io::stdin().read_to_string(&mut buf) {
                    eprintln!("error reading stdin: {e}");
                    return ExitCode::FAILURE;
                }
                buf
            } else {
                match fs::read_to_string(&plan) {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("error reading {}: {e}", plan.display());
                        return ExitCode::FAILURE;
                    }
                }
            };
            let steps: Vec<RouteStep> = match serde_json::from_str(&raw) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("error parsing plan JSON: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let mut host = match SwarmHost::from_config(cfg) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let opts = ExecOptions {
                dry_run,
                auto_confirm: yes,
            };
            let report = if !yes && !dry_run && !json && plan.as_os_str() != "-" && io::stdin().is_terminal() {
                let mut cb = prompt_confirm;
                host.execute_plan_interactive(steps, &opts, Some(&mut cb))
            } else {
                host.execute_plan(steps, &opts)
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
            } else {
                print_report(&report);
            }
            if report.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Commands::Repl { dry_run, yes } => {
            let mut host = match SwarmHost::from_config(cfg) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let stdin = io::stdin();
            let mut stdout = io::stdout();
            let opts = ExecOptions {
                dry_run,
                auto_confirm: yes,
            };
            println!("aiep-swarm REPL (type `exit` or `quit` to leave)");
            loop {
                print!("swarm> ");
                let _ = stdout.flush();
                let mut line = String::new();
                match stdin.lock().read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if trimmed == "exit" || trimmed == "quit" {
                            break;
                        }
                        let report = if !yes && !dry_run && io::stdin().is_terminal() {
                            let mut cb = prompt_confirm;
                            host.execute_interactive(trimmed, &opts, Some(&mut cb))
                        } else {
                            host.execute(trimmed, &opts)
                        };
                        print_report(&report);
                    }
                    Err(e) => {
                        eprintln!("read error: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Commands::Pipe => {
            let mut host = match SwarmHost::from_config(cfg) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let stdin = io::stdin();
            let mut stdout = io::stdout().lock();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let report = match serde_json::from_str::<PipeRequest>(trimmed) {
                    Ok(req) => host.execute(
                        &req.prompt,
                        &ExecOptions {
                            dry_run: req.dry_run,
                            auto_confirm: req.auto_confirm,
                        },
                    ),
                    Err(e) => SwarmReport {
                        ok: false,
                        prompt: trimmed.to_string(),
                        error: Some(format!("invalid pipe request JSON: {e}")),
                        steps: Vec::new(),
                        elapsed_ms: 0,
                    },
                };
                if let Ok(encoded) = serde_json::to_string(&report) {
                    let _ = writeln!(stdout, "{encoded}");
                    let _ = stdout.flush();
                }
            }
            ExitCode::SUCCESS
        }
        Commands::Flywheel { action } => match action {
            FlywheelAction::Status => {
                let stats = collect_stats(&cfg);
                if stats.is_empty() {
                    println!("No flywheel TSV logs found yet.");
                } else {
                    for s in stats {
                        println!(
                            "  - {:<12} total={:<6} unique={:<6} bytes={:<8} {}",
                            s.engine,
                            s.total_rows,
                            s.unique_rows,
                            s.bytes,
                            s.path.display()
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            FlywheelAction::Dedup { engine } => {
                let logger = FlywheelLogger::new(cfg.flywheel_dir.clone());
                let targets: Vec<_> = cfg
                    .engines
                    .iter()
                    .filter(|e| engine.as_deref().map_or(true, |n| e.name == n))
                    .collect();
                for eng in targets {
                    if let Some(path) = logger.resolve_path(&eng.name, eng.log_tsv.as_deref()) {
                        if path.is_file() {
                            match dedup_file(&path) {
                                Ok((before, after)) => {
                                    println!("  - {:<12} {before} -> {after} rows ({})", eng.name, path.display());
                                }
                                Err(e) => {
                                    eprintln!("error deduplicating {}: {e}", eng.name);
                                    return ExitCode::FAILURE;
                                }
                            }
                        }
                    }
                }
                ExitCode::SUCCESS
            }
            FlywheelAction::Train {
                engine,
                data,
                preset,
                steps,
            } => match retrain_specialist(&cfg, &engine, data.as_deref(), &preset, steps) {
                Ok(()) => {
                    println!("retrained specialist '{engine}' successfully");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            },
        },
        Commands::Watch { dry_run, max_events } => run_watch(cfg, dry_run, max_events),
        Commands::Halt { reason } => {
            let guard = SwarmGuard::from_spec(&cfg.guard);
            match guard.halt(&reason) {
                Ok(()) => {
                    println!("HALTED: created {} (reason: {reason})", guard.halt_file().display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Resume => {
            let guard = SwarmGuard::from_spec(&cfg.guard);
            match guard.resume() {
                Ok(true) => {
                    println!("RESUMED: removed {}", guard.halt_file().display());
                    ExitCode::SUCCESS
                }
                Ok(false) => {
                    println!("not halted ({} does not exist)", guard.halt_file().display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Stats { json } => {
            let s = audit::summarize(&cfg);
            if json {
                println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default());
            } else {
                println!(
                    "models : {} registered ({:.1} KB on disk)",
                    s.registered_models,
                    (s.total_model_bytes as f64) / 1024.0
                );
                println!(
                    "runs   : {} total ({} ok, {} failed, {} escalated)",
                    s.total_runs, s.succeeded, s.failed, s.escalated_runs
                );
                if s.total_runs > 0 {
                    println!(
                        "latency: avg={:.1} ms | p50={} ms | p95={} ms",
                        s.avg_ms, s.p50_ms, s.p95_ms
                    );
                }
                if !s.engine_calls.is_empty() {
                    println!("engines:");
                    for (name, count) in &s.engine_calls {
                        println!("  - {:<12} {} calls", name, count);
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Commands::Mcp => {
            let mut host = match SwarmHost::from_config(cfg) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            match mcp::run_mcp(&mut host) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("mcp error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Registry { action } => match action {
            RegistryAction::List => {
                let Some(dir) = &cfg.registry_dir else {
                    println!("No `registry_dir` configured in manifest.");
                    return ExitCode::SUCCESS;
                };
                match load_registry(dir) {
                    Ok((tree, _)) => {
                        println!(
                            "registry: {} ({} specialists, l1_router={})",
                            tree.root.display(),
                            tree.specialists.len(),
                            tree.l1_router.is_some()
                        );
                        for (d, _) in &tree.domain_routers {
                            println!("  [L2 router] {d}/router.mai");
                        }
                        for (dg, _) in &tree.group_routers {
                            println!("  [L3 router] {dg}/router.mai");
                        }
                        for sp in &tree.specialists {
                            let state = if sp.enabled { "enabled" } else { "disabled" };
                            let has_mai = if sp.model.is_some() { "mai" } else { "raw" };
                            println!("  - {:<28} [{}] ({}) keywords={:?}", sp.id, state, has_mai, sp.keywords);
                        }
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("error: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
            RegistryAction::Compile {
                domain,
                skill,
                group,
                from,
                min_count,
                augment,
                preset,
                steps,
                dry_run,
            } => {
                let opts = CompileOptions {
                    domain: &domain,
                    skill_name: &skill,
                    group: group.as_deref(),
                    from_tsv: from.as_deref(),
                    min_count,
                    target_rows: augment,
                    preset: &preset,
                    steps,
                    dry_run,
                };
                match compile_skill(&cfg, &opts) {
                    Ok(rep) => {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("error: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
            RegistryAction::TrainRouter {
                branch,
                preset,
                steps,
            } => {
                let Some(dir) = &cfg.registry_dir else {
                    eprintln!("error: no `registry_dir` configured in manifest");
                    return ExitCode::FAILURE;
                };
                let (tree, _) = match load_registry(dir) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("error: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                match train_branch_router(&cfg, &tree, &branch, &preset, steps) {
                    Ok((path, rows)) => {
                        println!("trained branch router '{branch}' ({rows} rows) -> {}", path.display());
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("error: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
        },
        Commands::Safety { action } => match action {
            SafetyAction::Pin => {
                let lock_path = cfg
                    .safety
                    .lockfile
                    .clone()
                    .unwrap_or_else(|| cli.config.with_extension("lock.json"));
                match generate_lockfile(&cfg).and_then(|l| l.save(&lock_path).map(|()| l)) {
                    Ok(lock) => {
                        println!(
                            "pinned {} engines (router={}) -> {}",
                            lock.engines.len(),
                            lock.router_sha256.is_some(),
                            lock_path.display()
                        );
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("error: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
            SafetyAction::Verify => {
                let lock_path = cfg
                    .safety
                    .lockfile
                    .clone()
                    .unwrap_or_else(|| cli.config.with_extension("lock.json"));
                let lock = PinLockfile::load(&lock_path);
                let entries = verify_pins(&cfg, lock.as_ref());
                let mut any_bad = false;
                for e in entries {
                    let m_bad = matches!(e.model_status, PinStatus::Tampered { .. } | PinStatus::Missing { .. });
                    let b_bad = matches!(e.binary_status, PinStatus::Tampered { .. } | PinStatus::Missing { .. });
                    if m_bad || b_bad {
                        any_bad = true;
                    }
                    let tag = if m_bad || b_bad {
                        "FAIL"
                    } else if e.model_status == PinStatus::Unpinned {
                        "WARN"
                    } else {
                        "OK  "
                    };
                    println!("[{tag}] {:<12} model={:?} | binary={:?}", e.name, e.model_status, e.binary_status);
                }
                if any_bad {
                    ExitCode::FAILURE
                } else {
                    ExitCode::SUCCESS
                }
            }
            SafetyAction::Status => {
                let state = cfg
                    .safety
                    .state_file
                    .as_deref()
                    .map(ColonyState::load)
                    .unwrap_or_default();
                for eng in cfg.engines.iter().filter(|e| e.enabled) {
                    if let Some(h) = state.engines.get(&eng.name) {
                        let rework = if h.needs_rework { " [NEEDS REWORK]" } else { "" };
                        println!(
                            "  - {:<12} maturity={:<9} ok={:<4} streak={:<3} err={:<3}{rework}",
                            eng.name, h.maturity, h.total_ok, h.consecutive_ok, h.total_errors
                        );
                    } else {
                        println!(
                            "  - {:<12} maturity={:<9} ok=0    streak=0   err=0",
                            eng.name, eng.maturity
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            SafetyAction::Promote { engine } => {
                let Some(state_path) = &cfg.safety.state_file else {
                    eprintln!("error: `safety.state_file` is not configured");
                    return ExitCode::FAILURE;
                };
                let Some(eng) = cfg.find_engine(&engine) else {
                    eprintln!("error: unknown engine '{engine}'");
                    return ExitCode::FAILURE;
                };
                let mut state = ColonyState::load(state_path);
                let h = state.entry_for(&engine, eng.maturity);
                h.maturity = match h.maturity {
                    MaturityTier::Shadow => MaturityTier::Probation,
                    MaturityTier::Probation | MaturityTier::Active => MaturityTier::Active,
                };
                h.needs_rework = false;
                h.consecutive_ok = 0;
                let new_tier = h.maturity;
                if let Err(e) = state.save(state_path) {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
                println!("promoted '{engine}' -> {new_tier}");
                ExitCode::SUCCESS
            }
            SafetyAction::Demote { engine, reason } => {
                let Some(state_path) = &cfg.safety.state_file else {
                    eprintln!("error: `safety.state_file` is not configured");
                    return ExitCode::FAILURE;
                };
                let Some(eng) = cfg.find_engine(&engine) else {
                    eprintln!("error: unknown engine '{engine}'");
                    return ExitCode::FAILURE;
                };
                let mut state = ColonyState::load(state_path);
                let h = state.entry_for(&engine, eng.maturity);
                h.maturity = MaturityTier::Probation;
                h.needs_rework = true;
                h.last_alarm = Some(reason.clone());
                if let Err(e) = state.save(state_path) {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
                println!("demoted '{engine}' -> probation (needs rework: {reason})");
                ExitCode::SUCCESS
            }
            SafetyAction::Quarantine { engine, reason } => {
                match quarantine_model(&cfg, &engine, &reason) {
                    Ok(dst) => {
                        println!("QUARANTINED '{engine}' -> {} (reason: {reason})", dst.display());
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("error: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
        },
    }
}

fn run_watch(cfg: SwarmConfig, dry_run: bool, max_events: Option<usize>) -> ExitCode {
    let sources: Vec<_> = cfg.event_sources.iter().filter(|s| s.enabled).cloned().collect();
    if sources.is_empty() {
        eprintln!("error: no enabled `event_sources` configured in manifest");
        return ExitCode::FAILURE;
    }

    let triggers = cfg.triggers.clone();
    let mut guard = SwarmGuard::from_spec(&cfg.guard);
    let mut host = match SwarmHost::from_config(cfg) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    let (tx, rx) = mpsc::channel::<EventEnvelope>();
    let mut children = Vec::new();

    for src in sources {
        let mut cmd = ProcCommand::new(&src.command);
        cmd.args(&src.args)
            .envs(&src.env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("error: failed to spawn event source '{}' ({}): {e}", src.name, src.command.display());
                return ExitCode::FAILURE;
            }
        };
        let Some(stdout) = child.stdout.take() else { continue };
        let tx_clone = tx.clone();
        let src_name = src.name.clone();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<EventEnvelope>(trimmed) {
                    Ok(ev) => {
                        if tx_clone.send(ev).is_err() {
                            break;
                        }
                    }
                    Err(e) => eprintln!("[watch] invalid event JSON from '{src_name}': {e}"),
                }
            }
        });
        println!("[watch] listening to event source '{}'", src.name);
        children.push(child);
    }
    drop(tx);

    let mut processed = 0usize;
    for ev in rx {
        let data_str = ev.data.to_string();
        println!("[event] {} from {} -> {}", ev.event, ev.source, data_str);
        let mut bb = Blackboard::new();
        bb.insert(
            "event",
            json!({ "event": ev.event, "source": ev.source, "ts_ms": ev.ts_ms, "data": ev.data }),
        );

        for trig in triggers.iter().filter(|t| t.enabled) {
            if !event_matches(&trig.event, &ev.event) {
                continue;
            }
            if let Some(substr) = &trig.match_contains {
                if !data_str.contains(substr) {
                    continue;
                }
            }
            match guard.check_event(&trig.name, &ev, 1) {
                GuardDecision::Allow => {
                    let prompt = bb.resolve_template(&trig.prompt);
                    println!("[trigger:{}] -> {prompt}", trig.name);
                    let report = host.execute(
                        &prompt,
                        &ExecOptions {
                            dry_run,
                            auto_confirm: trig.auto_confirm,
                        },
                    );
                    print_report(&report);
                }
                GuardDecision::Blocked(reason) => {
                    println!("[trigger:{}] BLOCKED: {reason}", trig.name);
                }
            }
        }

        processed += 1;
        if let Some(limit) = max_events {
            if processed >= limit {
                break;
            }
        }
    }

    for mut c in children {
        let _ = c.kill();
        let _ = c.wait();
    }
    ExitCode::SUCCESS
}

fn prompt_confirm(engine: &str, payload: &Value, reason: &str) -> bool {
    eprintln!("[confirm] {engine}: {reason}");
    eprintln!("  payload: {payload}");
    eprint!("  Proceed? [y/N]: ");
    let _ = io::stderr().flush();
    let mut line = String::new();
    if io::stdin().read_line(&mut line).is_ok() {
        let ans = line.trim().to_lowercase();
        ans == "y" || ans == "yes"
    } else {
        false
    }
}

fn print_report(report: &SwarmReport) {
    if let Some(err) = &report.error {
        println!("ERROR ({} ms): {err}", report.elapsed_ms);
        return;
    }
    for s in &report.steps {
        let retry_tag = match (s.attempts > 1, s.escalated) {
            (true, true) => format!(" [attempt {}, escalated]", s.attempts),
            (true, false) => format!(" [attempt {}]", s.attempts),
            (false, true) => " [escalated]".to_string(),
            (false, false) => String::new(),
        };
        let quorum_tag = match &s.quorum {
            Some(q) => format!(" [quorum {}/{}]", q.agreeing, q.total_voters),
            None => String::new(),
        };
        println!("[step {} -> {}]{retry_tag}{quorum_tag} task: {}", s.index, s.target, s.task);
        if let Some(cmd) = &s.command_json {
            println!("  json   : {cmd}");
        } else if let Some(raw) = &s.raw_output {
            println!("  raw    : {raw}");
        }
        if let Some(pol) = &s.policy {
            println!("  policy : {pol:?}");
        }
        match &s.outcome {
            StepOutcome::Executed { result } => {
                println!("  result : {} ({} ms)", result.as_ref().map(|v| v.to_string()).unwrap_or_else(|| "null".into()), s.elapsed_ms);
            }
            StepOutcome::DryRun => println!("  result : DRY RUN ({} ms)", s.elapsed_ms),
            StepOutcome::EngineError { code, message } => {
                println!("  error  : [{code}] {message} ({} ms)", s.elapsed_ms);
            }
            StepOutcome::NeedsConfirm { reason } => {
                println!("  confirm: {reason} (re-run with --yes to allow)");
            }
            StepOutcome::Denied { reason } => println!("  denied : {reason}"),
            StepOutcome::Failed { message } => println!("  failed : {message}"),
        }
    }
    println!("done: ok={} ({} ms)", report.ok, report.elapsed_ms);
}
