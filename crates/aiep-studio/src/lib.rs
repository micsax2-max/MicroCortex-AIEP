use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-studio — AIEP v0.2 Custom Rust Creative Studio Bridge
Domain: studio | Launches, inspects projects, and scaffolds layouts for ui_builder (egui_studio), space_basic, and simple-video-editor.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:          { "cmd":"info" }
- list_projects: { "cmd":"list_projects", "app":"all|ui_builder|space_basic|video_editor" }

Write:
- launch:        { "cmd":"launch", "app":"ui_builder|space_basic|video_editor", "project":null, "dry_run":false }
- scaffold_ui:   { "cmd":"scaffold_ui", "name":"chess_game", "title":"MiCrowCortex Chess" }
- nl:            { "cmd":"nl", "text":"open ui builder" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct StudioScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_all() -> String {
    "all".to_string()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum StudioCmd {
    Info,
    ListProjects {
        #[serde(default = "default_all")]
        app: String,
    },
    Launch {
        app: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        dry_run: bool,
    },
    ScaffoldUi {
        name: String,
        #[serde(default)]
        title: Option<String>,
    },
    Nl {
        text: String,
        #[serde(default)]
        dry_run: bool,
    },
}

pub struct StudioEngine {
    scratch_root: PathBuf,
    launches: usize,
    last_action: Option<Value>,
}

impl Default for StudioEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl StudioEngine {
    pub fn from_env() -> Self {
        let scratch_root = std::env::var("AIEP_SCRATCH_ROOT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch"));
        Self {
            scratch_root,
            launches: 0,
            last_action: None,
        }
    }

    fn app_spec(&self, raw: &str) -> Option<(&'static str, &'static str, PathBuf, Option<PathBuf>)> {
        let low = raw.trim().to_ascii_lowercase();
        if low.contains("ui") || low.contains("egui") || low.contains("builder") {
            let dir = self.scratch_root.join("ui_builder");
            Some((
                "ui_builder",
                "UI Builder (egui_studio)",
                dir.join("target/release/egui_studio"),
                Some(dir.join("projects")),
            ))
        } else if low.contains("space") || low.contains("basic") {
            let dir = self.scratch_root.join("space_basic");
            Some((
                "space_basic",
                "Space Basic Game Studio",
                dir.join("target/release/space_basic"),
                Some(dir.join("projects")),
            ))
        } else if low.contains("video") || low.contains("editor") {
            let dir = self.scratch_root.join("simple-video-editor");
            Some((
                "video_editor",
                "Simple Video Editor",
                dir.join("target/release/simple-video-editor"),
                None,
            ))
        } else {
            None
        }
    }

    fn info_json(&self) -> Value {
        let apps: Vec<Value> = ["ui_builder", "space_basic", "video_editor"]
            .iter()
            .filter_map(|k| self.app_spec(k))
            .map(|(id, label, bin, proj)| {
                let proj_count = proj
                    .as_ref()
                    .map(|d| list_project_files(d).len())
                    .unwrap_or(0);
                json!({
                    "id": id,
                    "label": label,
                    "binary": bin.to_string_lossy(),
                    "ready": bin.exists(),
                    "projects_dir": proj.map(|d| d.to_string_lossy().to_string()),
                    "project_count": proj_count,
                })
            })
            .collect();
        let summary = format!(
            "Creative Studio ready: {} app(s) (ui_builder, space_basic, simple-video-editor).",
            apps.len()
        );
        json!({
            "engine": "aiep-studio",
            "apps": apps,
            "launches": self.launches,
            "summary": summary,
            "corrected": summary,
        })
    }

    fn exec_list_projects(&self, app: &str) -> Value {
        let keys: Vec<&str> = if app.eq_ignore_ascii_case("all") {
            vec!["ui_builder", "space_basic"]
        } else if let Some((id, _, _, _)) = self.app_spec(app) {
            vec![id]
        } else {
            vec!["ui_builder", "space_basic"]
        };

        let mut all_projects = Vec::new();
        for k in keys {
            if let Some((id, label, _, Some(pdir))) = self.app_spec(k) {
                for f in list_project_files(&pdir) {
                    all_projects.push(json!({
                        "app": id,
                        "app_label": label,
                        "name": f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                        "path": f.to_string_lossy(),
                    }));
                }
            }
        }
        let names: Vec<String> = all_projects
            .iter()
            .filter_map(|v| {
                Some(format!(
                    "{}: {}",
                    v["app"].as_str()?,
                    v["name"].as_str()?
                ))
            })
            .collect();
        let summary = if names.is_empty() {
            "No studio projects found.".to_string()
        } else {
            format!("Found {} studio project(s): {}", names.len(), names.join(", "))
        };
        json!({
            "count": all_projects.len(),
            "projects": all_projects,
            "summary": summary,
            "corrected": summary,
        })
    }

    fn exec_launch(
        &mut self,
        app: &str,
        project: Option<&str>,
        dry_run: bool,
    ) -> Result<Value, EngineError> {
        let Some((id, label, bin, proj_dir)) = self.app_spec(app) else {
            return Err(EngineError::invalid(format!(
                "unknown studio app '{app}' (supported: ui_builder, space_basic, video_editor)"
            )));
        };
        if !bin.exists() {
            return Err(EngineError::not_found(format!(
                "{label} binary not found at {}",
                bin.display()
            )));
        }

        let resolved_proj: Option<PathBuf> = project.and_then(|p| {
            let trimmed = p.trim();
            if trimmed.is_empty() {
                return None;
            }
            let direct = PathBuf::from(trimmed);
            if direct.exists() {
                return Some(direct);
            }
            if let Some(ref pd) = proj_dir {
                let low = trimmed.to_ascii_lowercase();
                for f in list_project_files(pd) {
                    let fname = f
                        .file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default();
                    if fname.contains(&low) {
                        return Some(f);
                    }
                }
            }
            None
        });

        if !dry_run {
            let mut cmd = Command::new(&bin);
            if let Some(work_dir) = bin.parent().and_then(|p| p.parent()).and_then(|p| p.parent()) {
                cmd.current_dir(work_dir);
            }
            if let Some(ref p) = resolved_proj {
                cmd.arg(p);
            }
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| EngineError::io(format!("failed to launch {label}: {e}")))?;
            self.launches += 1;
        }

        let summary = match &resolved_proj {
            Some(p) => format!(
                "{} {label} with project {}",
                if dry_run { "Would launch" } else { "Launched" },
                p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
            ),
            None => format!(
                "{} {label}",
                if dry_run { "Would launch" } else { "Launched" }
            ),
        };
        let res = json!({
            "app": id,
            "label": label,
            "binary": bin.to_string_lossy(),
            "project": resolved_proj.map(|p| p.to_string_lossy().to_string()),
            "launched": !dry_run,
            "dry_run": dry_run,
            "summary": summary,
            "corrected": summary,
        });
        self.last_action = Some(res.clone());
        Ok(res)
    }

    /// Generate a native `ui_builder` project JSON (e.g. for your upcoming Chess game!).
    fn exec_scaffold_ui(&mut self, name: &str, title: Option<&str>) -> Result<Value, EngineError> {
        let slug: String = name
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let slug = slug.trim_matches('_').to_string();
        if slug.is_empty() {
            return Err(EngineError::invalid("project name must not be empty"));
        }
        let brand = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| {
                if slug.contains("chess") {
                    "MiCrowCortex Chess".to_string()
                } else {
                    name.trim().to_string()
                }
            });

        let proj_dir = self.scratch_root.join("ui_builder/projects");
        fs::create_dir_all(&proj_dir)
            .map_err(|e| EngineError::io(format!("create ui_builder projects dir: {e}")))?;
        let out_path = proj_dir.join(format!("{slug}.json"));

        let action_prefix = slug.clone();
        let project_json = json!({
            "next_id": 5,
            "nodes": [
                {
                    "id": 1,
                    "col_span": 4,
                    "offset_x": 0.0,
                    "offset_y": 0.0,
                    "width": 0.0,
                    "height": 0.0,
                    "free_pos": false,
                    "text_color": null,
                    "bg_color": null,
                    "text_style": {
                        "align": "Left",
                        "bold": false,
                        "italic": false,
                        "underline": false,
                        "script": "Normal",
                        "font_size": 0.0
                    },
                    "widget": {
                        "TopMenuBar": {
                            "brand": brand,
                            "menus": [
                                {
                                    "title": "Game",
                                    "items": [
                                        { "label": "New Game", "action_fn": format!("{action_prefix}.new_game") },
                                        { "label": "Undo Move", "action_fn": format!("{action_prefix}.undo") },
                                        { "label": "Crow Brain Hint", "action_fn": format!("{action_prefix}.hint") }
                                    ]
                                }
                            ],
                            "quick_actions": [
                                { "label": "New Game", "action_fn": format!("{action_prefix}.new_game") },
                                { "label": "Undo", "action_fn": format!("{action_prefix}.undo") },
                                { "label": "Crow Hint", "action_fn": format!("{action_prefix}.hint") }
                            ],
                            "right_actions": []
                        }
                    }
                }
            ]
        });

        let body = serde_json::to_string_pretty(&project_json)
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(&out_path, body)
            .map_err(|e| EngineError::io(format!("write ui_builder project: {e}")))?;

        let summary = format!(
            "Scaffolded UI Builder project '{}' -> {}",
            brand,
            out_path.display()
        );
        let res = json!({
            "scaffolded": true,
            "name": slug,
            "brand": brand,
            "path": out_path.to_string_lossy(),
            "summary": summary,
            "corrected": summary,
        });
        self.last_action = Some(res.clone());
        Ok(res)
    }

    fn exec_nl(&mut self, text: &str, dry_run: bool) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low == "studio info" || low == "list studio apps" || low == "studio" {
            return Ok(self.info_json());
        }
        if low.contains("list") && low.contains("project") {
            let app = if low.contains("space") {
                "space_basic"
            } else if low.contains("ui") || low.contains("builder") {
                "ui_builder"
            } else {
                "all"
            };
            return Ok(self.exec_list_projects(app));
        }
        if low.starts_with("scaffold ") || low.starts_with("create ui project ") {
            let rest = trimmed
                .splitn(2, ' ')
                .nth(1)
                .unwrap_or("chess_ui")
                .trim()
                .trim_start_matches("ui project ")
                .trim();
            return self.exec_scaffold_ui(rest, None);
        }

        // Launch ui_builder / space_basic / simple-video-editor
        let app = if low.contains("video") {
            "video_editor"
        } else if low.contains("space") || low.contains("basic") {
            "space_basic"
        } else {
            "ui_builder"
        };

        let project = if let Some(idx) = low.find(" with ") {
            Some(trimmed[idx + 6..].trim().to_string())
        } else if let Some(idx) = low.find(" project ") {
            Some(trimmed[idx + 9..].trim().to_string())
        } else {
            None
        };

        self.exec_launch(app, project.as_deref(), dry_run)
    }
}

