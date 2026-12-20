use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use serde::Deserialize;
use serde_json::{json, Value};
use swarm_host::audit::{self, AuditEntry};
use swarm_host::flywheel::collect_stats;
use swarm_host::guard::SwarmGuard;
use swarm_host::safety::{
    generate_lockfile, quarantine_model, sha256_bytes, verify_pins, ColonyState, MaturityTier,
    PinLockfile,
};
use swarm_host::{ExecOptions, SwarmConfig, SwarmHost};

const UI_HTML: &str = include_str!("ui.html");

#[derive(Parser)]
#[command(name = "swarm-ui", about = "GUI Activity Monitor & Control Centre for aiep-swarm")]
struct Cli {
    /// Path to swarm.json manifest
    #[arg(long, short, default_value = "swarm.example.json")]
    config: PathBuf,
    /// Local port to bind on 127.0.0.1 (or 0.0.0.0 with --lan)
    #[arg(long, short, default_value_t = 7420)]
    port: u16,
    /// Bind on 0.0.0.0 so other machines on your LAN can sync drones and collaborate
    #[arg(long)]
    lan: bool,
    /// Optional shared secret required in X-Colony-Token header for remote LAN requests
    #[arg(long)]
    token: Option<String>,
    /// Automatically open the Control Centre in your default browser
    #[arg(long)]
    open: bool,
}

struct AppState {
    config_path: PathBuf,
    host: SwarmHost,
    started_at: Instant,
    started_ms: u64,
    lan_enabled: bool,
    colony_token: Option<String>,
}

#[derive(Deserialize)]
struct RunReq {
    prompt: String,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    auto_confirm: bool,
}

