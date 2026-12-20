use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DEFAULT_LIMIT: usize = 100;
const DEFAULT_MAX_DEPTH: usize = 6;
const DEFAULT_MAX_BYTES: usize = 65_536;
const TAGS_FILENAME: &str = ".aiep-tags.json";

const SCHEMA: &str = r#"# aiep-fs — AIEP v0.1 Filesystem Engine
Domain: fs | Address files and folders by path.

## Scene (render)
{ "root": "/path/to/dir", "recursive": false, "max_depth": 4, "limit": 100 }

## Commands (`cmd`)
Read-only:
- list:        { "cmd":"list", "path":"/dir", "limit":50 }
- stat:        { "cmd":"stat", "path":"/file" }
- search:      { "cmd":"search", "path":"/dir", "query":"shot", "ext":"png", "max_depth":6, "limit":50 }
- find_recent: { "cmd":"find_recent", "path":"/dir", "ext":"png", "query":"shot", "max_depth":6 }
- read_text:   { "cmd":"read_text", "path":"/file.txt", "max_bytes":65536 }

Write (policy-gated):
- mkdir:       { "cmd":"mkdir", "path":"/dir/new" }
- copy:        { "cmd":"copy", "src":"/a/file.png", "dst":"/target_dir" }
- move:        { "cmd":"move", "src":"/a/file.png", "dst":"/target_dir" }
- stage_copy:  { "cmd":"stage_copy", "path":"/a/file.png" }
- paste:       { "cmd":"paste", "dst":"/target_dir" }
- tag:         { "cmd":"tag", "path":"/file", "tag":"important" }
- nl:          { "cmd":"nl", "text":"copy /a/file.png to ~/Desktop" }
"#;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct FsScene {
    pub root: String,
    #[serde(default)]
    pub recursive: bool,
    #[serde(default = "default_scene_depth")]
    pub max_depth: usize,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_scene_depth() -> usize {
    4
}

fn default_limit() -> usize {
    DEFAULT_LIMIT
}

fn default_max_depth() -> usize {
    DEFAULT_MAX_DEPTH
}

