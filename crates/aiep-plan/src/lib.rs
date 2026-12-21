use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-plan — AIEP v0.2 Task-Splitter & Multi-Step Planner
Domain: plan | Breaks compound multi-action requests into ordered Blackboard-linked specialist steps.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:  { "cmd":"info" }
- split: { "cmd":"split", "text":"open my file 'sunset' in Pixelmator and remove the background and sharpen" }
- plan:  { "cmd":"plan",  "text":"find report.txt and open it and copy it to Desktop" }
- nl:    { "cmd":"nl",    "text":"plan: open my file 'logo' in Pixelmator and remove the background and sharpen" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PlanScene {
    #[serde(default)]
    pub dry: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PlanEngine {
    plans_created: usize,
    last_plan: Option<Value>,
}

impl PlanEngine {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum PlanCmd {
    Info,
    Split { text: String },
    Plan { text: String },
    Nl { text: String },
}

/// A single decomposed step emitted by the Task-Splitter.
/// When `target` is `Some(...)`, the router can dispatch it directly;
/// when `target` is `None`, the router resolves `task` through its normal single-step routing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_as: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Action verbs / command starters that indicate a new independent clause after `"and"` or `","`.
const ACTION_STARTERS: &[&str] = &[
    "open", "find", "locate", "search", "remove", "sharpen", "enhance", "upscale",
    "super", "resize", "rotate", "flip", "mirror", "trim", "crop", "export", "save",
    "copy", "paste", "move", "reveal", "show", "read", "speak", "say", "announce",
    "enable", "disable", "turn", "switch", "set", "mute", "unmute", "toggle",
    "google", "look", "lift", "clip", "grab", "list", "close", "quit", "kill", "stop",
    "check", "fix", "proofread", "denoise", "deband", "select", "merge", "flatten",
    "undo", "redo", "auto", "white", "color", "colour", "apply", "add", "create",
    "new", "delete", "rename", "run", "start", "play", "pause", "next", "previous",
    "lock", "sleep", "ask", "tell", "send", "email", "mail", "dictate", "write",
    "status", "info", "sync", "export", "adopt", "delegate", "think", "dream",
    "teach", "coach", "scout", "hatch", "spawn", "ping", "scan",
];

/// Prompts where `"and"` / commas are part of literal prose or a single specialist's own grammar,
/// so the multi-step splitter must leave them intact.
pub fn is_non_splittable_prompt(prompt: &str) -> bool {
    let trimmed = prompt.trim();
    if trimmed.is_empty() || trimmed.starts_with('@') || trimmed.starts_with('{') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    let literal_prefixes = [
        "dictate",
        "save dictation",
        "paste dictation",
        "format dictation",
        "check spelling",
        "fix spelling",
        "spell check",
        "spellcheck",
        "proofread",
        "ask ",
        "say ",
        "say aloud ",
        "speak ",
        "announce ",
        "plan:",
        "plan ",
        "split:",
        "split task",
        "break down ",
        "wire ",
        "remember ",
        "store ",
        "memorize ",
        "teach ",
        "research ",
        "learn about ",
        "find facts about ",
        "hive ",
        "think ",
    ];
    literal_prefixes.iter().any(|p| lower.starts_with(p))
}

fn first_word_lower(s: &str) -> String {
    s.trim()
        .trim_start_matches(|c: char| matches!(c, ',' | ';' | '-' | '—' | '–'))
        .trim()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .find(|w| !w.is_empty())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn starts_with_action_verb(s: &str) -> bool {
    let w = first_word_lower(s);
    if w.is_empty() {
        return false;
    }
    if ACTION_STARTERS.contains(&w.as_str()) {
        return true;
    }
    // Also allow polite prefixes like "please sharpen", "also export", "finally save"
    if matches!(w.as_str(), "please" | "also" | "finally" | "now" | "just") {
        let rest = s.trim()[w.len()..].trim();
        let w2 = first_word_lower(rest);
        return ACTION_STARTERS.contains(&w2.as_str());
    }
    false
}

/// Quote-aware splitter that breaks a compound prompt into ordered atomic clauses.
/// Preserves single- and double-quoted substrings intact (e.g. `'my file and notes'`),
/// and only splits on `" and "` when the right-hand clause starts with an action verb.
pub fn split_compound_clauses(prompt: &str) -> Vec<String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let bytes = trimmed.as_bytes();
    let len = bytes.len();
    let lower = trimmed.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();

    let mut clauses: Vec<String> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;

    while i < len {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            // Avoid treating apostrophes inside words like "don't" as opening quotes.
            let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
            let next_alnum = i + 1 < len && bytes[i + 1].is_ascii_alphanumeric();
            if !(prev_alnum && next_alnum) {
                in_single = !in_single;
            }
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if in_single || in_double || b >= 0x80 || !lower.is_char_boundary(i) {
            i += 1;
            continue;
        }

        // Check explicit multi-step delimiters (longest first).
        let rest_lower = &lower[i..];
        let mut matched_delim: Option<(usize, bool)> = None; // (delim_len, require_verb)
        for &(delim, req_verb) in &[
            (" and then ", false),
            (", and then ", false),
            (", then ", false),
            ("; then ", false),
            (" after that ", false),
            (", after that ", false),
            (" then ", false),
            ("; ", false),
            (";", false),
            (", and ", true),
            (" and ", true),
            (", ", true),
        ] {
            if rest_lower.starts_with(delim) {
                matched_delim = Some((delim.len(), req_verb));
                break;
            }
        }

        if let Some((dlen, req_verb)) = matched_delim {
            let lhs = trimmed[start..i].trim();
            let rhs = trimmed[i + dlen..].trim();
            let lhs_ok = !lhs.is_empty();
            let rhs_ok = !rhs.is_empty() && (!req_verb || starts_with_action_verb(rhs));
            // Never split inside `"copy and paste"` when rhs is just `"paste"` without a target
            // or `"search and replace"` etc.
            let is_idiom = lhs.to_ascii_lowercase().ends_with("copy")
                && rhs.to_ascii_lowercase().starts_with("paste")
                && lower_bytes.get(i).copied() == Some(b' ');
            if lhs_ok && rhs_ok && !is_idiom {
                clauses.push(lhs.to_string());
                i += dlen;
                start = i;
                continue;
            }
        }
        i += 1;
    }

    let tail = trimmed[start..].trim();
    if !tail.is_empty() {
        clauses.push(tail.to_string());
    }
    clauses
}

fn normalize_dir_shortcut(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "desktop" => "~/Desktop".to_string(),
        "downloads" => "~/Downloads".to_string(),
        "documents" => "~/Documents".to_string(),
        "pictures" => "~/Pictures".to_string(),
        _ => raw.trim().to_string(),
    }
}

/// Detect `"open [my|the|a] [file|photo|image|pic|picture|doc|document] 'name' [in|with Pixelmator [Pro]]"`
/// when no explicit `/` path is present.
/// Returns `(query_name, Option<target_app>)`.
fn extract_open_file_intent(clause: &str) -> Option<(String, Option<String>)> {
    let trimmed = clause.trim();
    if trimmed.contains('/') || trimmed.contains("http://") || trimmed.contains("https://") {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("ui builder")
        || lower.contains("ui_builder")
        || lower.contains("space basic")
        || lower.contains("space_basic")
        || lower.contains("video editor")
    {
        return None;
    }
    let prefixes = [
        "open my file called ",
        "open the file called ",
        "open a file called ",
        "open file called ",
        "open my file ",
        "open the file ",
        "open a file ",
        "open file ",
        "open my photo ",
        "open the photo ",
        "open photo ",
        "open my image ",
        "open the image ",
        "open image ",
        "open my picture ",
        "open the picture ",
        "open picture ",
        "open my document ",
        "open the document ",
        "open document ",
        "open ",
    ];

    let mut rest = None;
    let mut matched_generic_open = false;
    for p in prefixes {
        if lower.starts_with(p) {
            matched_generic_open = p == "open ";
            rest = Some(trimmed[p.len()..].trim().to_string());
            break;
        }
    }
    let mut rest = rest?;
    if rest.is_empty() {
        return None;
    }

    // Extract optional trailing "in <App>" or "with <App>".
    let mut app: Option<String> = None;
    let rest_low = rest.to_ascii_lowercase();
    for sep in [" in ", " with ", " using "] {
        if let Some(idx) = rest_low.rfind(sep) {
            let candidate_app = rest[idx + sep.len()..]
                .trim()
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | '!' | '?'))
                .to_string();
            let candidate_file = rest[..idx].trim().to_string();
            if !candidate_app.is_empty() && !candidate_file.is_empty() {
                app = Some(candidate_app);
                rest = candidate_file;
                break;
            }
        }
    }

    // If it was bare `open <something>` with NO app and NO quotes and NO file extension,
    // it's likely an app launch ("open Safari", "open Notes") or "open a new note", NOT a file lookup!
    let has_quotes = (rest.starts_with('\'') && rest.ends_with('\''))
        || (rest.starts_with('"') && rest.ends_with('"'));
    let has_ext = rest.rsplit('.').next().map_or(false, |ext| {
        !ext.is_empty() && ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()) && rest.contains('.')
    });
    if matched_generic_open && app.is_none() && !has_quotes && !has_ext {
        return None;
    }
    // Also never hijack "open a new note" / "open it" / "open windows"
    let clean = rest
        .trim()
        .trim_matches(|c: char| matches!(c, '\'' | '"' | '.' | ',' | '!' | '?'))
        .trim()
        .to_string();
    let clean_low = clean.to_ascii_lowercase();
    if clean.is_empty()
        || matches!(
            clean_low.as_str(),
            "it" | "that" | "this" | "a new note" | "new note" | "windows" | "open windows"
        )
    {
        return None;
    }

    Some((clean, app))
}

