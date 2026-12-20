use std::path::PathBuf;
use std::process::Command;

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-pixelmator — AIEP v0.2 Pixelmator Pro Specialist
Domain: pixelmator | Controls Pixelmator Pro on macOS via its native AppleScript dictionary.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:      { "cmd":"info" }
- status:    { "cmd":"status" }

Write:
- open:      { "cmd":"open", "path":"~/Desktop/photo.png" }
- new_doc:   { "cmd":"new_doc", "width":1920, "height":1080, "from_clipboard":false }
- ml_action: { "cmd":"ml_action", "action":"remove_background|super_resolution|enhance|sharpen|denoise|deband|auto_white_balance|auto_light|auto_color_balance|select_subject" }
- transform: { "cmd":"transform", "action":"resize|rotate_left|rotate_right|rotate_180|flip_h|flip_v|trim|merge_all|merge_visible|undo|redo", "width":1920, "height":1080 }
- preset:    { "cmd":"preset", "kind":"color|effects", "name":"Vivid" }
- export:    { "cmd":"export", "path":"~/Desktop/out.png", "format":"PNG|JPEG|WebP|HEIC|TIFF|PSD|PDF|SVG|GIF", "for_web":false }
- nl:        { "cmd":"nl", "text":"remove background in pixelmator pro" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PixelmatorScene {
    #[serde(default)]
    pub dry: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PixelmatorEngine {
    last_action: Option<Value>,
    count: usize,
}

impl PixelmatorEngine {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum PixelmatorCmd {
    /// Report engine capabilities and supported Pixelmator Pro operations.
    Info,
    /// Inspect Pixelmator Pro status and front document dimensions/layers.
    Status {
        #[serde(default)]
        dry_run: bool,
    },
    /// Open an image or .pxd file in Pixelmator Pro.
    Open {
        path: String,
        #[serde(default)]
        dry_run: bool,
    },
    /// Create a new blank document or a document from the clipboard.
    NewDoc {
        #[serde(default = "default_width")]
        width: u32,
        #[serde(default = "default_height")]
        height: u32,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        from_clipboard: bool,
        #[serde(default)]
        dry_run: bool,
    },
    /// Run a Pixelmator Pro ML / Auto-enhancement command on the front document (or `path` if given).
    MlAction {
        action: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        intensity: Option<f64>,
        #[serde(default)]
        dry_run: bool,
    },
    /// Run a canvas/image/layer transform (resize, rotate, flip, trim, merge, undo, redo).
    Transform {
        action: String,
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        algorithm: Option<String>,
        #[serde(default)]
        trim_mode: Option<String>,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        dry_run: bool,
    },
    /// Apply a named Color Adjustments or Effects preset to the current layer.
    Preset {
        #[serde(default = "default_preset_kind")]
        kind: String,
        name: String,
        #[serde(default)]
        dry_run: bool,
    },
    /// Export the front document to PNG, JPEG, WebP, HEIC, TIFF, PSD, PDF, SVG, GIF, or Pixelmator Pro.
    Export {
        #[serde(default)]
        path: Option<String>,
        #[serde(default = "default_format")]
        format: String,
        #[serde(default)]
        for_web: bool,
        #[serde(default)]
        quality: Option<u32>,
        #[serde(default)]
        dry_run: bool,
    },
    /// Natural-language command parser for Pixelmator Pro requests.
    Nl {
        text: String,
        #[serde(default)]
        dry_run: bool,
    },
}

fn default_width() -> u32 {
    1920
}

fn default_height() -> u32 {
    1080
}

fn default_preset_kind() -> String {
    "color".to_string()
}

fn default_format() -> String {
    "PNG".to_string()
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    } else if trimmed == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(trimmed)
}

fn escape_applescript(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn normalize_export_format(raw: &str) -> (&'static str, &'static str) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => ("JPEG", "jpg"),
        "webp" => ("WebP", "webp"),
        "heic" => ("HEIC", "heic"),
        "tif" | "tiff" => ("TIFF", "tiff"),
        "psd" => ("PSD", "psd"),
        "pdf" => ("PDF", "pdf"),
        "svg" => ("SVG", "svg"),
        "gif" => ("GIF", "gif"),
        "pxd" | "pixelmator" | "pixelmator pro" => ("Pixelmator Pro", "pxd"),
        _ => ("PNG", "png"),
    }
}

fn normalize_algorithm(raw: Option<&str>) -> &'static str {
    match raw.unwrap_or("ml super resolution").trim().to_ascii_lowercase().as_str() {
        "lanczos" => "lanczos",
        "bilinear" => "bilinear",
        "nearest" => "nearest",
        "none" => "none",
        _ => "ml super resolution",
    }
}