#[derive(Deserialize)]
struct EngineReq {
    engine: String,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct HaltReq {
    #[serde(default)]
    reason: Option<String>,
}

fn main() {
    let cli = Cli::parse();
    let cfg = match SwarmConfig::load(&cli.config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let host = match SwarmHost::from_config(cfg) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };

    let bind_host = if cli.lan { "0.0.0.0" } else { "127.0.0.1" };
    let addr = format!("{bind_host}:{}", cli.port);
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("failed to bind {addr}: {e}");
            std::process::exit(1);
        }
    };

    let url = format!("http://127.0.0.1:{}", cli.port);
    println!(
        "aiep-swarm Control Centre listening on http://{addr} (lan={})",
        cli.lan
    );
    if cli.open {
        open_browser(&url);
    }

    let started_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let state = Arc::new(Mutex::new(AppState {
        config_path: cli.config,
        host,
        started_at: Instant::now(),
        started_ms,
        lan_enabled: cli.lan,
        colony_token: cli.token.or_else(|| std::env::var("AIEP_COLONY_TOKEN").ok().filter(|s| !s.is_empty())),
    }));

    for stream in listener.incoming().flatten() {
        let st = Arc::clone(&state);
        std::thread::spawn(move || {
            let _ = handle_conn(stream, st);
        });
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

fn handle_conn(mut stream: TcpStream, state: Arc<Mutex<AppState>>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let path = parts[1].split('?').next().unwrap_or(parts[1]);

    let mut content_len = 0usize;
    let mut req_token: Option<String> = None;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line == "\r\n" || line == "\n" || line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("x-colony-token") {
                req_token = Some(v.trim().to_string());
            }
        }
    }

    let mut body = vec![0u8; content_len.min(1_048_576)];
    if content_len > 0 {
        reader.read_exact(&mut body)?;
    }

    // If a colony token is configured, enforce it on remote (non-loopback) API requests.
    let is_loopback = stream
        .peer_addr()
        .map(|a| a.ip().is_loopback())
        .unwrap_or(false);
    if !is_loopback && path.starts_with("/api/") {
        let guard = state.lock().unwrap();
        if let Some(expected) = guard.colony_token.as_deref() {
            if req_token.as_deref() != Some(expected) {
                let (st, ct, bytes) = json_resp("401 Unauthorized", &json!({ "error": "missing or invalid X-Colony-Token" }));
                let header = format!(
                    "HTTP/1.1 {st}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                stream.write_all(header.as_bytes())?;
                stream.write_all(&bytes)?;
                return stream.flush();
            }
        }
    }

    let (status, content_type, resp_bytes) = match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => (
            "200 OK",
            "text/html; charset=utf-8",
            UI_HTML.as_bytes().to_vec(),
        ),
        ("GET", "/api/state") => {
            let guard = state.lock().unwrap();
            let payload = build_state_json(&guard);
            json_resp("200 OK", &payload)
        }
        ("GET", "/api/telemetry") => {
            let guard = state.lock().unwrap();
            let cfg = guard.host.config();
            let all_audit = read_recent_audit(cfg.audit_log.as_deref(), 500);
            let payload = build_telemetry_json(&guard, &all_audit);
            json_resp("200 OK", &payload)
        }
        ("GET", "/api/mesh/info") => {
            let guard = state.lock().unwrap();
            let payload = build_mesh_info(&guard);
            json_resp("200 OK", &payload)
        }
        ("GET", "/api/mesh/drones") => {
            let guard = state.lock().unwrap();
            let payload = build_mesh_drone_list(&guard);
            json_resp("200 OK", &payload)
        }
        ("GET", p) if p.starts_with("/api/mesh/drone/") => {
            let slug = p.trim_start_matches("/api/mesh/drone/").trim();
            let guard = state.lock().unwrap();
            match build_mesh_drone_bundle(&guard, slug) {
                Ok(bundle) => json_resp("200 OK", &bundle),
                Err(e) => json_resp("404 Not Found", &json!({ "error": e })),
            }
        }
        ("POST", "/api/run") => match serde_json::from_slice::<RunReq>(&body) {
            Ok(req) => {
                let mut guard = state.lock().unwrap();
                let rep = guard.host.execute(
                    &req.prompt,
                    &ExecOptions {
                        dry_run: req.dry_run,
                        auto_confirm: req.auto_confirm,
                    },
                );
                json_resp("200 OK", &serde_json::to_value(rep).unwrap_or_default())
            }
            Err(e) => json_resp("400 Bad Request", &json!({ "error": format!("bad JSON: {e}") })),
        },
        ("POST", "/api/halt") => {
            let reason = serde_json::from_slice::<HaltReq>(&body)
                .ok()
                .and_then(|r| r.reason)
                .unwrap_or_else(|| "halted from Control Centre".to_string());
            let guard = state.lock().unwrap();
            let sg = SwarmGuard::from_spec(&guard.host.config().guard);
            match sg.halt(&reason) {
                Ok(()) => json_resp("200 OK", &json!({ "ok": true, "halted": true })),
                Err(e) => json_resp("500 Internal Server Error", &json!({ "ok": false, "error": e })),
            }
        }
        ("POST", "/api/resume") => {
            let guard = state.lock().unwrap();
            let sg = SwarmGuard::from_spec(&guard.host.config().guard);
            match sg.resume() {
                Ok(_) => json_resp("200 OK", &json!({ "ok": true, "halted": false })),
                Err(e) => json_resp("500 Internal Server Error", &json!({ "ok": false, "error": e })),
            }
        }
        ("POST", "/api/safety/pin") => {
            let guard = state.lock().unwrap();
            let cfg = guard.host.config();
            let lock_path = cfg
                .safety
                .lockfile
                .clone()
                .unwrap_or_else(|| guard.config_path.with_extension("lock.json"));
            match generate_lockfile(cfg).and_then(|l| l.save(&lock_path).map(|()| l)) {
                Ok(lock) => json_resp(
                    "200 OK",
                    &json!({ "ok": true, "pinned": lock.engines.len(), "path": lock_path }),
                ),
                Err(e) => json_resp("500 Internal Server Error", &json!({ "ok": false, "error": e })),
            }
        }
        ("POST", "/api/safety/verify") => {
            let guard = state.lock().unwrap();
            let cfg = guard.host.config();
            let lock_path = cfg
                .safety
                .lockfile
                .clone()
                .unwrap_or_else(|| guard.config_path.with_extension("lock.json"));
            let lock = PinLockfile::load(&lock_path);
            let entries = verify_pins(cfg, lock.as_ref());
            json_resp("200 OK", &json!({ "ok": true, "entries": entries }))
        }
        ("POST", "/api/safety/promote") => match serde_json::from_slice::<EngineReq>(&body) {
            Ok(req) => {
                let guard = state.lock().unwrap();
                let res = mutate_maturity(guard.host.config(), &req.engine, true, None);
                match res {
                    Ok(tier) => json_resp("200 OK", &json!({ "ok": true, "maturity": tier })),
                    Err(e) => json_resp("400 Bad Request", &json!({ "ok": false, "error": e })),
                }
            }
            Err(e) => json_resp("400 Bad Request", &json!({ "error": format!("bad JSON: {e}") })),
        },
        ("POST", "/api/safety/demote") => match serde_json::from_slice::<EngineReq>(&body) {
            Ok(req) => {
                let guard = state.lock().unwrap();
                let res = mutate_maturity(
                    guard.host.config(),
                    &req.engine,
                    false,
                    req.reason.as_deref(),
                );
                match res {
                    Ok(tier) => json_resp("200 OK", &json!({ "ok": true, "maturity": tier })),
                    Err(e) => json_resp("400 Bad Request", &json!({ "ok": false, "error": e })),
                }
            }
            Err(e) => json_resp("400 Bad Request", &json!({ "error": format!("bad JSON: {e}") })),
        },
        ("POST", "/api/safety/quarantine") => match serde_json::from_slice::<EngineReq>(&body) {
            Ok(req) => {
                let guard = state.lock().unwrap();
                let reason = req
                    .reason
                    .unwrap_or_else(|| "quarantined from Control Centre".to_string());
                match quarantine_model(guard.host.config(), &req.engine, &reason) {
                    Ok(dst) => json_resp("200 OK", &json!({ "ok": true, "quarantined_path": dst })),
                    Err(e) => json_resp("400 Bad Request", &json!({ "ok": false, "error": e })),
                }
            }
            Err(e) => json_resp("400 Bad Request", &json!({ "error": format!("bad JSON: {e}") })),
        },
        _ => json_resp("404 Not Found", &json!({ "error": "not found" })),
    };

    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        resp_bytes.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(&resp_bytes)?;
    stream.flush()
}