fn is_pixelmator_app(app: &str) -> bool {
    let low = app.to_ascii_lowercase();
    low.contains("pixelmator")
}

fn is_pixelmator_followup(clause: &str) -> bool {
    let low = clause.to_ascii_lowercase();
    let kws = [
        "remove background",
        "remove the background",
        "cut out",
        "cutout",
        "sharpen",
        "enhance",
        "super resolution",
        "upscale",
        "denoise",
        "remove noise",
        "deband",
        "white balance",
        "auto light",
        "fix lighting",
        "color balance",
        "select subject",
        "select the subject",
        "resize",
        "rotate",
        "flip",
        "mirror",
        "trim",
        "merge",
        "flatten",
        "export",
        "undo",
        "redo",
        "preset",
    ];
    kws.iter().any(|k| low.contains(k))
}

/// Decompose a natural-language prompt into an ordered list of `PlannedStep`s.
/// Returns `None` if the prompt is a single atomic step (so single-step routing handles it directly)
/// or is a literal-prose prompt (dictation, spell check, ask, speak, etc.).
pub fn decompose_prompt(prompt: &str) -> Option<Vec<PlannedStep>> {
    if is_non_splittable_prompt(prompt) {
        return None;
    }
    let clauses = split_compound_clauses(prompt);

    // Even a single clause like `open my file 'sunset' in Pixelmator` benefits from 2-step expansion!
    if clauses.len() == 1 {
        if let Some((query, app)) = extract_open_file_intent(&clauses[0]) {
            if let Some(app_name) = app {
                let mut steps = vec![PlannedStep {
                    target: Some("find".to_string()),
                    task: format!("find {query}"),
                    save_as: Some("found".to_string()),
                    note: format!("Locate '{query}' on disk"),
                }];
                if is_pixelmator_app(&app_name) {
                    steps.push(PlannedStep {
                        target: Some("pixelmator".to_string()),
                        task: r#"{"cmd":"open","path":{{found.top_path|json}}}"#.to_string(),
                        save_as: None,
                        note: "Open located file in Pixelmator Pro".to_string(),
                    });
                } else {
                    let aj = serde_json::to_string(&app_name)
                        .unwrap_or_else(|_| format!("\"{app_name}\""));
                    steps.push(PlannedStep {
                        target: Some("open".to_string()),
                        task: format!(
                            r#"{{"cmd":"open","path":{{{{found.top_path|json}}}},"app":{aj}}}"#
                        ),
                        save_as: None,
                        note: format!("Open located file with {app_name}"),
                    });
                }
                return Some(steps);
            }
        }
        return None;
    }

    if clauses.len() < 2 {
        return None;
    }

    let mut steps: Vec<PlannedStep> = Vec::new();
    let mut has_found_var = false;
    let mut active_app: Option<String> = None;

    for raw_clause in clauses {
        let clause = raw_clause
            .trim()
            .trim_start_matches(|c: char| matches!(c, ',' | ';'))
            .trim()
            .to_string();
        if clause.is_empty() {
            continue;
        }
        let low = clause.to_ascii_lowercase();

        // Track explicit app context (e.g. "in Pixelmator")
        if low.contains("pixelmator") {
            active_app = Some("pixelmator".to_string());
        }

        // Case 1: "find <X>" / "locate <X>" -> save_as: "found"
        if (low.starts_with("find ") || low.starts_with("locate "))
            && !low.starts_with("find facts")
        {
            has_found_var = true;
            steps.push(PlannedStep {
                target: Some("find".to_string()),
                task: clause.clone(),
                save_as: Some("found".to_string()),
                note: format!("Search for file: {clause}"),
            });
            continue;
        }

        // Case 2: "open my file 'name' [in Pixelmator / with App]"
        if let Some((query, app)) = extract_open_file_intent(&clause) {
            has_found_var = true;
            steps.push(PlannedStep {
                target: Some("find".to_string()),
                task: format!("find {query}"),
                save_as: Some("found".to_string()),
                note: format!("Locate '{query}' on disk"),
            });
            if let Some(app_name) = app {
                if is_pixelmator_app(&app_name) {
                    active_app = Some("pixelmator".to_string());
                    steps.push(PlannedStep {
                        target: Some("pixelmator".to_string()),
                        task: r#"{"cmd":"open","path":{{found.top_path|json}}}"#.to_string(),
                        save_as: None,
                        note: "Open located file in Pixelmator Pro".to_string(),
                    });
                } else {
                    let aj = serde_json::to_string(&app_name)
                        .unwrap_or_else(|_| format!("\"{app_name}\""));
                    steps.push(PlannedStep {
                        target: Some("open".to_string()),
                        task: format!(
                            r#"{{"cmd":"open","path":{{{{found.top_path|json}}}},"app":{aj}}}"#
                        ),
                        save_as: None,
                        note: format!("Open located file with {app_name}"),
                    });
                }
            } else {
                steps.push(PlannedStep {
                    target: Some("open".to_string()),
                    task: r#"{"cmd":"open","path":{{found.top_path|json}}}"#.to_string(),
                    save_as: None,
                    note: "Open located file".to_string(),
                });
            }
            continue;
        }

        // Case 3: Pronoun follow-ups referencing previously found file (`{{found.top_path|json}}`)
        if has_found_var {
            if matches!(
                low.as_str(),
                "open it" | "open that" | "open the file" | "open"
            ) {
                if active_app.as_deref() == Some("pixelmator") {
                    steps.push(PlannedStep {
                        target: Some("pixelmator".to_string()),
                        task: r#"{"cmd":"open","path":{{found.top_path|json}}}"#.to_string(),
                        save_as: None,
                        note: "Open found file in Pixelmator Pro".to_string(),
                    });
                } else {
                    steps.push(PlannedStep {
                        target: Some("open".to_string()),
                        task: r#"{"cmd":"open","path":{{found.top_path|json}}}"#.to_string(),
                        save_as: None,
                        note: "Open found file".to_string(),
                    });
                }
                continue;
            }
            if low.starts_with("open it in ") || low.starts_with("open it with ") {
                let app_name = clause[11..]
                    .trim_start_matches("with ")
                    .trim_start_matches("in ")
                    .trim()
                    .trim_matches(|c: char| matches!(c, '"' | '\'' | '.'))
                    .to_string();
                if is_pixelmator_app(&app_name) {
                    active_app = Some("pixelmator".to_string());
                    steps.push(PlannedStep {
                        target: Some("pixelmator".to_string()),
                        task: r#"{"cmd":"open","path":{{found.top_path|json}}}"#.to_string(),
                        save_as: None,
                        note: "Open found file in Pixelmator Pro".to_string(),
                    });
                } else {
                    let aj = serde_json::to_string(&app_name)
                        .unwrap_or_else(|_| format!("\"{app_name}\""));
                    steps.push(PlannedStep {
                        target: Some("open".to_string()),
                        task: format!(
                            r#"{{"cmd":"open","path":{{{{found.top_path|json}}}},"app":{aj}}}"#
                        ),
                        save_as: None,
                        note: format!("Open found file with {app_name}"),
                    });
                }
                continue;
            }
            if matches!(
                low.as_str(),
                "reveal it" | "reveal" | "show in finder" | "show it in finder"
            ) {
                steps.push(PlannedStep {
                    target: Some("open".to_string()),
                    task: r#"{"cmd":"reveal","path":{{found.top_path|json}}}"#.to_string(),
                    save_as: None,
                    note: "Reveal found file in Finder".to_string(),
                });
                continue;
            }
            if matches!(
                low.as_str(),
                "read it aloud" | "read it" | "speak it" | "read aloud"
            ) {
                steps.push(PlannedStep {
                    target: Some("voice".to_string()),
                    task: r#"{"cmd":"read_file","path":{{found.top_path|json}}}"#.to_string(),
                    save_as: None,
                    note: "Read found file aloud".to_string(),
                });
                continue;
            }
            // Copy / paste / move found file to a destination directory
            let mut handled_transfer = false;
            for (pat, cmd) in [
                ("copy it to ", "copy"),
                ("copy it into ", "copy"),
                ("paste it into ", "copy"),
                ("paste it to ", "copy"),
                ("copy to ", "copy"),
                ("move it to ", "move"),
                ("move it into ", "move"),
                ("move to ", "move"),
            ] {
                if low.starts_with(pat) {
                    let raw_dst = clause[pat.len()..]
                        .trim()
                        .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | '?' | '!'));
                    let dst = normalize_dir_shortcut(raw_dst);
                    if !dst.is_empty() {
                        let dst_json =
                            serde_json::to_string(&dst).unwrap_or_else(|_| format!("\"{dst}\""));
                        steps.push(PlannedStep {
                            target: Some("fs".to_string()),
                            task: format!(
                                r#"{{"cmd":"{cmd}","src":{{{{found.top_path|json}}}},"dst":{dst_json}}}"#
                            ),
                            save_as: None,
                            note: format!("{cmd} found file to {dst}"),
                        });
                        handled_transfer = true;
                        break;
                    }
                }
            }
            if handled_transfer {
                continue;
            }
            if matches!(low.as_str(), "copy it" | "copy") {
                steps.push(PlannedStep {
                    target: Some("fs".to_string()),
                    task: r#"{"cmd":"stage_copy","path":{{found.top_path|json}}}"#.to_string(),
                    save_as: None,
                    note: "Stage found file onto clipboard".to_string(),
                });
                continue;
            }
        }

        // Case 4: Active Pixelmator context inheritance ("remove the background", "sharpen", "export", ...)
        if active_app.as_deref() == Some("pixelmator") && is_pixelmator_followup(&clause) {
            let nl_json = json!({ "cmd": "nl", "text": clause }).to_string();
            steps.push(PlannedStep {
                target: Some("pixelmator".to_string()),
                task: nl_json,
                save_as: None,
                note: format!("Pixelmator Pro: {clause}"),
            });
            continue;
        }

        // Case 5: Generic atomic clause -> let the swarm router resolve its best specialist!
        steps.push(PlannedStep {
            target: None,
            task: clause.clone(),
            save_as: None,
            note: format!("Route atomic step: {clause}"),
        });
    }

    if steps.len() >= 2 {
        Some(steps)
    } else {
        None
    }
}