fn default_max_bytes() -> usize {
    DEFAULT_MAX_BYTES
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum FsCommand {
    List {
        path: String,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Stat {
        path: String,
    },
    Search {
        path: String,
        #[serde(default)]
        query: String,
        #[serde(default)]
        ext: Option<String>,
        #[serde(default = "default_max_depth")]
        max_depth: usize,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    FindRecent {
        path: String,
        #[serde(default)]
        ext: Option<String>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default = "default_max_depth")]
        max_depth: usize,
    },
    ReadText {
        path: String,
        #[serde(default = "default_max_bytes")]
        max_bytes: usize,
    },
    Mkdir {
        path: String,
    },
    Copy {
        src: String,
        dst: String,
    },
    Move {
        src: String,
        dst: String,
    },
    /// Copy a file path onto the persistent file clipboard so `paste` can drop it into any folder.
    StageCopy {
        path: String,
    },
    /// Paste the staged file from the file clipboard into a chosen directory.
    Paste {
        dst: String,
    },
    Tag {
        path: String,
        tag: String,
    },
    /// Lossless natural-language fallback preserving arbitrary file paths verbatim.
    Nl {
        text: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FsEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub modified_ms: u64,
}

#[derive(Default)]
pub struct FsEngine {
    last_root: Option<String>,
    last_entries: Vec<FsEntry>,
    last_warnings: Vec<String>,
}

impl FsEngine {
    pub fn new() -> Self {
        Self::default()
    }
}

impl AiEngine for FsEngine {
    type Scene = FsScene;
    type Command = FsCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-fs",
            env!("CARGO_PKG_VERSION"),
            "fs",
            "Local filesystem engine for aiep-swarm (read-only + scoped write)",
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
        let root = PathBuf::from(&scene.root);
        if !root.exists() {
            return Err(EngineError::not_found(format!(
                "path does not exist: {}",
                scene.root
            )));
        }
        let max_depth = if scene.recursive { scene.max_depth } else { 1 };
        let mut entries = Vec::new();
        let mut warnings = Vec::new();
        let mut scanned = 0usize;
        walk_dir(
            &root,
            0,
            max_depth,
            scene.limit,
            &mut scanned,
            &mut entries,
            &mut warnings,
        );
        self.last_root = Some(scene.root);
        self.last_entries = entries;
        self.last_warnings = warnings;
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            FsCommand::List { path, limit } => {
                let p = PathBuf::from(&path);
                ensure_dir(&p)?;
                let mut entries = Vec::new();
                let mut warnings = Vec::new();
                let mut scanned = 0usize;
                walk_dir(&p, 0, 1, limit, &mut scanned, &mut entries, &mut warnings);
                entries.sort_by(|a, b| a.name.cmp(&b.name));
                let count = entries.len();
                self.last_root = Some(path.clone());
                self.last_entries = entries.clone();
                self.last_warnings = warnings.clone();
                Ok(json!({
                    "path": path,
                    "count": count,
                    "entries": entries,
                    "warnings": warnings,
                }))
            }
            FsCommand::Stat { path } => {
                let p = PathBuf::from(&path);
                let meta = fs::metadata(&p).map_err(|e| map_io_err(&p, e))?;
                let entry = entry_from_meta(&p, &meta);
                Ok(json!({
                    "name": entry.name,
                    "path": entry.path,
                    "kind": entry.kind,
                    "size_bytes": entry.size_bytes,
                    "modified_ms": entry.modified_ms,
                    "readonly": meta.permissions().readonly(),
                }))
            }
            FsCommand::Search {
                path,
                query,
                ext,
                max_depth,
                limit,
            } => {
                let p = PathBuf::from(&path);
                ensure_dir(&p)?;
                let q_lower = query.to_lowercase();
                let ext_lower = ext.map(|e| e.trim_start_matches('.').to_lowercase());
                let mut all = Vec::new();
                let mut warnings = Vec::new();
                let mut scanned = 0usize;
                walk_dir(&p, 0, max_depth, usize::MAX, &mut scanned, &mut all, &mut warnings);
                let matches: Vec<FsEntry> = all
                    .into_iter()
                    .filter(|e| matches_filter(e, &q_lower, ext_lower.as_deref()))
                    .take(limit)
                    .collect();
                let count = matches.len();
                self.last_root = Some(path.clone());
                self.last_entries = matches.clone();
                self.last_warnings = warnings;
                Ok(json!({
                    "path": path,
                    "query": query,
                    "count": count,
                    "scanned": scanned,
                    "matches": matches,
                }))
            }
            FsCommand::FindRecent {
                path,
                ext,
                query,
                max_depth,
            } => {
                let p = PathBuf::from(&path);
                ensure_dir(&p)?;
                let q_lower = query.unwrap_or_default().to_lowercase();
                let ext_lower = ext.map(|e| e.trim_start_matches('.').to_lowercase());
                let mut all = Vec::new();
                let mut warnings = Vec::new();
                let mut scanned = 0usize;
                walk_dir(&p, 0, max_depth, usize::MAX, &mut scanned, &mut all, &mut warnings);
                let newest = all
                    .into_iter()
                    .filter(|e| e.kind == "file" && matches_filter(e, &q_lower, ext_lower.as_deref()))
                    .max_by(|a, b| a.modified_ms.cmp(&b.modified_ms).then_with(|| a.path.cmp(&b.path)));
                match newest {
                    Some(entry) => {
                        self.last_root = Some(path);
                        self.last_entries = vec![entry.clone()];
                        self.last_warnings = warnings;
                        Ok(json!({
                            "path": entry.path,
                            "name": entry.name,
                            "size_bytes": entry.size_bytes,
                            "modified_ms": entry.modified_ms,
                            "scanned": scanned,
                        }))
                    }
                    None => Err(EngineError::not_found(format!(
                        "no matching files found under {path}"
                    ))),
                }
            }
            FsCommand::ReadText { path, max_bytes } => {
                let p = PathBuf::from(&path);
                let meta = fs::metadata(&p).map_err(|e| map_io_err(&p, e))?;
                if meta.is_dir() {
                    return Err(EngineError::invalid(format!("{path} is a directory")));
                }
                let mut file = fs::File::open(&p).map_err(|e| map_io_err(&p, e))?;
                let mut buf = vec![0u8; max_bytes + 1];
                let mut read_total = 0usize;
                while read_total < buf.len() {
                    let n = file.read(&mut buf[read_total..]).map_err(|e| map_io_err(&p, e))?;
                    if n == 0 {
                        break;
                    }
                    read_total += n;
                }
                let truncated = read_total > max_bytes;
                let slice = &buf[..read_total.min(max_bytes)];
                let content = String::from_utf8_lossy(slice).into_owned();
                Ok(json!({
                    "path": path,
                    "size_bytes": meta.len(),
                    "truncated": truncated,
                    "content": content,
                }))
            }
            FsCommand::Mkdir { path } => {
                let p = PathBuf::from(&path);
                fs::create_dir_all(&p).map_err(|e| map_io_err(&p, e))?;
                Ok(json!({ "path": path, "created": true }))
            }
            FsCommand::Copy { src, dst } => exec_copy(&src, &dst),
            FsCommand::Move { src, dst } => exec_move(&src, &dst),
            FsCommand::StageCopy { path } => exec_stage_copy(&path),
            FsCommand::Paste { dst } => exec_paste(&dst),
            FsCommand::Tag { path, tag } => {
                let p = PathBuf::from(&path);
                if !p.exists() {
                    return Err(EngineError::not_found(format!("path not found: {path}")));
                }
                let parent = p.parent().unwrap_or_else(|| Path::new("."));
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .ok_or_else(|| EngineError::invalid(format!("invalid path: {path}")))?;
                let sidecar = parent.join(TAGS_FILENAME);
                let mut map: BTreeMap<String, Vec<String>> = if sidecar.exists() {
                    let raw = fs::read_to_string(&sidecar).map_err(|e| map_io_err(&sidecar, e))?;
                    serde_json::from_str(&raw).unwrap_or_default()
                } else {
                    BTreeMap::new()
                };
                let tags = map.entry(name).or_default();
                if !tags.iter().any(|t| t == &tag) {
                    tags.push(tag.clone());
                }
                let updated = tags.clone();
                let encoded = serde_json::to_string_pretty(&map)
                    .map_err(|e| EngineError::render(format!("failed to serialize tags: {e}")))?;
                fs::write(&sidecar, encoded).map_err(|e| map_io_err(&sidecar, e))?;
                Ok(json!({
                    "path": path,
                    "tag": tag,
                    "tags": updated,
                    "sidecar": sidecar.to_string_lossy(),
                }))
            }
            FsCommand::Nl { text } => exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let total_bytes: u64 = self.last_entries.iter().map(|e| e.size_bytes).sum();
        let nodes: Vec<NodeReport> = self
            .last_entries
            .iter()
            .take(50)
            .map(|e| NodeReport {
                id: e.path.clone(),
                kind: e.kind.clone(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "name": e.name,
                    "size_bytes": e.size_bytes,
                    "modified_ms": e.modified_ms,
                }),
            })
            .collect();

        Ok(InspectEnvelope {
            domain: "fs".to_string(),
            summary: json!({
                "root": self.last_root,
                "count": self.last_entries.len(),
                "total_bytes": total_bytes,
            }),
            nodes,
            warnings: self.last_warnings.clone(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let payload = json!({
            "root": self.last_root,
            "count": self.last_entries.len(),
            "entries": self.last_entries,
        });
        let encoded = serde_json::to_string_pretty(&payload)
            .map_err(|e| EngineError::render(format!("serialize failed: {e}")))?;
        fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({ "count": self.last_entries.len() }),
        })
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    if trimmed == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(trimmed)
}

fn resolve_target_path(src: &Path, dst_raw: &str) -> Result<PathBuf, EngineError> {
    let d = expand_tilde(dst_raw);
    if d.is_dir() || dst_raw.ends_with('/') {
        let fname = src
            .file_name()
            .ok_or_else(|| EngineError::invalid(format!("invalid source filename: {}", src.display())))?;
        Ok(d.join(fname))
    } else {
        Ok(d)
    }
}

fn exec_copy(src: &str, dst: &str) -> Result<Value, EngineError> {
    let s = expand_tilde(src);
    if !s.is_file() {
        return Err(EngineError::not_found(format!("source file not found: {}", s.display())));
    }
    let d = resolve_target_path(&s, dst)?;
    if let Some(parent) = d.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| map_io_err(parent, e))?;
        }
    }
    let bytes = fs::copy(&s, &d).map_err(|e| map_io_err(&d, e))?;
    Ok(json!({
        "src": s.to_string_lossy(),
        "dst": d.to_string_lossy(),
        "bytes": bytes,
    }))
}