fn normalize_trim_mode(raw: Option<&str>) -> &'static str {
    match raw.unwrap_or("transparency").trim().to_ascii_lowercase().as_str() {
        "top_left" | "top left" | "top left color" => "top left color",
        "bottom_right" | "bottom right" | "bottom right color" => "bottom right color",
        _ => "transparency",
    }
}

fn run_osascript(script: &str, dry_run: bool) -> Result<(String, bool), EngineError> {
    if dry_run {
        return Ok((String::new(), false));
    }
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|e| EngineError::io(format!("failed to invoke osascript: {e}")))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        let hint = if stderr.contains("Not authorized") || stderr.contains("-1743") {
            " (Grant Automation permission for Pixelmator Pro in System Settings → Privacy & Security → Automation)"
        } else if stderr.contains("Can’t get document 1") || stderr.contains("Can't get document 1") {
            " (Open an image in Pixelmator Pro first, or pass a file path)"
        } else {
            ""
        };
        return Err(EngineError::io(format!(
            "Pixelmator Pro AppleScript failed: {stderr}{hint}"
        )));
    }
    Ok((stdout, true))
}

pub fn build_ml_script(action: &str, path: Option<&str>, intensity: Option<f64>) -> Result<(&'static str, String), EngineError> {
    let open_prefix = if let Some(p) = path {
        let abs = expand_tilde(p);
        let esc = escape_applescript(&abs.to_string_lossy());
        format!("    open POSIX file \"{esc}\"\n    delay 0.4\n")
    } else {
        String::new()
    };

    let (canonical, body) = match action.trim().to_ascii_lowercase().as_str() {
        "remove_background" | "remove background" | "rmbg" | "cutout" => (
            "remove_background",
            "    remove background front document".to_string(),
        ),
        "super_resolution" | "super resolution" | "upscale" | "ml_super_resolution" => (
            "super_resolution",
            "    super resolution front document".to_string(),
        ),
        "enhance" | "ml_enhance" | "auto_enhance" | "auto enhance" => (
            "enhance",
            "    enhance front document".to_string(),
        ),
        "sharpen" | "sharpen_image" | "sharpen image" => {
            let amt = intensity.map(|v| (v * 100.0).round() as i32).unwrap_or(35).clamp(1, 100);
            (
                "sharpen",
                format!(
                    "    tell color adjustments of current layer of front document\n        set sharpen to {amt}\n        set sharpen radius to 2.0\n    end tell"
                ),
            )
        }
        "denoise" | "ml_denoise" | "remove_noise" => {
            let lvl = intensity.unwrap_or(0.5).clamp(0.0, 1.0);
            (
                "denoise",
                format!("    denoise front document intensity {lvl:.2}"),
            )
        }
        "deband" => ("deband", "    deband front document".to_string()),
        "auto_white_balance" | "white_balance" | "auto white balance" => (
            "auto_white_balance",
            "    auto white balance front document".to_string(),
        ),
        "auto_light" | "auto light" | "lighting" => (
            "auto_light",
            "    auto light front document".to_string(),
        ),
        "auto_color_balance" | "auto color balance" | "color_balance" => (
            "auto_color_balance",
            "    auto color balance front document".to_string(),
        ),
        "auto_hue_saturation" | "auto hue and saturation" => (
            "auto_hue_saturation",
            "    auto hue and saturation front document".to_string(),
        ),
        "auto_levels_contrast" | "auto levels" => (
            "auto_levels_contrast",
            "    auto levels contrast front document".to_string(),
        ),
        "select_subject" | "select subject" => (
            "select_subject",
            "    select subject front document with smart refine".to_string(),
        ),
        other => {
            return Err(EngineError::invalid(format!(
                "unknown ML action '{other}'. Supported: remove_background, super_resolution, enhance, denoise, deband, auto_white_balance, auto_light, auto_color_balance, auto_hue_saturation, auto_levels_contrast, select_subject"
            )));
        }
    };

    let script = format!(
        "tell application \"Pixelmator Pro\"\n    activate\n{open_prefix}{body}\n    return name of front document\nend tell"
    );
    Ok((canonical, script))
}

