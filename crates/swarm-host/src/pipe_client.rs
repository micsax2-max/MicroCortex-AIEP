use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use aiep_core::{EngineError, EngineInfo};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PipeResponse {
    pub ok: bool,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<EngineError>,
}

struct RunningPipe {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    last_used: Instant,
}

/// Lazy-spawned persistent NDJSON client speaking the AIEP `pipe` protocol.
pub struct PipeClient {
    command: PathBuf,
    args: Vec<String>,
    running: Option<RunningPipe>,
}

impl PipeClient {
    pub fn new(command: PathBuf, args: Vec<String>) -> Self {
        Self {
            command,
            args,
            running: None,
        }
    }

    fn ensure_started(&mut self) -> Result<&mut RunningPipe, String> {
        if self.running.is_none() {
            let mut child = Command::new(&self.command)
                .args(&self.args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .map_err(|e| format!("failed to spawn {}: {e}", self.command.display()))?;

            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| "failed to capture engine stdin".to_string())?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| "failed to capture engine stdout".to_string())?;

            self.running = Some(RunningPipe {
                child,
                stdin,
                stdout: BufReader::new(stdout),
                last_used: Instant::now(),
            });
        }
        let proc = self.running.as_mut().expect("running pipe initialized");
        proc.last_used = Instant::now();
        Ok(proc)
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Shut down the child process if it has been idle longer than `timeout`.
    pub fn shutdown_if_idle(&mut self, timeout: Duration) -> bool {
        let expired = self
            .running
            .as_ref()
            .is_some_and(|p| p.last_used.elapsed() >= timeout);
        if expired {
            self.shutdown();
            true
        } else {
            false
        }
    }

    /// Send one compact JSON command line and read one JSON response line.
    pub fn send(&mut self, payload: &Value) -> Result<PipeResponse, String> {
        let encoded = serde_json::to_string(payload)
            .map_err(|e| format!("failed to serialize payload: {e}"))?;

        let proc = self.ensure_started()?;
        if let Err(e) = writeln!(proc.stdin, "{encoded}").and_then(|_| proc.stdin.flush()) {
            self.shutdown();
            return Err(format!("failed writing to engine pipe: {e}"));
        }

        let mut line = String::new();
        match proc.stdout.read_line(&mut line) {
            Ok(0) => {
                self.shutdown();
                Err("engine pipe closed unexpectedly (EOF)".to_string())
            }
            Ok(_) => serde_json::from_str::<PipeResponse>(line.trim())
                .map_err(|e| format!("invalid response JSON from engine ({}): {e}", line.trim())),
            Err(e) => {
                self.shutdown();
                Err(format!("failed reading from engine pipe: {e}"))
            }
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(mut proc) = self.running.take() {
            drop(proc.stdin);
            if proc.child.try_wait().ok().flatten().is_none() {
                let _ = proc.child.kill();
                let _ = proc.child.wait();
            }
        }
    }
}

impl Drop for PipeClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Probe `<command> info` to check that a binary exists and conforms to AIEP `EngineInfo`.
pub fn probe_info(command: &Path) -> Result<EngineInfo, String> {
    let out = Command::new(command)
        .arg("info")
        .output()
        .map_err(|e| format!("failed to run `{} info`: {e}", command.display()))?;
    if !out.status.success() {
        return Err(format!(
            "`{} info` exited with status {}",
            command.display(),
            out.status
        ));
    }
    serde_json::from_slice::<EngineInfo>(&out.stdout)
        .map_err(|e| format!("invalid EngineInfo JSON from `{}`: {e}", command.display()))
}
