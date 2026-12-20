use std::path::Path;
use std::process::{Command, Stdio};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DEFAULT_LIMIT: usize = 50;

const SCHEMA: &str = r#"# aiep-proc — AIEP v0.1 Process Control Engine
Domain: process | Inspect, launch, and stop local processes.

## Scene (render)
{ "query": "", "limit": 50 }

## Commands (`cmd`)
Read-only:
- list:   { "cmd":"list", "query":"safari", "limit":50 }
- status: { "cmd":"status", "name":"safari" }  (or "pid":1234)

Write (policy-gated):
- launch: { "cmd":"launch", "app":"Calculator", "args":[] }

Destructive (policy-gated):
- stop:   { "cmd":"stop", "pid":1234, "force":false }  (or "name":"safari")
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ProcScene {
    #[serde(default)]
    pub query: String,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    DEFAULT_LIMIT
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ProcCommand {
    List {
        #[serde(default)]
        query: String,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Status {
        #[serde(default)]
        pid: Option<u32>,
        #[serde(default)]
        name: Option<String>,
    },
    Launch {
        app: String,
        #[serde(default)]
        args: Vec<String>,
    },
    Stop {
        #[serde(default)]
        pid: Option<u32>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        force: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProcEntry {
    pub pid: u32,
    pub cpu_pct: f32,
    pub mem_pct: f32,
    pub name: String,
    pub command: String,
}

#[derive(Default)]
pub struct ProcEngine {
    last_procs: Vec<ProcEntry>,
}

impl ProcEngine {
    pub fn new() -> Self {
        Self::default()
    }
}

impl AiEngine for ProcEngine {
    type Scene = ProcScene;
    type Command = ProcCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-proc",
            env!("CARGO_PKG_VERSION"),
            "process",
            "Local process control engine (list, status, launch, stop)",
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
        let procs = query_processes(&scene.query, scene.limit)?;
        self.last_procs = procs;
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            ProcCommand::List { query, limit } => {
                let procs = query_processes(&query, limit)?;
                let count = procs.len();
                self.last_procs = procs.clone();
                Ok(json!({ "count": count, "query": query, "processes": procs }))
            }
            ProcCommand::Status { pid, name } => {
                let matches = find_targets(pid, name.as_deref())?;
                Ok(json!({
                    "running": !matches.is_empty(),
                    "count": matches.len(),
                    "matches": matches,
                }))
            }
            ProcCommand::Launch { app, args } => launch_app(&app, &args),
            ProcCommand::Stop { pid, name, force } => stop_targets(pid, name.as_deref(), force),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes: Vec<NodeReport> = self
            .last_procs
            .iter()
            .take(50)
            .map(|p| NodeReport {
                id: p.pid.to_string(),
                kind: "process".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "name": p.name,
                    "cpu_pct": p.cpu_pct,
                    "mem_pct": p.mem_pct,
                }),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "process".to_string(),
            summary: json!({ "count": self.last_procs.len() }),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let encoded = serde_json::to_string_pretty(&self.last_procs)
            .map_err(|e| EngineError::render(format!("serialize failed: {e}")))?;
        std::fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({ "count": self.last_procs.len() }),
        })
    }
}

fn query_processes(query: &str, limit: usize) -> Result<Vec<ProcEntry>, EngineError> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,pcpu=,pmem=,comm="])
        .output()
        .map_err(|e| EngineError::io(format!("failed to run ps: {e}")))?;
    if !out.status.success() {
        return Err(EngineError::io(format!(
            "ps failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let q = query.trim().to_lowercase();
    let mut list = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut parts = line.split_whitespace();
        let Some(pid_s) = parts.next() else { continue };
        let Some(cpu_s) = parts.next() else { continue };
        let Some(mem_s) = parts.next() else { continue };
        let Some(pid) = pid_s.parse::<u32>().ok() else { continue };
        let cpu_pct = cpu_s.parse::<f32>().unwrap_or(0.0);
        let mem_pct = mem_s.parse::<f32>().unwrap_or(0.0);
        let command = parts.collect::<Vec<_>>().join(" ");
        let name = Path::new(&command)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| command.clone());
        if !q.is_empty()
            && !name.to_lowercase().contains(&q)
            && !command.to_lowercase().contains(&q)
        {
            continue;
        }
        list.push(ProcEntry {
            pid,
            cpu_pct,
            mem_pct,
            name,
            command,
        });
        if list.len() >= limit {
            break;
        }
    }
    Ok(list)
}

fn find_targets(pid: Option<u32>, name: Option<&str>) -> Result<Vec<ProcEntry>, EngineError> {
    if pid.is_none() && name.map(|n| n.trim().is_empty()).unwrap_or(true) {
        return Err(EngineError::invalid("provide either `pid` or `name`"));
    }
    let all = query_processes("", usize::MAX)?;
    let name_q = name.map(|n| n.trim().to_lowercase());
    let matches = all
        .into_iter()
        .filter(|p| {
            if let Some(target_pid) = pid {
                p.pid == target_pid
            } else if let Some(ref q) = name_q {
                p.name.to_lowercase().contains(q)
            } else {
                false
            }
        })
        .collect();
    Ok(matches)
}

fn launch_app(app: &str, args: &[String]) -> Result<Value, EngineError> {
    let trimmed = app.trim();
    if trimmed.is_empty() {
        return Err(EngineError::invalid("`app` must not be empty"));
    }
    #[cfg(target_os = "macos")]
    let child = if !trimmed.contains('/') && trimmed.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut cmd = Command::new("open");
        cmd.arg("-a").arg(trimmed);
        if !args.is_empty() {
            cmd.arg("--args").args(args);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    } else {
        Command::new(trimmed)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };

    #[cfg(not(target_os = "macos"))]
    let child = Command::new(trimmed)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    let child = child.map_err(|e| EngineError::io(format!("failed to launch '{trimmed}': {e}")))?;
    Ok(json!({ "app": trimmed, "launched": true, "pid": child.id() }))
}

fn stop_targets(pid: Option<u32>, name: Option<&str>, force: bool) -> Result<Value, EngineError> {
    let self_pid = std::process::id();
    if let Some(p) = pid {
        if p <= 1 || p == self_pid {
            return Err(EngineError::invalid(format!(
                "refusing to signal protected pid {p}"
            )));
        }
    }
    let targets = find_targets(pid, name)?;
    if targets.is_empty() {
        return Err(EngineError::not_found("no matching process found"));
    }
    let sig = if force { "-KILL" } else { "-TERM" };
    let mut signaled = Vec::new();
    for t in &targets {
        if t.pid <= 1 || t.pid == self_pid {
            return Err(EngineError::invalid(format!(
                "refusing to signal protected pid {}",
                t.pid
            )));
        }
        let status = Command::new("/bin/kill")
            .args([sig, &t.pid.to_string()])
            .status()
            .map_err(|e| EngineError::io(format!("failed to run kill: {e}")))?;
        if status.success() {
            signaled.push(t.pid);
        }
    }
    Ok(json!({ "signal": sig, "signaled_pids": signaled, "count": signaled.len() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = ProcEngine::new();
        aiep_core::conformance::verify_engine(
            &mut engine,
            r#"{"limit":10}"#,
            r#"{"cmd":"list","limit":5}"#,
        )
        .expect("aiep-proc must conform to AIEP v0.1");
    }

    #[test]
    fn refuses_protected_pids() {
        let err = stop_targets(Some(1), None, false).unwrap_err();
        assert_eq!(err.code, aiep_core::ErrorCode::InvalidInput);
    }
}
