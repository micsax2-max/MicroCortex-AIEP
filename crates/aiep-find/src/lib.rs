use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DEFAULT_LIMIT: usize = 20;
const DEFAULT_MAX_DEPTH: usize = 12;

/// Heavy build/cache directories skipped by default so indexing stays sub-second and zero-bloat.
const DEFAULT_SKIP_DIRS: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    "node_modules",
    "target",
    "DerivedData",
    "Pods",
    ".Trash",
    "Caches",
    "Cache",
    "__pycache__",
    ".venv",
    "venv",
    ".cargo",
    ".rustup",
    ".npm",
    ".gradle",
    "cargo-targets",
];

const SCHEMA: &str = r#"# aiep-find — AIEP v0.2 Fast Zero-Bloat OS File Finder
Domain: find | Sub-millisecond filename & metadata search with zero background indexing.

## Scene (render)
{ "roots": ["/path/to/dir"] }

## Commands (`cmd`)
Read-only:
- find:    { "cmd":"find", "query":"aurora", "ext":"png", "kind":"image|audio|video|doc|code|model", "dir":"scratch", "within_days":7, "min_mb":1.0, "max_mb":100.0, "sort":"relevance|recent|largest|smallest", "limit":20 }
- recent:  { "cmd":"recent", "kind":"image", "ext":"png", "dir":"Downloads", "within_days":7, "limit":15 }
- largest: { "cmd":"largest", "kind":"video", "dir":"scratch", "min_mb":10.0, "limit":15 }
- stats:   { "cmd":"stats" }

Write (on-demand index refresh):
- index:   { "cmd":"index", "roots":["/path1","/path2"], "max_depth":12 }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct FindScene {
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
}

fn default_limit() -> usize {
    DEFAULT_LIMIT
}