fn json_resp(status: &'static str, val: &Value) -> (&'static str, &'static str, Vec<u8>) {
    (
        status,
        "application/json; charset=utf-8",
        serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec()),
    )
}

fn mutate_maturity(
    cfg: &SwarmConfig,
    engine: &str,
    promote: bool,
    reason: Option<&str>,
) -> Result<MaturityTier, String> {
    let state_path = cfg
        .safety
        .state_file
        .as_deref()
        .ok_or_else(|| "safety.state_file is not configured".to_string())?;
    let eng = cfg
        .find_engine(engine)
        .ok_or_else(|| format!("unknown engine '{engine}'"))?;
    let mut st = ColonyState::load(state_path);
    let h = st.entry_for(engine, eng.maturity);
    if promote {
        h.maturity = match h.maturity {
            MaturityTier::Shadow => MaturityTier::Probation,
            MaturityTier::Probation | MaturityTier::Active => MaturityTier::Active,
        };
        h.needs_rework = false;
        h.consecutive_ok = 0;
    } else {
        h.maturity = MaturityTier::Probation;
        h.needs_rework = true;
        h.last_alarm = Some(reason.unwrap_or("manual demotion").to_string());
    }
    let tier = h.maturity;
    st.save(state_path)?;
    Ok(tier)
}