fn strip_plan_prefix(text: &str) -> String {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    for p in [
        "plan:",
        "plan ",
        "split:",
        "split task:",
        "split task ",
        "split ",
        "break down:",
        "break down ",
    ] {
        if lower.starts_with(p) {
            return trimmed[p.len()..].trim().to_string();
        }
    }
    trimmed.to_string()
}

impl AiEngine for PlanEngine {
    type Scene = PlanScene;
    type Command = PlanCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-plan",
            env!("CARGO_PKG_VERSION"),
            "plan",
            "Task-Splitter & Multi-Step Planner: breaks compound requests into ordered Blackboard-linked specialist chains",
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

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "plan".to_string(),
            nodes: vec![NodeReport {
                id: "plan".to_string(),
                kind: "planner".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "plans_created": self.plans_created,
                    "last_plan": self.last_plan,
                }),
            }],
            summary: json!({
                "plans_created": self.plans_created,
            }),
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_string_pretty(&self.last_plan)
            .map_err(|e| EngineError::io(e.to_string()))?;
        std::fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len() }),
        })
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            PlanCmd::Info => Ok(json!({
                "domain": "plan",
                "commands": ["info", "split", "plan", "nl"],
                "capabilities": [
                    "quote-aware compound clause splitting",
                    "automatic file lookup expansion (find -> open/pixelmator/fs/voice)",
                    "active app context inheritance (e.g. Pixelmator Pro edit chains)",
                    "Blackboard variable wiring ({{found.top_path|json}})"
                ],
                "plans_created": self.plans_created,
            })),
            PlanCmd::Split { text } | PlanCmd::Plan { text } | PlanCmd::Nl { text } => {
                let body = strip_plan_prefix(&text);
                let clauses = split_compound_clauses(&body);
                let steps = decompose_prompt(&body).unwrap_or_else(|| {
                    vec![PlannedStep {
                        target: None,
                        task: body.clone(),
                        save_as: None,
                        note: "Single atomic step".to_string(),
                    }]
                });
                let step_lines: Vec<String> = steps
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let tgt = s.target.as_deref().unwrap_or("auto");
                        format!("{}. [{}] {}", i + 1, tgt, s.note)
                    })
                    .collect();
                let summary = format!(
                    "Planned {} step(s):\n{}",
                    steps.len(),
                    step_lines.join("\n")
                );
                let res = json!({
                    "input": body,
                    "clauses": clauses,
                    "step_count": steps.len(),
                    "steps": steps,
                    "summary": summary,
                });
                self.plans_created += 1;
                self.last_plan = Some(res.clone());
                Ok(res)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut engine = PlanEngine::new();
        aiep_core::conformance::verify_engine(&mut engine, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-plan must conform to AIEP v0.2");
    }

    #[test]
    fn splits_pixelmator_compound_chain_with_find_and_context() {
        let prompt = "open my file 'name' in Pixelmator and remove the background and sharpen";
        let steps = decompose_prompt(prompt).expect("should decompose into 4 steps");
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].target.as_deref(), Some("find"));
        assert_eq!(steps[0].task, "find name");
        assert_eq!(steps[0].save_as.as_deref(), Some("found"));

        assert_eq!(steps[1].target.as_deref(), Some("pixelmator"));
        assert!(steps[1].task.contains("{{found.top_path|json}}"));

        assert_eq!(steps[2].target.as_deref(), Some("pixelmator"));
        assert!(steps[2].task.contains("remove the background"));

        assert_eq!(steps[3].target.as_deref(), Some("pixelmator"));
        assert!(steps[3].task.contains("sharpen"));
    }

    #[test]
    fn preserves_non_action_and_clauses_and_quotes() {
        let clauses = split_compound_clauses("google how ant colonies and bees cooperate");
        assert_eq!(clauses.len(), 1);

        let quoted = split_compound_clauses("open my file 'cats and dogs' in Pixelmator and sharpen");
        assert_eq!(quoted.len(), 2);
        assert_eq!(quoted[0], "open my file 'cats and dogs' in Pixelmator");
        assert_eq!(quoted[1], "sharpen");
    }

    #[test]
    fn splits_cross_specialist_chain_with_pronouns() {
        let steps = decompose_prompt("find report.txt and open it and copy it to Desktop and read it aloud")
            .expect("should decompose into 4 steps");
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].target.as_deref(), Some("find"));
        assert_eq!(steps[1].target.as_deref(), Some("open"));
        assert_eq!(steps[2].target.as_deref(), Some("fs"));
        assert_eq!(steps[3].target.as_deref(), Some("voice"));
    }
}