fn exec_move(src: &str, dst: &str) -> Result<Value, EngineError> {
    let s = expand_tilde(src);
    if !s.exists() {
        return Err(EngineError::not_found(format!("source not found: {}", s.display())));
    }
    let d = resolve_target_path(&s, dst)?;
    if let Some(parent) = d.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| map_io_err(parent, e))?;
        }
    }
    fs::rename(&s, &d).map_err(|e| map_io_err(&d, e))?;
    Ok(json!({
        "src": s.to_string_lossy(),
        "dst": d.to_string_lossy(),
        "moved": true,
    }))
}

fn file_clipboard_path() -> PathBuf {
    if let Ok(p) = std::env::var("AIEP_FILE_CLIPBOARD") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/aiep-swarm/file_clipboard.txt");
    }
    PathBuf::from(".aiep-file-clipboard.txt")
}

fn exec_stage_copy(path: &str) -> Result<Value, EngineError> {
    let s = expand_tilde(path);
    if !s.is_file() {
        return Err(EngineError::not_found(format!("file not found: {}", s.display())));
    }
    let clip = file_clipboard_path();
    if let Some(parent) = clip.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| map_io_err(parent, e))?;
        }
    }
    let abs = s.to_string_lossy().into_owned();
    fs::write(&clip, format!("{abs}\n")).map_err(|e| map_io_err(&clip, e))?;
    Ok(json!({ "staged": true, "path": abs }))
}