fn build_state_json(app: &AppState) -> Value {
    let cfg = app.host.config();
    let sg = SwarmGuard::from_spec(&cfg.guard);
    let stats = audit::summarize(cfg);

    let lock_path = cfg
        .safety
        .lockfile
        .clone()
        .unwrap_or_else(|| app.config_path.with_extension("lock.json"));
    let lock = PinLockfile::load(&lock_path);
    let pin_map: HashMap<String, Value> = verify_pins(cfg, lock.as_ref())
        .into_iter()
        .map(|v| (v.name.clone(), serde_json::to_value(v).unwrap_or_default()))
        .collect();

    let colony = cfg
        .safety
        .state_file
        .as_deref()
        .map(ColonyState::load)
        .unwrap_or_default();

    let fw_map: HashMap<String, usize> = collect_stats(cfg)
        .into_iter()
        .map(|s| (s.engine, s.unique_rows))
        .collect();

    let pool = app.host.model_pool();
    let engines: Vec<Value> = cfg
        .engines
        .iter()
        .map(|e| {
            let h = colony.engines.get(&e.name);
            let maturity = h.map(|x| x.maturity).unwrap_or(e.maturity);
            json!({
                "name": e.name,
                "domain": e.domain,
                "description": e.description,
                "enabled": e.enabled,
                "maturity": maturity,
                "total_ok": h.map(|x| x.total_ok).unwrap_or(0),
                "consecutive_ok": h.map(|x| x.consecutive_ok).unwrap_or(0),
                "total_errors": h.map(|x| x.total_errors).unwrap_or(0),
                "needs_rework": h.map(|x| x.needs_rework).unwrap_or(false),
                "last_alarm": h.and_then(|x| x.last_alarm.clone()),
                "max_auto_tier": e.policy.max_auto_tier,
                "has_model": e.model.is_some(),
                "model_loaded": pool.is_loaded(&e.name),
                "quorum_voters": e.quorum.voters.len(),
                "flywheel_rows": fw_map.get(&e.name).copied().unwrap_or(0),
                "pin": pin_map.get(&e.name),
            })
        })
        .collect();

    let all_audit = read_recent_audit(cfg.audit_log.as_deref(), 500);
    let recent_audit: Vec<AuditEntry> = all_audit.iter().take(40).cloned().collect();
    let breadcrumbs = read_breadcrumbs(25);
    let telemetry = build_telemetry_json(app, &all_audit);

    json!({
        "halted": sg.is_halted(),
        "halt_file": sg.halt_file(),
        "router_kind": cfg.router.kind,
        "stats": stats,
        "model_pool": {
            "registered": pool.registered_count(),
            "loaded": pool.loaded_count(),
            "evictions": pool.evictions(),
            "capacity": cfg.max_loaded_models,
        },
        "engines": engines,
        "recent_audit": recent_audit,
        "breadcrumbs": breadcrumbs,
        "telemetry": telemetry,
    })
}

