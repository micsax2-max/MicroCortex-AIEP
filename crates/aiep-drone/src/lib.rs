use std::fs;
use std::path::Path;
use std::process::Command;

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-drone — AIEP v0.2 DNA-Driven Specialist Drone
Domain: drone | Executes declarative, safety-checked AppleScript actions defined in dna.json.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:    { "cmd":"info" }
- actions: { "cmd":"actions" }

Write (controlled by policy & probation maturity):
- run:     { "cmd":"run", "action":"<action_name>", "arg":"optional text", "dry_run":false }
- nl:      { "cmd":"nl", "text":"<natural language request>", "dry_run":false }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DroneScene {
    #[serde(default)]
    pub dry: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DroneAction {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_tier")]
    pub tier: String,
    #[serde(default)]
    pub script: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub phrases: Vec<String>,
}

fn default_tier() -> String {
    "write".to_string()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DroneDna {
    pub name: String,
    pub app: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub binary: Option<String>,
    #[serde(default)]
    pub actions: Vec<DroneAction>,
}

fn default_kind() -> String {
    "applescript".to_string()
}

impl Default for DroneDna {
    fn default() -> Self {
        Self {
            name: "drone".to_string(),
            app: "Finder".to_string(),
            description: "Generic AIEP drone".to_string(),
            kind: "applescript".to_string(),
            binary: None,
            actions: vec![DroneAction {
                name: "status".to_string(),
                description: "Check whether the app is running".to_string(),
                tier: "read_only".to_string(),
                script: "if application \"Finder\" is running then return \"running\" else return \"stopped\"".to_string(),
                args: Vec::new(),
                phrases: vec!["status".to_string()],
            }],
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DroneCmd {
    Info,
    Actions,
    Run {
        action: String,
        #[serde(default)]
        arg: Option<String>,
        #[serde(default)]
        dry_run: bool,
    },
    Nl {
        text: String,
        #[serde(default)]
        dry_run: bool,
    },
}

/// Colony Guard check: reject any DNA script that attempts shell execution or destructive ops.
pub fn validate_dna(dna: &DroneDna) -> Result<(), String> {
    if dna.name.trim().is_empty() {
        return Err("DNA `name` must not be empty".to_string());
    }
    if dna.app.trim().is_empty() {
        return Err("DNA `app` must not be empty".to_string());
    }
    if dna.actions.is_empty() {
        return Err("DNA must define at least one action".to_string());
    }
    if dna.kind.eq_ignore_ascii_case("cli") {
        let bin = dna
            .binary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "CLI DNA requires non-empty `binary` path".to_string())?;
        let base = Path::new(bin)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(bin)
            .to_ascii_lowercase();
        let forbidden_bins = [
            "sh", "bash", "zsh", "fish", "csh", "tcsh", "dash", "ksh",
            "rm", "rmdir", "sudo", "su", "dd", "mkfs", "launchctl",
            "curl", "wget", "chmod", "chown", "killall", "shutdown", "reboot",
        ];
        if forbidden_bins.contains(&base.as_str()) {
            return Err(format!(
                "Colony Guard rejected CLI binary '{bin}': forbidden shell/destructive binary"
            ));
        }
        let forbidden_arg_pats = ["-rf", "--force", "--hard", "$(", "`", ";", "|", "&&"];
        for act in &dna.actions {
            for a in &act.args {
                let low = a.to_ascii_lowercase();
                for bad in forbidden_arg_pats {
                    if low.contains(bad) {
                        return Err(format!(
                            "Colony Guard rejected CLI action '{}': forbidden arg pattern '{}'",
                            act.name, bad
                        ));
                    }
                }
            }
        }
        return Ok(());
    }

    let forbidden = [
        "do shell script",
        "rm -rf",
        "sudo ",
        "curl ",
        "wget ",
        "mkfs",
        "dd if=",
        "chmod ",
        "chown ",
        "launchctl",
    ];
    for act in &dna.actions {
        let low = act.script.to_ascii_lowercase();
        for bad in forbidden {
            if low.contains(bad) {
                return Err(format!(
                    "Colony Guard rejected DNA action '{}': forbidden pattern '{}'",
                    act.name, bad
                ));
            }
        }
    }
    Ok(())
}

fn escape_applescript(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn expand_tilde_if_path(s: &str) -> String {
    let trimmed = s.trim().trim_matches(|c| c == '"' || c == '\'');
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    trimmed.to_string()
}

pub struct DroneEngine {
    dna: DroneDna,
    last_result: Option<Value>,
    count: usize,
}

impl DroneEngine {
    pub fn from_dna(dna: DroneDna) -> Result<Self, String> {
        validate_dna(&dna)?;
        Ok(Self {
            dna,
            last_result: None,
            count: 0,
        })
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read DNA {}: {e}", path.display()))?;
        let dna: DroneDna = serde_json::from_str(&raw)
            .map_err(|e| format!("failed to parse DNA {}: {e}", path.display()))?;
        Self::from_dna(dna)
    }

    fn render_script(&self, action: &DroneAction, arg: Option<&str>) -> String {
        let raw_arg = arg.unwrap_or("").trim();
        let expanded = expand_tilde_if_path(raw_arg);
        let safe_arg = escape_applescript(&expanded);
        action
            .script
            .replace("{{arg}}", &safe_arg)
            .replace("{{app}}", &escape_applescript(&self.dna.app))
    }

    fn exec_action(
        &self,
        action_name: &str,
        arg: Option<&str>,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        let act = self
            .dna
            .actions
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(action_name.trim()))
            .ok_or_else(|| {
                let avail: Vec<&str> = self.dna.actions.iter().map(|a| a.name.as_str()).collect();
                EngineError::invalid(format!(
                    "unknown action '{action_name}' for drone '{}'. Available: {}",
                    self.dna.name,
                    avail.join(", ")
                ))
            })?;

        if self.dna.kind.eq_ignore_ascii_case("cli") {
            let bin = self
                .dna
                .binary
                .as_deref()
                .ok_or_else(|| EngineError::invalid("CLI drone missing `binary`"))?;
            let raw_arg = arg.unwrap_or("").trim();
            let expanded = expand_tilde_if_path(raw_arg);
            let mut rendered_args = Vec::new();
            for a in &act.args {
                if a == "{{arg}}" {
                    if !expanded.is_empty() {
                        rendered_args.push(expanded.clone());
                    }
                } else {
                    rendered_args.push(a.replace("{{arg}}", &expanded));
                }
            }
            let cmd_preview = if rendered_args.is_empty() {
                bin.to_string()
            } else {
                format!("{bin} {}", rendered_args.join(" "))
            };
            if dry_run {
                return Ok(json!({
                    "drone": self.dna.name,
                    "app": self.dna.app,
                    "kind": "cli",
                    "action": act.name,
                    "tier": act.tier,
                    "executed": false,
                    "command": cmd_preview,
                    "script": cmd_preview
                }));
            }
            let output = Command::new(bin)
                .args(&rendered_args)
                .output()
                .map_err(|e| EngineError::io(format!("failed to invoke {bin}: {e}")))?;
            let mut stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if stdout.len() > 8192 {
                stdout.truncate(8192);
                stdout.push_str("\n...[truncated]");
            }
            if !output.status.success() {
                return Err(EngineError::io(format!(
                    "{bin} exited with {}: {}",
                    output.status,
                    if stderr.is_empty() { &stdout } else { &stderr }
                )));
            }
            return Ok(json!({
                "drone": self.dna.name,
                "app": self.dna.app,
                "kind": "cli",
                "action": act.name,
                "tier": act.tier,
                "executed": true,
                "command": cmd_preview,
                "output": if stdout.is_empty() { stderr } else { stdout }
            }));
        }

        let script = self.render_script(act, arg);
        if dry_run {
            return Ok(json!({
                "drone": self.dna.name,
                "app": self.dna.app,
                "action": act.name,
                "tier": act.tier,
                "executed": false,
                "script": script
            }));
        }

        let output = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(&script)
            .output()
            .map_err(|e| EngineError::io(format!("failed to invoke osascript: {e}")))?;

        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !output.status.success() {
            let hint = if stderr.contains("Not authorized") || stderr.contains("-1743") {
                format!(
                    " (Grant Automation permission for {} in System Settings → Privacy & Security → Automation)",
                    self.dna.app
                )
            } else {
                String::new()
            };
            return Err(EngineError::io(format!(
                "{} AppleScript failed: {stderr}{hint}",
                self.dna.app
            )));
        }

        Ok(json!({
            "drone": self.dna.name,
            "app": self.dna.app,
            "action": act.name,
            "tier": act.tier,
            "executed": true,
            "output": stdout,
            "script": script
        }))
    }

    fn match_nl(&self, text: &str) -> (String, Option<String>) {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        let mut best: Option<(&DroneAction, usize, Option<String>)> = None;
        for act in &self.dna.actions {
            let mut score = 0usize;
            let mut matched_phrase: Option<String> = None;

            let name_spaced = act.name.replace('_', " ");
            if low.contains(&name_spaced) {
                score = score.max(name_spaced.len() + 4);
                matched_phrase = Some(name_spaced);
            }
            for p in &act.phrases {
                let pl = p.to_ascii_lowercase();
                if !pl.is_empty() && low.contains(&pl) && pl.len() + 2 > score {
                    score = pl.len() + 2;
                    matched_phrase = Some(pl);
                }
            }
            if score > 0 && best.as_ref().map_or(true, |(_, bs, _)| score > *bs) {
                best = Some((act, score, matched_phrase));
            }
        }

        if let Some((act, _, phrase)) = best {
            let arg = extract_arg(trimmed, phrase.as_deref(), &self.dna.app);
            return (act.name.clone(), arg);
        }

        let fallback = self
            .dna
            .actions
            .iter()
            .find(|a| a.name == "status")
            .or_else(|| self.dna.actions.first())
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "status".to_string());
        (fallback, None)
    }
}

fn extract_arg(original: &str, phrase: Option<&str>, app: &str) -> Option<String> {
    // 1. Quoted string takes priority
    if let Some(start) = original.find('"') {
        if let Some(end) = original.rfind('"') {
            if end > start {
                let inner = original[start + 1..end].trim();
                if !inner.is_empty() {
                    return Some(inner.to_string());
                }
            }
        }
    }
    // 2. Path token
    for tok in original.split_whitespace() {
        let clean = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '.'));
        if clean.starts_with("~/") || clean.starts_with('/') {
            return Some(clean.to_string());
        }
    }
    // 3. Remainder after matched phrase (minus "in <App>")
    if let Some(p) = phrase {
        let low = original.to_ascii_lowercase();
        if let Some(idx) = low.find(p) {
            let mut rest = original[idx + p.len()..].trim().to_string();
            let in_app = format!("in {}", app.to_ascii_lowercase());
            if let Some(ai) = rest.to_ascii_lowercase().rfind(&in_app) {
                rest = rest[..ai].trim().to_string();
            }
            for lead in ["called ", "named ", "titled ", "saying ", "with ", "to ", ": "] {
                if rest.to_ascii_lowercase().starts_with(lead) {
                    rest = rest[lead.len()..].trim().to_string();
                    break;
                }
            }
            if !rest.is_empty() {
                return Some(rest);
            }
        }
    }
    None
}

impl AiEngine for DroneEngine {
    type Scene = DroneScene;
    type Command = DroneCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            format!("aiep-drone-{}", self.dna.name),
            env!("CARGO_PKG_VERSION"),
            self.dna.name.clone(),
            if self.dna.description.is_empty() {
                format!("Queen-spawned drone specialist for {}", self.dna.app)
            } else {
                self.dna.description.clone()
            },
        )
        .with_formats(&["json"])
    }

    fn schema(&self) -> &'static str {
        SCHEMA
    }

    fn render_scene(
        &mut self,
        _scene: Self::Scene,
        _opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError> {
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, command: Self::Command) -> Result<Value, EngineError> {
        let res = match command {
            DroneCmd::Info => Ok(json!({
                "drone": self.dna.name,
                "app": self.dna.app,
                "description": self.dna.description,
                "actions": self.dna.actions.iter().map(|a| &a.name).collect::<Vec<_>>(),
            })),
            DroneCmd::Actions => Ok(json!({
                "drone": self.dna.name,
                "app": self.dna.app,
                "actions": self.dna.actions.iter().map(|a| json!({
                    "name": a.name,
                    "description": a.description,
                    "tier": a.tier,
                    "phrases": a.phrases,
                })).collect::<Vec<_>>(),
            })),
            DroneCmd::Run {
                action,
                arg,
                dry_run,
            } => self.exec_action(&action, arg.as_deref(), dry_run),
            DroneCmd::Nl { text, dry_run } => {
                let (action, arg) = self.match_nl(&text);
                self.exec_action(&action, arg.as_deref(), dry_run)
            }
        }?;
        self.count += 1;
        self.last_result = Some(res.clone());
        Ok(res)
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: self.dna.name.clone(),
            summary: json!({
                "drone": self.dna.name,
                "app": self.dna.app,
                "actions_run": self.count,
                "last_result": self.last_result,
            }),
            nodes: vec![NodeReport {
                id: self.dna.name.clone(),
                kind: "drone".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "action_count": self.dna.actions.len(),
                    "actions_run": self.count,
                }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&self.dna)
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len(), "drone": self.dna.name }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut eng = DroneEngine::from_dna(DroneDna::default()).unwrap();
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-drone must conform to AIEP v0.2");
    }

    #[test]
    fn guard_rejects_shell_escape_in_dna() {
        let mut dna = DroneDna::default();
        dna.actions[0].script = "do shell script \"rm -rf /\"".to_string();
        assert!(validate_dna(&dna).is_err());
    }

    #[test]
    fn nl_matches_phrase_and_escapes_arg() {
        let dna = DroneDna {
            name: "notes".to_string(),
            app: "Notes".to_string(),
            description: "Apple Notes drone".to_string(),
            kind: "applescript".to_string(),
            binary: None,
            actions: vec![DroneAction {
                name: "new_note".to_string(),
                description: "Create a new note".to_string(),
                tier: "write".to_string(),
                script: "tell application \"{{app}}\" to make new note with properties {body:\"{{arg}}\"}".to_string(),
                args: Vec::new(),
                phrases: vec!["new note".to_string(), "create note".to_string()],
            }],
        };
        let mut eng = DroneEngine::from_dna(dna).unwrap();
        let out = eng
            .exec_command(DroneCmd::Nl {
                text: "create note saying \"buy \"milk\"\" in notes".to_string(),
                dry_run: true,
            })
            .unwrap();
        assert_eq!(out["action"], "new_note");
        assert!(out["script"].as_str().unwrap().contains("buy "));
    }
}