fn list_project_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            if !p.is_file() {
                return false;
            }
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            !name.starts_with('.')
        })
        .collect();
    out.sort();
    out
}

impl AiEngine for StudioEngine {
    type Scene = StudioScene;
    type Command = StudioCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-studio",
            env!("CARGO_PKG_VERSION"),
            "studio",
            "Creative Studio Bridge: controls ui_builder (egui_studio), space_basic, and simple-video-editor",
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
            domain: "studio".to_string(),
            nodes: vec![NodeReport {
                id: "studio".to_string(),
                kind: "creative_bridge".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "launches": self.launches }),
            }],
            summary: self.info_json(),
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_string_pretty(&self.info_json())
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len() }),
        })
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            StudioCmd::Info => Ok(self.info_json()),
            StudioCmd::ListProjects { app } => Ok(self.exec_list_projects(&app)),
            StudioCmd::Launch {
                app,
                project,
                dry_run,
            } => self.exec_launch(&app, project.as_deref(), dry_run),
            StudioCmd::ScaffoldUi { name, title } => self.exec_scaffold_ui(&name, title.as_deref()),
            StudioCmd::Nl { text, dry_run } => self.exec_nl(&text, dry_run),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut eng = StudioEngine::from_env();
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-studio must conform to AIEP v0.2");
    }

    #[test]
    fn lists_studio_projects_and_dry_launches() {
        let mut eng = StudioEngine::from_env();
        let projs = eng.exec_list_projects("all");
        assert!(projs["count"].as_u64().unwrap() >= 1);
        let dry = eng.exec_launch("ui_builder", None, true).unwrap();
        assert_eq!(dry["app"], "ui_builder");
        assert_eq!(dry["dry_run"], true);
    }
}