fn build_telemetry_json(app: &AppState, all_audit: &[AuditEntry]) -> Value {
    let uptime_secs = app.started_at.elapsed().as_secs();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(app.started_ms);

    // Choose a sensible rolling window across 24 buckets based on audit span & uptime.
    let min_ts = all_audit.iter().map(|a| a.ts_ms).min().unwrap_or(app.started_ms);
    let span_secs = now_ms.saturating_sub(min_ts.min(app.started_ms)) / 1000;
    let bucket_secs: u64 = if span_secs <= 24 * 60 {
        60 // 1-minute buckets (24m window)
    } else if span_secs <= 24 * 5 * 60 {
        300 // 5-minute buckets (2h window)
    } else if span_secs <= 24 * 30 * 60 {
        1800 // 30-minute buckets (12h window)
    } else {
        3600 // 1-hour buckets (24h window)
    };
    let num_buckets: usize = 24;
    let bucket_ms = bucket_secs * 1000;
    let window_start = now_ms.saturating_sub((num_buckets as u64) * bucket_ms);

    let mut b_ok = vec![0usize; num_buckets];
    let mut b_err = vec![0usize; num_buckets];
    let mut b_ms_sum = vec![0u128; num_buckets];
    let mut b_ms_max = vec![0u128; num_buckets];

    // Per-engine call breakdown & last-10m throughput
    let ten_min_ago = now_ms.saturating_sub(600_000);
    let mut recent_10m_runs = 0usize;
    let mut eng_stats: BTreeMap<String, (usize, usize, usize, u128)> = BTreeMap::new();

    for a in all_audit {
        if a.ts_ms >= ten_min_ago {
            recent_10m_runs += 1;
        }
        if a.ts_ms >= window_start {
            let idx = (((a.ts_ms - window_start) / bucket_ms) as usize).min(num_buckets - 1);
            if a.ok {
                b_ok[idx] += 1;
            } else {
                b_err[idx] += 1;
            }
            b_ms_sum[idx] += a.elapsed_ms;
            if a.elapsed_ms > b_ms_max[idx] {
                b_ms_max[idx] = a.elapsed_ms;
            }
        }
        for e in &a.engines {
            let entry = eng_stats.entry(e.clone()).or_insert((0, 0, 0, 0));
            entry.0 += 1;
            if a.ok {
                entry.1 += 1;
            } else {
                entry.2 += 1;
            }
            entry.3 += a.elapsed_ms;
        }
    }

    let mut buckets = Vec::with_capacity(num_buckets);
    for i in 0..num_buckets {
        let total = b_ok[i] + b_err[i];
        let avg_ms = if total > 0 {
            (b_ms_sum[i] as f64) / (total as f64)
        } else {
            0.0
        };
        let mins_ago = ((num_buckets - 1 - i) as u64) * bucket_secs / 60;
        let label = if mins_ago == 0 {
            "now".to_string()
        } else if mins_ago < 60 {
            format!("-{mins_ago}m")
        } else {
            format!("-{}h", mins_ago / 60)
        };
        buckets.push(json!({
            "label": label,
            "ok": b_ok[i],
            "err": b_err[i],
            "total": total,
            "avg_ms": (avg_ms * 10.0).round() / 10.0,
            "max_ms": b_ms_max[i],
        }));
    }

    let mut top_engines: Vec<Value> = eng_stats
        .into_iter()
        .map(|(name, (calls, ok, err, ms_sum))| {
            let avg_ms = if calls > 0 {
                ((ms_sum as f64 / calls as f64) * 10.0).round() / 10.0
            } else {
                0.0
            };
            json!({ "name": name, "calls": calls, "ok": ok, "err": err, "avg_ms": avg_ms })
        })
        .collect();
    top_engines.sort_by(|a, b| b["calls"].as_u64().cmp(&a["calls"].as_u64()));
    top_engines.truncate(8);

    let host_sys = read_host_telemetry();
    let coach = read_coach_telemetry();
    let breadcrumbs_total = count_breadcrumbs();

    json!({
        "uptime_secs": uptime_secs,
        "started_ms": app.started_ms,
        "bucket_secs": bucket_secs,
        "buckets": buckets,
        "throughput_per_min": ((recent_10m_runs as f64 / 10.0) * 10.0).round() / 10.0,
        "top_engines": top_engines,
        "host": host_sys,
        "coach": coach,
        "breadcrumbs_total": breadcrumbs_total,
    })
}