fn default_max_depth() -> usize {
    DEFAULT_MAX_DEPTH
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum FindCommand {
    Index {
        #[serde(default)]
        roots: Vec<String>,
        #[serde(default = "default_max_depth")]
        max_depth: usize,
    },
    Find {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        ext: Option<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        dir: Option<String>,
        #[serde(default)]
        within_days: Option<u64>,
        #[serde(default)]
        min_mb: Option<f64>,
        #[serde(default)]
        max_mb: Option<f64>,
        #[serde(default)]
        sort: Option<String>,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Recent {
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        ext: Option<String>,
        #[serde(default)]
        dir: Option<String>,
        #[serde(default)]
        within_days: Option<u64>,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Largest {
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        dir: Option<String>,
        #[serde(default)]
        min_mb: Option<f64>,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    /// Natural-language query fallback preserving arbitrary unseen filenames verbatim.
    Nl {
        text: String,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Stats,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexedFile {
    pub path: String,
    pub name: String,
    pub name_lower: String,
    pub ext: String,
    pub size_bytes: u64,
    pub modified_ms: u64,
}

pub struct FindEngine {
    index_path: PathBuf,
    default_roots: Vec<PathBuf>,
    entries: Vec<IndexedFile>,
    indexed_at_ms: u64,
    last_index_ms: u128,
    last_matches: Vec<IndexedFile>,
}

impl FindEngine {
    pub fn open(index_path: PathBuf, default_roots: Vec<PathBuf>) -> Self {
        let mut eng = Self {
            index_path,
            default_roots,
            entries: Vec::new(),
            indexed_at_ms: 0,
            last_index_ms: 0,
            last_matches: Vec::new(),
        };
        let _ = eng.load_index();
        eng
    }

    pub fn from_env() -> Self {
        let index_path = std::env::var("AIEP_FIND_INDEX")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join(".config/aiep-swarm/find_index.tsv"))
                    .unwrap_or_else(|_| PathBuf::from("find_index.tsv"))
            });

        let roots = if let Ok(raw) = std::env::var("AIEP_FIND_ROOTS") {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(expand_tilde)
                .collect()
        } else if let Ok(home) = std::env::var("HOME") {
            let h = PathBuf::from(home);
            let candidates = [
                h.join("Desktop"),
                h.join("Documents"),
                h.join("Downloads"),
                h.join("Pictures"),
                h.join(".gemini/antigravity/scratch"),
            ];
            candidates.into_iter().filter(|p| p.is_dir()).collect()
        } else {
            vec![PathBuf::from(".")]
        };

        Self::open(index_path, roots)
    }

    /// Load compact TSV index: `size_bytes\tmodified_ms\text\tpath`
    fn load_index(&mut self) -> Result<(), String> {
        if !self.index_path.is_file() {
            return Ok(());
        }
        let file = File::open(&self.index_path).map_err(|e| e.to_string())?;
        let meta = file.metadata().ok();
        self.indexed_at_ms = meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        let mut loaded = Vec::new();
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            let mut parts = line.splitn(4, '\t');
            let Some(sz) = parts.next().and_then(|s| s.parse::<u64>().ok()) else { continue };
            let Some(mt) = parts.next().and_then(|s| s.parse::<u64>().ok()) else { continue };
            let Some(ext) = parts.next() else { continue };
            let Some(path) = parts.next() else { continue };
            let name = Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string());
            let name_lower = name.to_ascii_lowercase();
            loaded.push(IndexedFile {
                path: path.to_string(),
                name,
                name_lower,
                ext: ext.to_string(),
                size_bytes: sz,
                modified_ms: mt,
            });
        }
        self.entries = loaded;
        Ok(())
    }

    fn save_index(&self) -> Result<(), EngineError> {
        if let Some(parent) = self.index_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| EngineError::io(format!("create index dir: {e}")))?;
            }
        }
        let tmp = self.index_path.with_extension("tsv.tmp");
        let f = File::create(&tmp).map_err(|e| EngineError::io(format!("create temp index: {e}")))?;
        let mut w = BufWriter::new(f);
        for e in &self.entries {
            if e.path.contains('\t') || e.path.contains('\n') {
                continue;
            }
            writeln!(w, "{}\t{}\t{}\t{}", e.size_bytes, e.modified_ms, e.ext, e.path)
                .map_err(|err| EngineError::io(format!("write index: {err}")))?;
        }
        w.flush().map_err(|e| EngineError::io(format!("flush index: {e}")))?;
        fs::rename(&tmp, &self.index_path)
            .map_err(|e| EngineError::io(format!("commit index: {e}")))
    }

    pub fn build_index(&mut self, roots: &[PathBuf], max_depth: usize) -> Result<Value, EngineError> {
        let t0 = Instant::now();
        let target_roots: Vec<PathBuf> = if roots.is_empty() {
            self.default_roots.clone()
        } else {
            roots.to_vec()
        };

        let mut entries = Vec::with_capacity(8192);
        let mut skipped_dirs = 0usize;
        for root in &target_roots {
            if root.is_dir() {
                walk_fast(root, 0, max_depth, &mut entries, &mut skipped_dirs);
            }
        }

        self.entries = entries;
        self.indexed_at_ms = now_ms();
        self.last_index_ms = t0.elapsed().as_millis();
        self.save_index()?;

        Ok(json!({
            "roots": target_roots,
            "files_indexed": self.entries.len(),
            "skipped_dirs": skipped_dirs,
            "elapsed_ms": self.last_index_ms,
            "index_path": self.index_path.to_string_lossy(),
        }))
    }

    fn ensure_indexed(&mut self) -> Result<(), EngineError> {
        if self.entries.is_empty() {
            let roots = self.default_roots.clone();
            let _ = self.build_index(&roots, DEFAULT_MAX_DEPTH)?;
        }
        Ok(())
    }

    /// Lossless natural-language query parser: preserves arbitrary unseen filenames verbatim
    /// while extracting optional ext, kind, dir, size, time window, and sort order.
    fn exec_nl(&mut self, text: &str, limit: usize) -> Result<Value, EngineError> {
        let lower = text.to_ascii_lowercase();
        if lower.contains("reindex") || lower.contains("refresh index") || lower.contains("update file index") {
            let roots = self.default_roots.clone();
            return self.build_index(&roots, DEFAULT_MAX_DEPTH);
        }
        if lower.contains("index stats") || lower == "find stats" {
            return self.exec_command(FindCommand::Stats);
        }

        let mut ext: Option<String> = None;
        let mut kind: Option<String> = None;
        let mut dir: Option<String> = None;
        let mut within_days: Option<u64> = None;
        let mut min_mb: Option<f64> = None;
        let mut sort: Option<String> = None;
        let mut query_tokens: Vec<String> = Vec::new();

        if lower.contains("today") {
            within_days = Some(1);
        } else if lower.contains("this week") || lower.contains("past week") {
            within_days = Some(7);
        } else if lower.contains("this month") || lower.contains("past month") {
            within_days = Some(30);
        }

        if lower.contains("largest") || lower.contains("biggest") {
            sort = Some("largest".to_string());
        } else if lower.contains("smallest") {
            sort = Some("smallest".to_string());
        } else if lower.contains("recent") || lower.contains("newest") || lower.contains("latest") {
            sort = Some("recent".to_string());
        }

        const STOP: &[&str] = &[
            "find", "locate", "search", "show", "get", "me", "my", "a", "an", "the", "file",
            "files", "called", "named", "name", "matching", "with", "for", "from", "of", "on",
            "where", "is", "are", "please", "now", "recent", "newest", "latest", "largest",
            "biggest", "smallest", "modified", "created", "today", "this", "past", "week",
            "month", "over", "above", "under", "in", "folder", "directory", "dir",
        ];
        const KNOWN_EXTS: &[&str] = &[
            "png", "jpg", "jpeg", "webp", "gif", "heic", "svg", "pdf", "md", "txt", "rs",
            "py", "js", "ts", "json", "toml", "mai", "mp4", "mov", "wav", "mp3", "flac", "zip",
            "csv", "xlsx", "docx",
        ];
        const KNOWN_DIRS: &[&str] = &["desktop", "downloads", "documents", "pictures", "scratch"];

        let raw_words: Vec<&str> = text.split_whitespace().collect();
        let mut i = 0;
        while i < raw_words.len() {
            let cleaned = raw_words[i].trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '?' | '!'));
            let low = cleaned.to_ascii_lowercase();
            if cleaned.is_empty() {
                i += 1;
                continue;
            }
            if low == "in" && i + 1 < raw_words.len() {
                let next = raw_words[i + 1].trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | '?' | '!'));
                let next_low = next.to_ascii_lowercase();
                if KNOWN_DIRS.contains(&next_low.as_str()) || next.contains('/') || next.starts_with('~') {
                    dir = Some(next.to_string());
                    i += 2;
                    continue;
                }
            }
            if let Some(num_s) = low.strip_suffix("mb") {
                if let Ok(v) = num_s.parse::<f64>() {
                    min_mb = Some(v);
                    if sort.is_none() {
                        sort = Some("largest".to_string());
                    }
                    i += 1;
                    continue;
                }
            }
            if let Some(num_s) = low.strip_suffix("gb") {
                if let Ok(v) = num_s.parse::<f64>() {
                    min_mb = Some(v * 1024.0);
                    if sort.is_none() {
                        sort = Some("largest".to_string());
                    }
                    i += 1;
                    continue;
                }
            }
            if STOP.contains(&low.as_str()) {
                i += 1;
                continue;
            }
            if ext.is_none() && KNOWN_EXTS.contains(&low.trim_start_matches('.')) {
                ext = Some(low.trim_start_matches('.').to_string());
                i += 1;
                continue;
            }
            if kind.is_none() && kind_to_exts(&low).is_some() {
                kind = Some(low);
                i += 1;
                continue;
            }
            // Keep arbitrary filenames, IDs, and search terms intact.
            query_tokens.push(cleaned.to_string());
            i += 1;
        }

        let query = if query_tokens.is_empty() {
            None
        } else {
            Some(query_tokens.join(" "))
        };
        self.run_query(
            query.as_deref(),
            ext.as_deref(),
            kind.as_deref(),
            dir.as_deref(),
            within_days,
            min_mb,
            None,
            sort.as_deref(),
            limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_query(
        &mut self,
        query: Option<&str>,
        ext: Option<&str>,
        kind: Option<&str>,
        dir: Option<&str>,
        within_days: Option<u64>,
        min_mb: Option<f64>,
        max_mb: Option<f64>,
        sort: Option<&str>,
        limit: usize,
    ) -> Result<Value, EngineError> {
        let t0 = Instant::now();
        self.ensure_indexed()?;

        let tokens: Vec<String> = query
            .unwrap_or("")
            .to_ascii_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        let ext_lower = ext.map(|e| e.trim_start_matches('.').to_ascii_lowercase());
        let kind_exts: Option<&[&str]> = kind.and_then(kind_to_exts);
        let dir_lower = dir.map(|d| expand_tilde(d).to_string_lossy().to_ascii_lowercase());
        let dir_short = dir.map(|d| d.trim().to_ascii_lowercase());
        let cutoff_ms = within_days.map(|d| now_ms().saturating_sub(d.saturating_mul(86_400_000)));
        let min_bytes = min_mb.map(|m| (m * 1_048_576.0) as u64);
        let max_bytes = max_mb.map(|m| (m * 1_048_576.0) as u64);

        let mut scored: Vec<(i64, &IndexedFile)> = Vec::new();
        for f in &self.entries {
            if let Some(ref e) = ext_lower {
                if f.ext != *e {
                    continue;
                }
            }
            if let Some(exts) = kind_exts {
                if !exts.contains(&f.ext.as_str()) {
                    continue;
                }
            }
            if let (Some(ref full), Some(ref short)) = (&dir_lower, &dir_short) {
                let p_low = f.path.to_ascii_lowercase();
                if !p_low.contains(full.as_str()) && !p_low.contains(short.as_str()) {
                    continue;
                }
            }
            if let Some(cut) = cutoff_ms {
                if f.modified_ms < cut {
                    continue;
                }
            }
            if let Some(min_b) = min_bytes {
                if f.size_bytes < min_b {
                    continue;
                }
            }
            if let Some(max_b) = max_bytes {
                if f.size_bytes > max_b {
                    continue;
                }
            }

            let score = if tokens.is_empty() {
                100
            } else {
                score_match(&f.name_lower, &f.path, &tokens)
            };
            if score > 0 {
                scored.push((score, f));
            }
        }

        let sort_mode = sort.unwrap_or(if tokens.is_empty() { "recent" } else { "relevance" });
        match sort_mode {
            "recent" => scored.sort_by(|a, b| b.1.modified_ms.cmp(&a.1.modified_ms)),
            "largest" => scored.sort_by(|a, b| b.1.size_bytes.cmp(&a.1.size_bytes)),
            "smallest" => scored.sort_by(|a, b| a.1.size_bytes.cmp(&b.1.size_bytes)),
            _ => scored.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.modified_ms.cmp(&a.1.modified_ms))
            }),
        }

        let total_matches = scored.len();
        scored.truncate(limit);

        let results: Vec<Value> = scored
            .iter()
            .map(|(sc, f)| {
                json!({
                    "path": f.path,
                    "name": f.name,
                    "ext": f.ext,
                    "size_bytes": f.size_bytes,
                    "size_mb": ((f.size_bytes as f64 / 1_048_576.0) * 100.0).round() / 100.0,
                    "modified_ms": f.modified_ms,
                    "score": sc,
                })
            })
            .collect();

        let top_path = scored.first().map(|(_, f)| f.path.clone());
        self.last_matches = scored.into_iter().map(|(_, f)| f.clone()).collect();

        Ok(json!({
            "total_matches": total_matches,
            "shown": results.len(),
            "indexed_files": self.entries.len(),
            "search_ms": t0.elapsed().as_millis(),
            "top_path": top_path,
            "matches": results,
        }))
    }
}