fn exec_paste(dst: &str) -> Result<Value, EngineError> {
    let clip = file_clipboard_path();
    let raw = fs::read_to_string(&clip).map_err(|_| {
        EngineError::not_found("file clipboard is empty (stage a file first with `copy <path>` or `find <name> and copy it`)")
    })?;
    let src = raw.trim();
    if src.is_empty() {
        return Err(EngineError::not_found("file clipboard is empty"));
    }
    let mut res = exec_copy(src, dst)?;
    res["pasted"] = json!(true);
    Ok(res)
}

fn exec_nl(text: &str) -> Result<Value, EngineError> {
    let lower = text.to_ascii_lowercase();
    let paths: Vec<String> = text
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '?' | '!')))
        .filter(|t| t.starts_with('/') || t.starts_with("~/") || t.starts_with("./") || t.contains('/'))
        .map(String::from)
        .collect();

    if lower.contains("paste") {
        let dst = paths
            .last()
            .cloned()
            .or_else(|| resolve_named_dir(&lower))
            .ok_or_else(|| EngineError::invalid("specify a destination directory to paste into"))?;
        return exec_paste(&dst);
    }
    if lower.contains("move") || lower.starts_with("mv ") {
        if paths.len() >= 2 {
            return exec_move(&paths[0], &paths[1]);
        }
        if paths.len() == 1 {
            if let Some(dst) = resolve_named_dir(&lower) {
                return exec_move(&paths[0], &dst);
            }
        }
    }
    if lower.contains("copy") || lower.starts_with("cp ") {
        if paths.len() >= 2 {
            return exec_copy(&paths[0], &paths[1]);
        }
        if paths.len() == 1 {
            if let Some(dst) = resolve_named_dir(&lower) {
                return exec_copy(&paths[0], &dst);
            }
            return exec_stage_copy(&paths[0]);
        }
    }
    Err(EngineError::invalid(format!(
        "could not parse filesystem command from '{text}' (include file/folder paths, or use `find <name> and copy it to <dir>`)"
    )))
}

fn resolve_named_dir(lower: &str) -> Option<String> {
    for (kw, dir) in [
        ("desktop", "~/Desktop"),
        ("downloads", "~/Downloads"),
        ("documents", "~/Documents"),
        ("pictures", "~/Pictures"),
    ] {
        if lower.contains(&format!("to {kw}")) || lower.contains(&format!("into {kw}")) {
            return Some(dir.to_string());
        }
    }
    None
}

fn ensure_dir(p: &Path) -> Result<(), EngineError> {
    if !p.exists() {
        return Err(EngineError::not_found(format!(
            "directory does not exist: {}",
            p.display()
        )));
    }
    if !p.is_dir() {
        return Err(EngineError::invalid(format!(
            "not a directory: {}",
            p.display()
        )));
    }
    Ok(())
}

fn map_io_err(p: &Path, e: std::io::Error) -> EngineError {
    if e.kind() == std::io::ErrorKind::NotFound {
        EngineError::not_found(format!("{}: {e}", p.display()))
    } else {
        EngineError::io(format!("{}: {e}", p.display()))
    }
}

fn entry_from_meta(p: &Path, meta: &fs::Metadata) -> FsEntry {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().into_owned());
    let kind = if meta.is_dir() {
        "dir"
    } else if meta.is_file() {
        "file"
    } else {
        "other"
    };
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    FsEntry {
        name,
        path: p.to_string_lossy().into_owned(),
        kind: kind.to_string(),
        size_bytes: if meta.is_file() { meta.len() } else { 0 },
        modified_ms,
    }
}