fn read_host_telemetry() -> Value {
    let mut load_1m = 0.0f64;
    let mut load_5m = 0.0f64;
    let mut cpus: u64 = 0;
    let mut mem_gb = 0.0f64;
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("/usr/sbin/sysctl").args(["-n", "vm.loadavg"]).output() {
            let s = String::from_utf8_lossy(&out.stdout);
            let nums: Vec<f64> = s
                .trim()
                .trim_matches(|c| c == '{' || c == '}')
                .split_whitespace()
                .filter_map(|t| t.parse::<f64>().ok())
                .collect();
            if nums.len() >= 2 {
                load_1m = (nums[0] * 100.0).round() / 100.0;
                load_5m = (nums[1] * 100.0).round() / 100.0;
            }
        }
        if let Ok(out) = Command::new("/usr/sbin/sysctl").args(["-n", "hw.ncpu"]).output() {
            cpus = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
        }
        if let Ok(out) = Command::new("/usr/sbin/sysctl").args(["-n", "hw.memsize"]).output() {
            let bytes: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
            mem_gb = ((bytes as f64 / 1_073_741_824.0) * 10.0).round() / 10.0;
        }
    }
    json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "cpus": cpus,
        "mem_gb": mem_gb,
        "load_1m": load_1m,
        "load_5m": load_5m,
    })
}

fn read_coach_telemetry() -> Value {
    let path = std::env::var("HOME")
        .map(|h| PathBuf::from(h).join(".config/aiep-swarm/coach_state.json"))
        .unwrap_or_else(|_| PathBuf::from("coach_state.json"));
    let Ok(raw) = fs::read_to_string(&path) else {
        return json!({ "autonomous_enabled": false, "coached_drones": 0, "total_sessions": 0, "avg_score_pct": 0.0 });
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return json!({ "autonomous_enabled": false, "coached_drones": 0, "total_sessions": 0, "avg_score_pct": 0.0 });
    };
    let scores = v.get("drone_scores").and_then(Value::as_object);
    let coached = scores.map(|m| m.len()).unwrap_or(0);
    let avg = if let Some(m) = scores {
        if m.is_empty() {
            0.0
        } else {
            let sum: f64 = m.values().filter_map(Value::as_f64).sum();
            ((sum / m.len() as f64) * 10.0).round() / 10.0
        }
    } else {
        0.0
    };
    json!({
        "autonomous_enabled": v.get("autonomous_enabled").and_then(Value::as_bool).unwrap_or(false),
        "coached_drones": coached,
        "total_sessions": v.get("total_sessions").and_then(Value::as_u64).unwrap_or(0),
        "avg_score_pct": avg,
    })
}

fn count_breadcrumbs() -> usize {
    let path = std::env::var("AIEP_MEM_PATH")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var("HOME")
                .map(|h| PathBuf::from(h).join(".config/aiep-swarm/memory.jsonl"))
                .unwrap_or_else(|_| PathBuf::from("memory.jsonl"))
        });
    fs::read_to_string(&path)
        .map(|r| r.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

fn read_recent_audit(path: Option<&Path>, limit: usize) -> Vec<AuditEntry> {
    let Some(p) = path else { return Vec::new() };
    let Ok(raw) = fs::read_to_string(p) else { return Vec::new() };
    let mut entries: Vec<AuditEntry> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<AuditEntry>(l).ok())
        .collect();
    entries.reverse();
    entries.truncate(limit);
    entries
}

fn read_breadcrumbs(limit: usize) -> Vec<Value> {
    let path = std::env::var("AIEP_MEM_PATH")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var("HOME")
                .map(|h| PathBuf::from(h).join(".config/aiep-swarm/memory.jsonl"))
                .unwrap_or_else(|_| PathBuf::from("memory.jsonl"))
        });
    let Ok(raw) = fs::read_to_string(&path) else { return Vec::new() };
    let mut rows: Vec<Value> = raw
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    rows.reverse();
    rows.truncate(limit);
    rows
}