pub fn build_transform_script(
    action: &str,
    width: Option<u32>,
    height: Option<u32>,
    algorithm: Option<&str>,
    trim_mode: Option<&str>,
    path: Option<&str>,
) -> Result<(&'static str, String), EngineError> {
    let open_prefix = if let Some(p) = path {
        let abs = expand_tilde(p);
        let esc = escape_applescript(&abs.to_string_lossy());
        format!("    open POSIX file \"{esc}\"\n    delay 0.4\n")
    } else {
        String::new()
    };

    let (canonical, body) = match action.trim().to_ascii_lowercase().as_str() {
        "resize" | "resize_image" => {
            let algo = normalize_algorithm(algorithm);
            let line = match (width, height) {
                (Some(w), Some(h)) => format!("    resize image front document width {w} height {h} algorithm {algo}"),
                (Some(w), None) => format!("    resize image front document width {w} algorithm {algo}"),
                (None, Some(h)) => format!("    resize image front document height {h} algorithm {algo}"),
                (None, None) => {
                    return Err(EngineError::invalid(
                        "resize requires width and/or height".to_string(),
                    ))
                }
            };
            ("resize", line)
        }
        "rotate_left" | "rotate left" | "rotate_ccw" => ("rotate_left", "    rotate left front document".to_string()),
        "rotate_right" | "rotate right" | "rotate_cw" => ("rotate_right", "    rotate right front document".to_string()),
        "rotate_180" | "rotate 180" => ("rotate_180", "    rotate 180 front document".to_string()),
        "flip_h" | "flip_horizontal" | "flip horizontally" => ("flip_h", "    flip horizontally front document".to_string()),
        "flip_v" | "flip_vertical" | "flip vertically" => ("flip_v", "    flip vertically front document".to_string()),
        "trim" | "trim_canvas" => {
            let mode = normalize_trim_mode(trim_mode);
            ("trim", format!("    trim canvas front document mode {mode}"))
        }
        "merge_all" | "flatten" => ("merge_all", "    merge all front document".to_string()),
        "merge_visible" => ("merge_visible", "    merge visible front document".to_string()),
        "undo" => ("undo", "    undo front document".to_string()),
        "redo" => ("redo", "    redo front document".to_string()),
        other => {
            return Err(EngineError::invalid(format!(
                "unknown transform '{other}'. Supported: resize, rotate_left, rotate_right, rotate_180, flip_h, flip_v, trim, merge_all, merge_visible, undo, redo"
            )));
        }
    };

    let script = format!(
        "tell application \"Pixelmator Pro\"\n    activate\n{open_prefix}{body}\n    return name of front document\nend tell"
    );
    Ok((canonical, script))
}