fn walk_dir(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    limit: usize,
    scanned: &mut usize,
    out: &mut Vec<FsEntry>,
    warnings: &mut Vec<String>,
) {
    if depth >= max_depth || out.len() >= limit {
        return;
    }
    let read = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) => {
            warnings.push(format!("cannot read {}: {e}", dir.display()));
            return;
        }
    };
    for item in read {
        if out.len() >= limit {
            break;
        }
        let Ok(de) = item else { continue };
        let path = de.path();
        if path.file_name().and_then(|n| n.to_str()) == Some(TAGS_FILENAME) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() {
            continue;
        }
        *scanned += 1;
        let entry = entry_from_meta(&path, &meta);
        let is_dir = meta.is_dir();
        out.push(entry);
        if is_dir && depth + 1 < max_depth {
            walk_dir(&path, depth + 1, max_depth, limit, scanned, out, warnings);
        }
    }
}

fn matches_filter(entry: &FsEntry, query_lower: &str, ext_lower: Option<&str>) -> bool {
    if !query_lower.is_empty() && !entry.name.to_lowercase().contains(query_lower) {
        return false;
    }
    if let Some(ext) = ext_lower {
        let actual = Path::new(&entry.name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase());
        if actual.as_deref() != Some(ext) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aiep_fs_test_{label}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn passes_aiep_conformance() {
        let dir = temp_dir("conformance");
        fs::write(dir.join("hello.txt"), "hi").unwrap();

        let scene = json!({ "root": dir.to_string_lossy(), "recursive": false }).to_string();
        let cmd = json!({ "cmd": "list", "path": dir.to_string_lossy() }).to_string();

        let mut engine = FsEngine::new();
        aiep_core::conformance::verify_engine(&mut engine, &scene, &cmd)
            .expect("aiep-fs must conform to AIEP v0.1");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_and_write_commands_work() {
        let dir = temp_dir("ops");
        let f1 = dir.join("old.png");
        fs::write(&f1, b"123").unwrap();
        thread::sleep(Duration::from_millis(20));
        let f2 = dir.join("shot_new.png");
        fs::write(&f2, b"4567").unwrap();
        fs::write(dir.join("notes.txt"), "hello world").unwrap();

        let mut engine = FsEngine::new();

        let recent = engine
            .exec_command(FsCommand::FindRecent {
                path: dir.to_string_lossy().into(),
                ext: Some("png".into()),
                query: None,
                max_depth: 2,
            })
            .unwrap();
        assert_eq!(recent["name"], "shot_new.png");

        let txt = engine
            .exec_command(FsCommand::ReadText {
                path: dir.join("notes.txt").to_string_lossy().into(),
                max_bytes: 5,
            })
            .unwrap();
        assert_eq!(txt["content"], "hello");
        assert_eq!(txt["truncated"], true);

        let sub = dir.join("sub");
        engine
            .exec_command(FsCommand::Mkdir {
                path: sub.to_string_lossy().into(),
            })
            .unwrap();
        assert!(sub.is_dir());

        let copied = sub.join("copy.txt");
        engine
            .exec_command(FsCommand::Copy {
                src: dir.join("notes.txt").to_string_lossy().into(),
                dst: copied.to_string_lossy().into(),
            })
            .unwrap();
        assert!(copied.is_file());

        let tagged = engine
            .exec_command(FsCommand::Tag {
                path: copied.to_string_lossy().into(),
                tag: "keep".into(),
            })
            .unwrap();
        assert_eq!(tagged["tags"], json!(["keep"]));

        // Copy into an existing directory auto-appends filename.
        let copy_dir = dir.join("dest_dir");
        fs::create_dir_all(&copy_dir).unwrap();
        let dir_copy = engine
            .exec_command(FsCommand::Copy {
                src: dir.join("notes.txt").to_string_lossy().into(),
                dst: copy_dir.to_string_lossy().into(),
            })
            .unwrap();
        assert!(copy_dir.join("notes.txt").is_file());
        assert_eq!(dir_copy["bytes"], 11);

        // StageCopy -> Paste into another directory.
        let paste_dir = dir.join("paste_dir");
        fs::create_dir_all(&paste_dir).unwrap();
        std::env::set_var("AIEP_FILE_CLIPBOARD", dir.join("clip.txt"));
        engine
            .exec_command(FsCommand::StageCopy {
                path: dir.join("notes.txt").to_string_lossy().into(),
            })
            .unwrap();
        let pasted = engine
            .exec_command(FsCommand::Paste {
                dst: paste_dir.to_string_lossy().into(),
            })
            .unwrap();
        assert_eq!(pasted["pasted"], true);
        assert!(paste_dir.join("notes.txt").is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