fn registry_root(app: &AppState) -> PathBuf {
    app.host
        .config()
        .registry_dir
        .clone()
        .unwrap_or_else(|| app.config_path.parent().unwrap_or(Path::new(".")).join("registry"))
}

fn machine_hostname() -> String {
    Command::new("/bin/hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "aiep-node".to_string())
}

fn build_mesh_info(app: &AppState) -> Value {
    let reg = registry_root(app);
    let mut drones = 0usize;
    if let Ok(entries) = fs::read_dir(&reg) {
        for ent in entries.flatten() {
            if ent.path().is_dir() && ent.path().join("dna.json").is_file() {
                drones += 1;
            }
        }
    }
    json!({
        "mesh_version": "0.1",
        "hostname": machine_hostname(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "lan_enabled": app.lan_enabled,
        "token_required": app.colony_token.is_some(),
        "uptime_secs": app.started_at.elapsed().as_secs(),
        "engines_count": app.host.config().engines.len(),
        "hatched_drones": drones,
    })
}

fn build_mesh_drone_list(app: &AppState) -> Value {
    let reg = registry_root(app);
    let mut drones = Vec::new();
    if let Ok(entries) = fs::read_dir(&reg) {
        for ent in entries.flatten() {
            let p = ent.path();
            let dna_path = p.join("dna.json");
            if !p.is_dir() || !dna_path.is_file() {
                continue;
            }
            let Some(slug) = p.file_name().and_then(|s| s.to_str()).map(String::from) else {
                continue;
            };
            let dna_raw = fs::read(&dna_path).unwrap_or_default();
            let dna_val: Value = serde_json::from_slice(&dna_raw).unwrap_or_default();
            let mai_path = p.join("specialists").join(format!("{slug}.mai"));
            let model_bytes = fs::metadata(&mai_path).map(|m| m.len()).unwrap_or(0);
            drones.push(json!({
                "slug": slug,
                "app": dna_val["app"],
                "kind": dna_val["kind"],
                "actions": dna_val["actions"].as_array().map(|a| a.len()).unwrap_or(0),
                "dna_sha256": sha256_bytes(&dna_raw),
                "model_bytes": model_bytes,
            }));
        }
    }
    drones.sort_by(|a, b| a["slug"].as_str().cmp(&b["slug"].as_str()));
    json!({
        "hostname": machine_hostname(),
        "os": std::env::consts::OS,
        "drones": drones,
    })
}

fn build_mesh_drone_bundle(app: &AppState, slug: &str) -> Result<Value, String> {
    if slug.is_empty() || slug.contains('/') || slug.contains("..") {
        return Err("invalid drone slug".to_string());
    }
    let dir = registry_root(app).join(slug);
    let dna_path = dir.join("dna.json");
    if !dna_path.is_file() {
        return Err(format!("drone '{slug}' not found"));
    }
    let dna_bytes = fs::read(&dna_path).map_err(|e| e.to_string())?;
    let dna: Value = serde_json::from_slice(&dna_bytes).map_err(|e| e.to_string())?;
    let spec_dir = dir.join("specialists");
    let meta: Value = fs::read_to_string(spec_dir.join(format!("{slug}.json")))
        .ok()
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_else(|| json!({}));
    let tsv = fs::read_to_string(spec_dir.join(format!("{slug}.tsv"))).unwrap_or_default();
    let mai_bytes = fs::read(spec_dir.join(format!("{slug}.mai"))).ok();
    let model_sha256 = mai_bytes.as_deref().map(sha256_bytes);
    let model_b64 = mai_bytes.as_deref().map(base64_encode);

    Ok(json!({
        "bundle_version": "0.1",
        "source_host": machine_hostname(),
        "source_os": std::env::consts::OS,
        "slug": slug,
        "dna_sha256": sha256_bytes(&dna_bytes),
        "model_sha256": model_sha256,
        "dna": dna,
        "specialist_meta": meta,
        "tsv": tsv,
        "model_b64": model_b64,
    }))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}
