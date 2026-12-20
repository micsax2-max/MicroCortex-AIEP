use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{PolicySpec, RiskTier};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum PolicyDecision {
    Allow { tier: RiskTier },
    NeedsConfirm { tier: RiskTier, reason: String },
    Deny { reason: String },
}

const PATH_KEYS: &[&str] = &["path", "output", "input", "src", "dst", "file", "dir", "target_path"];

/// Extract a command identifier from an AIEP payload (`cmd` or `op`).
pub fn extract_command_name(payload: &Value) -> Option<&str> {
    payload
        .get("cmd")
        .and_then(Value::as_str)
        .or_else(|| payload.get("op").and_then(Value::as_str))
}

/// Deterministically evaluate an AIEP command payload against an engine's policy.
pub fn evaluate(policy: &PolicySpec, payload: &Value) -> PolicyDecision {
    let cmd_name = extract_command_name(payload);

    if let Some(cmd) = cmd_name {
        if policy.deny_commands.iter().any(|d| d == cmd) {
            return PolicyDecision::Deny {
                reason: format!("command '{cmd}' is explicitly denied by policy"),
            };
        }
    }

    if !policy.allowed_paths.is_empty() {
        for key in PATH_KEYS {
            if let Some(raw_path) = payload.get(*key).and_then(Value::as_str) {
                let candidate = Path::new(raw_path);
                let allowed = policy
                    .allowed_paths
                    .iter()
                    .any(|prefix| candidate.starts_with(prefix));
                if !allowed {
                    return PolicyDecision::Deny {
                        reason: format!("path '{raw_path}' in field '{key}' is outside allowed_paths"),
                    };
                }
            }
        }
    }

    let tier = cmd_name
        .and_then(|c| policy.command_tiers.get(c).copied())
        .unwrap_or(policy.default_tier);

    if tier <= policy.max_auto_tier {
        PolicyDecision::Allow { tier }
    } else {
        let label = cmd_name.unwrap_or("<unnamed>");
        PolicyDecision::NeedsConfirm {
            tier,
            reason: format!(
                "command '{label}' has risk tier '{tier}' above max_auto_tier '{}'",
                policy.max_auto_tier
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn enforces_tiers_denylist_and_paths() {
        let mut policy = PolicySpec {
            default_tier: RiskTier::Write,
            max_auto_tier: RiskTier::ReadOnly,
            ..Default::default()
        };
        policy.command_tiers.insert("ping".into(), RiskTier::ReadOnly);
        policy.command_tiers.insert("rm".into(), RiskTier::Destructive);
        policy.deny_commands.push("format_disk".into());
        policy.allowed_paths.push(PathBuf::from("/tmp/safe"));

        assert_eq!(
            evaluate(&policy, &json!({ "cmd": "ping" })),
            PolicyDecision::Allow { tier: RiskTier::ReadOnly }
        );
        assert!(matches!(
            evaluate(&policy, &json!({ "cmd": "write_file", "path": "/tmp/safe/a.txt" })),
            PolicyDecision::NeedsConfirm { tier: RiskTier::Write, .. }
        ));
        assert!(matches!(
            evaluate(&policy, &json!({ "cmd": "ping", "path": "/etc/passwd" })),
            PolicyDecision::Deny { .. }
        ));
        assert!(matches!(
            evaluate(&policy, &json!({ "cmd": "format_disk" })),
            PolicyDecision::Deny { .. }
        ));
    }
}