impl AiEngine for FindEngine {
    type Scene = FindScene;
    type Command = FindCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-find",
            env!("CARGO_PKG_VERSION"),
            "find",
            "Ultra-fast zero-bloat OS file finder with lightweight on-demand metadata index",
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
        let roots: Vec<PathBuf> = scene.roots.iter().map(|s| expand_tilde(s)).collect();
        let _ = self.build_index(&roots, scene.max_depth)?;
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            FindCommand::Index { roots, max_depth } => {
                let paths: Vec<PathBuf> = roots.iter().map(|s| expand_tilde(s)).collect();
                self.build_index(&paths, max_depth)
            }
            FindCommand::Find {
                query,
                ext,
                kind,
                dir,
                within_days,
                min_mb,
                max_mb,
                sort,
                limit,
            } => self.run_query(
                query.as_deref(),
                ext.as_deref(),
                kind.as_deref(),
                dir.as_deref(),
                within_days,
                min_mb,
                max_mb,
                sort.as_deref(),
                limit,
            ),
            FindCommand::Recent {
                kind,
                ext,
                dir,
                within_days,
                limit,
            } => self.run_query(
                None,
                ext.as_deref(),
                kind.as_deref(),
                dir.as_deref(),
                within_days,
                None,
                None,
                Some("recent"),
                limit,
            ),
            FindCommand::Largest {
                kind,
                dir,
                min_mb,
                limit,
            } => self.run_query(
                None,
                None,
                kind.as_deref(),
                dir.as_deref(),
                None,
                min_mb,
                None,
                Some("largest"),
                limit,
            ),
            FindCommand::Nl { text, limit } => self.exec_nl(&text, limit),
            FindCommand::Stats => {
                let bytes = fs::metadata(&self.index_path).map(|m| m.len()).unwrap_or(0);
                Ok(json!({
                    "index_path": self.index_path.to_string_lossy(),
                    "files_indexed": self.entries.len(),
                    "index_bytes": bytes,
                    "indexed_at_ms": self.indexed_at_ms,
                    "last_index_ms": self.last_index_ms,
                    "default_roots": self.default_roots,
                }))
            }
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let nodes = self
            .last_matches
            .iter()
            .take(30)
            .map(|f| NodeReport {
                id: f.path.clone(),
                kind: if f.ext.is_empty() { "file" } else { &f.ext }.to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "name": f.name,
                    "size_bytes": f.size_bytes,
                    "modified_ms": f.modified_ms,
                }),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "find".to_string(),
            summary: json!({
                "files_indexed": self.entries.len(),
                "last_matches": self.last_matches.len(),
                "last_index_ms": self.last_index_ms,
            }),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let encoded = serde_json::to_string_pretty(&self.last_matches)
            .map_err(|e| EngineError::render(format!("serialize failed: {e}")))?;
        fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({ "count": self.last_matches.len() }),
        })
    }
}