fn extract_dimensions(text: &str) -> (Option<u32>, Option<u32>) {
    let lower = text.to_ascii_lowercase();
    for tok in lower.split_whitespace() {
        let clean = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        if let Some((a, b)) = clean.split_once('x') {
            if let (Ok(w), Ok(h)) = (a.parse::<u32>(), b.parse::<u32>()) {
                if w > 0 && h > 0 {
                    return (Some(w), Some(h));
                }
            }
        }
    }
    let words: Vec<&str> = lower.split_whitespace().collect();
    let mut w = None;
    let mut h = None;
    for pair in words.windows(2) {
        if pair[0] == "width" || pair[0] == "w" {
            w = pair[1].trim_end_matches("px").parse::<u32>().ok();
        }
        if pair[0] == "height" || pair[0] == "h" {
            h = pair[1].trim_end_matches("px").parse::<u32>().ok();
        }
    }
    (w, h)
}

fn extract_path_token(text: &str) -> Option<String> {
    for tok in text.split_whitespace() {
        let clean = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '.' | ';'));
        if clean.starts_with("~/") || clean.starts_with('/') {
            return Some(clean.to_string());
        }
    }
    None
}

fn parse_nl_to_cmd(text: &str, dry_run: bool) -> PixelmatorCmd {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let path = extract_path_token(trimmed);

    if lower.contains("status") || lower.contains("what is open") || lower.contains("current document") || lower.contains("front document") {
        return PixelmatorCmd::Status { dry_run };
    }
    if lower.contains("from clipboard") {
        return PixelmatorCmd::NewDoc {
            width: 1920,
            height: 1080,
            name: None,
            from_clipboard: true,
            dry_run,
        };
    }
    if lower.contains("new document") || lower.contains("new canvas") || lower.starts_with("new pixelmator") {
        let (w, h) = extract_dimensions(trimmed);
        return PixelmatorCmd::NewDoc {
            width: w.unwrap_or(1920),
            height: h.unwrap_or(1080),
            name: None,
            from_clipboard: false,
            dry_run,
        };
    }
    if lower.contains("export") || lower.contains("save as") {
        let fmt = if lower.contains("webp") {
            "WebP"
        } else if lower.contains("jpeg") || lower.contains("jpg") {
            "JPEG"
        } else if lower.contains("heic") {
            "HEIC"
        } else if lower.contains("tiff") || lower.contains("tif") {
            "TIFF"
        } else if lower.contains("psd") {
            "PSD"
        } else if lower.contains("pdf") {
            "PDF"
        } else if lower.contains("svg") {
            "SVG"
        } else if lower.contains("gif") {
            "GIF"
        } else {
            "PNG"
        };
        let out_path = if let Some(p) = path {
            Some(p)
        } else if lower.contains("desktop") {
            Some("~/Desktop".to_string())
        } else if lower.contains("downloads") {
            Some("~/Downloads".to_string())
        } else {
            None
        };
        return PixelmatorCmd::Export {
            path: out_path,
            format: fmt.to_string(),
            for_web: lower.contains("for web") || lower.contains("optimized"),
            quality: None,
            dry_run,
        };
    }
    if lower.contains("remove background") || lower.contains("remove the background") || lower.contains("cut out") || lower.contains("cutout") {
        return PixelmatorCmd::MlAction {
            action: "remove_background".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("super resolution") || lower.contains("upscale") || lower.contains("300%") {
        return PixelmatorCmd::MlAction {
            action: "super_resolution".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("denoise") || lower.contains("remove noise") {
        return PixelmatorCmd::MlAction {
            action: "denoise".to_string(),
            path,
            intensity: Some(0.5),
            dry_run,
        };
    }
    if lower.contains("deband") {
        return PixelmatorCmd::MlAction {
            action: "deband".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("white balance") {
        return PixelmatorCmd::MlAction {
            action: "auto_white_balance".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("auto light") || lower.contains("fix lighting") {
        return PixelmatorCmd::MlAction {
            action: "auto_light".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("color balance") {
        return PixelmatorCmd::MlAction {
            action: "auto_color_balance".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("select subject") || lower.contains("select the subject") {
        return PixelmatorCmd::MlAction {
            action: "select_subject".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("sharpen") {
        return PixelmatorCmd::MlAction {
            action: "sharpen".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("enhance") {
        return PixelmatorCmd::MlAction {
            action: "enhance".to_string(),
            path,
            intensity: None,
            dry_run,
        };
    }
    if lower.contains("resize") {
        let (w, h) = extract_dimensions(trimmed);
        return PixelmatorCmd::Transform {
            action: "resize".to_string(),
            width: w,
            height: h,
            algorithm: Some("ml super resolution".to_string()),
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("rotate left") || lower.contains("counterclockwise") {
        return PixelmatorCmd::Transform {
            action: "rotate_left".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("rotate right") || lower.contains("clockwise") {
        return PixelmatorCmd::Transform {
            action: "rotate_right".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("rotate 180") {
        return PixelmatorCmd::Transform {
            action: "rotate_180".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("flip horizontal") || lower.contains("mirror") {
        return PixelmatorCmd::Transform {
            action: "flip_h".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("flip vertical") {
        return PixelmatorCmd::Transform {
            action: "flip_v".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("trim") {
        return PixelmatorCmd::Transform {
            action: "trim".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: Some("transparency".to_string()),
            path,
            dry_run,
        };
    }
    if lower.contains("merge all") || lower.contains("flatten") {
        return PixelmatorCmd::Transform {
            action: "merge_all".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("merge visible") {
        return PixelmatorCmd::Transform {
            action: "merge_visible".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("undo") {
        return PixelmatorCmd::Transform {
            action: "undo".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if lower.contains("redo") {
        return PixelmatorCmd::Transform {
            action: "redo".to_string(),
            width: None,
            height: None,
            algorithm: None,
            trim_mode: None,
            path,
            dry_run,
        };
    }
    if let Some(p) = path {
        return PixelmatorCmd::Open { path: p, dry_run };
    }
    PixelmatorCmd::Status { dry_run }
}

impl PixelmatorEngine {
    fn execute_cmd(&mut self, cmd: PixelmatorCmd) -> Result<Value, EngineError> {
        match cmd {
            PixelmatorCmd::Info => Ok(json!({
                "engine": "aiep-pixelmator",
                "app": "Pixelmator Pro",
                "ml_actions": [
                    "remove_background", "super_resolution", "enhance", "denoise", "deband",
                    "auto_white_balance", "auto_light", "auto_color_balance",
                    "auto_hue_saturation", "auto_levels_contrast", "select_subject"
                ],
                "transforms": [
                    "resize", "rotate_left", "rotate_right", "rotate_180",
                    "flip_h", "flip_v", "trim", "merge_all", "merge_visible", "undo", "redo"
                ],
                "export_formats": ["PNG", "JPEG", "WebP", "HEIC", "TIFF", "PSD", "PDF", "SVG", "GIF", "Pixelmator Pro"]
            })),
            PixelmatorCmd::Status { dry_run } => {
                let script = r#"if application "Pixelmator Pro" is running then
    tell application "Pixelmator Pro"
        set docCount to count of documents
        if docCount > 0 then
            set d to front document
            return "running|" & docCount & "|" & (name of d) & "|" & (width of d) & "|" & (height of d) & "|" & (count of layers of d)
        else
            return "running|0||0|0|0"
        end if
    end tell
else
    return "stopped|0||0|0|0"
end if"#;
                let (out, executed) = run_osascript(script, dry_run)?;
                if !executed {
                    return Ok(json!({ "dry_run": true, "script": script }));
                }
                let parts: Vec<&str> = out.split('|').collect();
                let running = parts.first().copied() == Some("running");
                let doc_count: usize = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
                let doc_name = parts.get(2).copied().unwrap_or("");
                let width: u32 = parts.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
                let height: u32 = parts.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
                let layers: usize = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(0);
                Ok(json!({
                    "running": running,
                    "open_documents": doc_count,
                    "front_document": if doc_count > 0 {
                        json!({ "name": doc_name, "width": width, "height": height, "layers": layers })
                    } else {
                        Value::Null
                    }
                }))
            }
            PixelmatorCmd::Open { path, dry_run } => {
                let abs = expand_tilde(&path);
                if !dry_run && !abs.exists() {
                    return Err(EngineError::not_found(format!(
                        "file does not exist: {}",
                        abs.display()
                    )));
                }
                let esc = escape_applescript(&abs.to_string_lossy());
                let script = format!(
                    "tell application \"Pixelmator Pro\"\n    activate\n    open POSIX file \"{esc}\"\n    return name of front document\nend tell"
                );
                let (doc, executed) = run_osascript(&script, dry_run)?;
                Ok(json!({
                    "action": "open",
                    "path": abs.to_string_lossy(),
                    "document": if executed { json!(doc) } else { Value::Null },
                    "executed": executed,
                    "script": script
                }))
            }
            PixelmatorCmd::NewDoc {
                width,
                height,
                name,
                from_clipboard,
                dry_run,
            } => {
                let script = if from_clipboard {
                    "tell application \"Pixelmator Pro\"\n    activate\n    make document from clipboard\n    return name of front document\nend tell".to_string()
                } else {
                    let name_prop = match name.as_deref() {
                        Some(n) if !n.trim().is_empty() => {
                            format!(", name:\"{}\"", escape_applescript(n.trim()))
                        }
                        _ => String::new(),
                    };
                    format!(
                        "tell application \"Pixelmator Pro\"\n    activate\n    make new document with properties {{width:{width}, height:{height}{name_prop}}}\n    return name of front document\nend tell"
                    )
                };
                let (doc, executed) = run_osascript(&script, dry_run)?;
                Ok(json!({
                    "action": "new_doc",
                    "from_clipboard": from_clipboard,
                    "width": width,
                    "height": height,
                    "document": if executed { json!(doc) } else { Value::Null },
                    "executed": executed,
                    "script": script
                }))
            }
            PixelmatorCmd::MlAction {
                action,
                path,
                intensity,
                dry_run,
            } => {
                let (canonical, script) = build_ml_script(&action, path.as_deref(), intensity)?;
                let (doc, executed) = run_osascript(&script, dry_run)?;
                Ok(json!({
                    "action": canonical,
                    "document": if executed { json!(doc) } else { Value::Null },
                    "executed": executed,
                    "script": script
                }))
            }
            PixelmatorCmd::Transform {
                action,
                width,
                height,
                algorithm,
                trim_mode,
                path,
                dry_run,
            } => {
                let (canonical, script) = build_transform_script(
                    &action,
                    width,
                    height,
                    algorithm.as_deref(),
                    trim_mode.as_deref(),
                    path.as_deref(),
                )?;
                let (doc, executed) = run_osascript(&script, dry_run)?;
                Ok(json!({
                    "action": canonical,
                    "document": if executed { json!(doc) } else { Value::Null },
                    "executed": executed,
                    "script": script
                }))
            }
            PixelmatorCmd::Preset { kind, name, dry_run } => {
                let esc = escape_applescript(name.trim());
                let is_effects = kind.trim().eq_ignore_ascii_case("effects")
                    || kind.trim().eq_ignore_ascii_case("effect");
                let verb = if is_effects {
                    "apply effects preset"
                } else {
                    "apply color adjustments preset"
                };
                let script = format!(
                    "tell application \"Pixelmator Pro\"\n    activate\n    {verb} current layer of front document name \"{esc}\"\n    return name of front document\nend tell"
                );
                let (doc, executed) = run_osascript(&script, dry_run)?;
                Ok(json!({
                    "action": "preset",
                    "kind": if is_effects { "effects" } else { "color" },
                    "name": name,
                    "document": if executed { json!(doc) } else { Value::Null },
                    "executed": executed,
                    "script": script
                }))
            }
            PixelmatorCmd::Export {
                path,
                format,
                for_web,
                quality,
                dry_run,
            } => {
                let (as_fmt, ext) = normalize_export_format(&format);
                let mut out_path = match path {
                    Some(p) if !p.trim().is_empty() => expand_tilde(&p),
                    _ => expand_tilde(&format!("~/Desktop/pixelmator_export.{ext}")),
                };
                if out_path.is_dir() || out_path.extension().is_none() {
                    out_path = out_path.join(format!("pixelmator_export.{ext}"));
                }
                let esc = escape_applescript(&out_path.to_string_lossy());
                let verb = if for_web && matches!(as_fmt, "PNG" | "JPEG" | "GIF" | "SVG" | "WebP") {
                    "export for web"
                } else {
                    "export"
                };
                let props = match quality {
                    Some(q) if matches!(as_fmt, "JPEG" | "WebP" | "HEIC") => {
                        format!(" with properties {{compression factor:{}}}", q.min(100))
                    }
                    _ => String::new(),
                };
                let script = format!(
                    "tell application \"Pixelmator Pro\"\n    {verb} front document to file (POSIX file \"{esc}\" as text) as {as_fmt}{props}\n    return name of front document\nend tell"
                );
                let (doc, executed) = run_osascript(&script, dry_run)?;
                Ok(json!({
                    "action": "export",
                    "format": as_fmt,
                    "for_web": for_web,
                    "output_path": out_path.to_string_lossy(),
                    "document": if executed { json!(doc) } else { Value::Null },
                    "executed": executed,
                    "script": script
                }))
            }
            PixelmatorCmd::Nl { text, dry_run } => {
                let parsed = parse_nl_to_cmd(&text, dry_run);
                self.execute_cmd(parsed)
            }
        }
    }
}

impl AiEngine for PixelmatorEngine {
    type Scene = PixelmatorScene;
    type Command = PixelmatorCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-pixelmator",
            env!("CARGO_PKG_VERSION"),
            "pixelmator",
            "Pixelmator Pro specialist: ML Remove Background, Super Resolution, Enhance, Denoise, transforms, presets & export",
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
        let out = self.execute_cmd(command)?;
        self.count += 1;
        self.last_action = Some(out.clone());
        Ok(out)
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "pixelmator".to_string(),
            summary: json!({
                "app": "Pixelmator Pro",
                "actions_run": self.count,
                "last_action": self.last_action,
            }),
            nodes: vec![NodeReport {
                id: "pixelmator".to_string(),
                kind: "app".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "actions_run": self.count,
                }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&json!({
            "actions_run": self.count,
            "last_action": self.last_action,
        }))
        .map_err(|e| EngineError::io(e.to_string()))?;
        std::fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len(), "actions_run": self.count }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let mut eng = PixelmatorEngine::new();
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-pixelmator must conform to AIEP v0.2");
    }

    #[test]
    fn generates_valid_ml_and_transform_scripts() {
        let (act, script) = build_ml_script("remove_background", None, None).unwrap();
        assert_eq!(act, "remove_background");
        assert!(script.contains("remove background front document"));

        let (act2, script2) =
            build_transform_script("resize", Some(1920), Some(1080), Some("lanczos"), None, None)
                .unwrap();
        assert_eq!(act2, "resize");
        assert!(script2.contains("resize image front document width 1920 height 1080 algorithm lanczos"));
    }

    #[test]
    fn nl_parses_common_pixelmator_requests() {
        let mut eng = PixelmatorEngine::new();
        let r1 = eng
            .exec_command(PixelmatorCmd::Nl {
                text: "remove background in pixelmator pro".to_string(),
                dry_run: true,
            })
            .unwrap();
        assert_eq!(r1["action"], "remove_background");

        let r2 = eng
            .exec_command(PixelmatorCmd::Nl {
                text: "resize image to 1280x720 in pixelmator".to_string(),
                dry_run: true,
            })
            .unwrap();
        assert_eq!(r2["action"], "resize");
        assert!(r2["script"].as_str().unwrap().contains("width 1280 height 720"));
    }
}
