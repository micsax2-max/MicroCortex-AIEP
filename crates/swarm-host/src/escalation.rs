use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::json;

use crate::config::{EscalationKind, EscalationSpec};
use crate::model_pool::ModelPool;

/// Attempt escalation after a specialist fails validation or exhausts `max_retries`.
/// Returns `Ok(Some(raw_json))` if an escalation backend is configured and produced output,
/// `Ok(None)` if no escalation is configured, or `Err(msg)` on failure.
pub fn run_escalation(
    esc: &EscalationSpec,
    pool_key: &str,
    pool: &mut ModelPool,
    engine_name: &str,
    task: &str,
    last_error: &str,
) -> Result<Option<String>, String> {
    match esc.kind {
        EscalationKind::None => Ok(None),
        EscalationKind::MicroAi => {
            if !pool.has_registered(pool_key) {
                let Some(path) = &esc.model else {
                    return Err("escalation.kind is 'micro_ai' but no `model` path is set".to_string());
                };
                pool.register(pool_key.to_string(), path.clone());
            }
            let Some(model) = pool.get_or_load(pool_key)? else {
                return Ok(None);
            };
            let out = model.complete(task, esc.max_tokens, 0.0);
            if out.trim().is_empty() {
                Err("escalation micro-ai returned empty output".to_string())
            } else {
                Ok(Some(out))
            }
        }
        EscalationKind::Command => {
            let Some(cmd_path) = &esc.command else {
                return Err("escalation.kind is 'command' but no `command` is set".to_string());
            };
            let mut child = Command::new(cmd_path)
                .args(&esc.args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("failed to spawn escalation command {}: {e}", cmd_path.display()))?;

            let req = json!({
                "engine": engine_name,
                "task": task,
                "error": last_error,
            });
            if let Some(mut stdin) = child.stdin.take() {
                let _ = writeln!(stdin, "{req}");
            }
            let output = child
                .wait_with_output()
                .map_err(|e| format!("escalation command failed: {e}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(format!("escalation command exited with {}: {stderr}", output.status));
            }
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if stdout.is_empty() {
                Err("escalation command returned empty stdout".to_string())
            } else {
                Ok(Some(stdout))
            }
        }
    }
}