fn kind_to_exts(kind: &str) -> Option<&'static [&'static str]> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "image" | "images" | "photo" | "photos" | "picture" | "pictures" => {
            Some(&["png", "jpg", "jpeg", "webp", "gif", "heic", "bmp", "tiff", "svg"])
        }
        "audio" | "music" | "sound" => Some(&["wav", "mp3", "flac", "m4a", "aac", "ogg", "mid", "midi"]),
        "video" | "videos" | "movie" | "movies" => Some(&["mp4", "mov", "mkv", "webm", "avi", "m4v"]),
        "doc" | "docs" | "document" | "documents" => {
            Some(&["pdf", "md", "txt", "doc", "docx", "rtf", "pages", "csv", "xlsx"])
        }
        "code" | "source" => {
            Some(&["rs", "py", "js", "ts", "tsx", "go", "c", "h", "cpp", "swift", "java", "json", "toml", "yaml", "sh", "html", "css"])
        }
        "model" | "models" | "ai" => Some(&["mai", "onnx", "gguf", "safetensors", "pt", "bin"]),
        "archive" | "archives" => Some(&["zip", "tar", "gz", "tgz", "7z", "rar", "dmg"]),
        _ => None,
    }
}

fn score_match(name_lower: &str, path: &str, tokens: &[String]) -> i64 {
    let mut total = 0i64;
    let path_lower = path.to_ascii_lowercase();
    for tok in tokens {
        if name_lower == tok {
            total += 200;
        } else if name_lower.starts_with(tok) {
            total += 120;
        } else if name_lower.contains(tok) {
            total += 80;
        } else if is_subsequence(tok, name_lower) {
            total += 35;
        } else if path_lower.contains(tok) {
            total += 25;
        } else {
            return 0; // All tokens must match somewhere.
        }
    }
    total
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut nb = needle.bytes();
    let Some(mut target) = nb.next() else { return true };
    for b in haystack.bytes() {
        if b == target {
            match nb.next() {
                Some(next) => target = next,
                None => return true,
            }
        }
    }
    false
}

fn walk_fast(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    out: &mut Vec<IndexedFile>,
    skipped_dirs: &mut usize,
) {
    if depth >= max_depth {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else { return };
    for item in read.flatten() {
        let path = item.path();
        let Ok(ft) = item.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            if DEFAULT_SKIP_DIRS.contains(&name.as_str()) {
                *skipped_dirs += 1;
                continue;
            }
            walk_fast(&path, depth + 1, max_depth, out, skipped_dirs);
        } else if ft.is_file() {
            if name == ".DS_Store" {
                continue;
            }
            let Ok(meta) = item.metadata() else { continue };
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let ext = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            let name_lower = name.to_ascii_lowercase();
            out.push(IndexedFile {
                path: path.to_string_lossy().into_owned(),
                name,
                name_lower,
                ext,
                size_bytes: meta.len(),
                modified_ms,
            });
        }
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance_and_searches_fast() {
        let root = std::env::temp_dir().join(format!("aiep_find_test_{}", std::process::id()));
        let idx = std::env::temp_dir().join(format!("aiep_find_idx_{}.tsv", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_file(&idx);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(root.join("node_modules")).unwrap();

        fs::write(root.join("aurora_shot.png"), vec![0u8; 4096]).unwrap();
        fs::write(root.join("sub/router_micro_q8.mai"), vec![0u8; 8192]).unwrap();
        fs::write(root.join("node_modules/ignored.js"), b"noise").unwrap();

        let mut engine = FindEngine::open(idx.clone(), vec![root.clone()]);
        aiep_core::conformance::verify_engine(
            &mut engine,
            &json!({ "roots": [root.to_string_lossy()] }).to_string(),
            r#"{"cmd":"stats"}"#,
        )
        .expect("aiep-find must conform to AIEP v0.2");

        // node_modules should be skipped, leaving 2 indexed files.
        let st = engine.exec_command(FindCommand::Stats).unwrap();
        assert_eq!(st["files_indexed"], 2);

        // Fuzzy + kind search.
        let found = engine
            .exec_command(FindCommand::Find {
                query: Some("arora".into()),
                ext: None,
                kind: Some("image".into()),
                dir: None,
                within_days: None,
                min_mb: None,
                max_mb: None,
                sort: None,
                limit: 5,
            })
            .unwrap();
        assert_eq!(found["total_matches"], 1);
        assert_eq!(found["matches"][0]["name"], "aurora_shot.png");

        // Largest search should put the 8 KB .mai first.
        let big = engine
            .exec_command(FindCommand::Largest {
                kind: Some("model".into()),
                dir: None,
                min_mb: None,
                limit: 5,
            })
            .unwrap();
        assert_eq!(big["matches"][0]["name"], "router_micro_q8.mai");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_file(&idx);
    }
}
