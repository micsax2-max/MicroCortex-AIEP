use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Default pheromone half-life in seconds (7 days). Unpinned breadcrumbs fade over time
/// unless reinforced by `recall` or `drop`.
const DEFAULT_HALF_LIFE_SECS: f64 = 7.0 * 24.0 * 3600.0;
const DEFAULT_LIMIT: usize = 10;
const MIN_ALIVE_STRENGTH: f64 = 0.05;

const SCHEMA: &str = r#"# aiep-mem — AIEP v0.2 Breadcrumb Memory & Learning Store
Domain: memory | Shared persistent swarm memory with pheromone decay, parent trails, and TSV consolidation.

## Scene (render)
{ "query": "", "limit": 20 }

## Commands (`cmd`)
Read-only:
- get:        { "cmd":"get", "key":"pref.blur" }
- recall:     { "cmd":"recall", "query":"blur", "tag":"pref", "prefix":"pref.", "limit":10 }
- trail:      { "cmd":"trail", "key":"step.2", "limit":10 }  (or "id":"bc_...")
- stats:      { "cmd":"stats" }

Write (policy-gated):
- drop:       { "cmd":"drop", "key":"pref.blur", "value":6, "tags":["pref"], "source":"pcai", "parent_id":null, "ttl_secs":null, "pin":false }
- pin:        { "cmd":"pin", "key":"pref.blur", "pinned":true }
- prune:      { "cmd":"prune", "min_strength":0.05 }
- export_tsv: { "cmd":"export_tsv", "path":"/tmp/learned.tsv", "min_hits":1 }

Destructive (policy-gated):
- forget:     { "cmd":"forget", "key":"pref.blur" }  (or "id":"bc_...")
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct MemScene {
    #[serde(default)]
    pub query: String,
    #[serde(default = "default_scene_limit")]
    pub limit: usize,
}

fn default_scene_limit() -> usize {
    20
}

fn default_limit() -> usize {
    DEFAULT_LIMIT
}

fn default_min_strength() -> f64 {
    MIN_ALIVE_STRENGTH
}

fn default_min_hits() -> u64 {
    1
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum MemCommand {
    Drop {
        key: String,
        value: Value,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        source: Option<String>,
        #[serde(default)]
        parent_id: Option<String>,
        #[serde(default)]
        ttl_secs: Option<u64>,
        #[serde(default)]
        pin: bool,
    },
    Get {
        key: String,
    },
    Recall {
        #[serde(default)]
        query: String,
        #[serde(default)]
        tag: Option<String>,
        #[serde(default)]
        prefix: Option<String>,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Trail {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        key: Option<String>,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Pin {
        key: String,
        pinned: bool,
    },
    Forget {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        key: Option<String>,
    },
    Prune {
        #[serde(default = "default_min_strength")]
        min_strength: f64,
    },
    /// Export recipe/learned breadcrumbs (where `value` is `{"prompt":...,"aiep_json":...}`)
    /// to a `prompt<TAB>aiep_json` TSV for `micro-ai train` / `registry compile`.
    ExportTsv {
        path: String,
        #[serde(default = "default_min_hits")]
        min_hits: u64,
    },
    Stats,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Breadcrumb {
    pub id: String,
    pub key: String,
    pub value: Value,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub strength: f64,
    pub hits: u64,
    pub created_ms: u64,
    pub updated_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u64>,
    #[serde(default)]
    pub pinned: bool,
}

impl Breadcrumb {
    pub fn effective_strength(&self, now_ms: u64) -> f64 {
        if self.pinned {
            return self.strength.max(1.0);
        }
        let age_secs = now_ms.saturating_sub(self.updated_ms) as f64 / 1000.0;
        if let Some(ttl) = self.ttl_secs {
            if age_secs >= ttl as f64 {
                return 0.0;
            }
        }
        let decay = 0.5_f64.powf(age_secs / DEFAULT_HALF_LIFE_SECS);
        self.strength * decay
    }
}

pub struct MemEngine {
    db_path: PathBuf,
    entries: BTreeMap<String, Breadcrumb>, // keyed by id
    next_seq: u64,
    last_snapshot: Vec<Breadcrumb>,
}

impl MemEngine {
    pub fn open(db_path: PathBuf) -> Self {
        let mut entries = BTreeMap::new();
        let mut max_seq = 0u64;
        if let Ok(raw) = fs::read_to_string(&db_path) {
            for line in raw.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(bc) = serde_json::from_str::<Breadcrumb>(trimmed) {
                    if let Some(num) = bc.id.strip_prefix("bc_").and_then(|s| s.parse::<u64>().ok()) {
                        max_seq = max_seq.max(num);
                    }
                    entries.insert(bc.id.clone(), bc);
                }
            }
        }
        Self {
            db_path,
            entries,
            next_seq: max_seq + 1,
            last_snapshot: Vec::new(),
        }
    }

    pub fn from_env() -> Self {
        let path = std::env::var("AIEP_MEM_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                if let Ok(home) = std::env::var("HOME") {
                    PathBuf::from(home).join(".config/aiep-swarm/memory.jsonl")
                } else {
                    PathBuf::from("memory.jsonl")
                }
            });
        Self::open(path)
    }

    fn save_all(&self) -> Result<(), EngineError> {
        if let Some(parent) = self.db_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| EngineError::io(format!("create mem dir: {e}")))?;
            }
        }
        let tmp = tmp_path(&self.db_path);
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)
            .map_err(|e| EngineError::io(format!("open temp mem db: {e}")))?;
        for bc in self.entries.values() {
            let line = serde_json::to_string(bc)
                .map_err(|e| EngineError::render(format!("serialize breadcrumb: {e}")))?;
            writeln!(file, "{line}")
                .map_err(|e| EngineError::io(format!("write temp mem db: {e}")))?;
        }
        file.flush()
            .map_err(|e| EngineError::io(format!("flush temp mem db: {e}")))?;
        fs::rename(&tmp, &self.db_path)
            .map_err(|e| EngineError::io(format!("commit mem db: {e}")))
    }

    fn latest_id_for_key(&self, key: &str, now_ms: u64) -> Option<String> {
        self.entries
            .values()
            .filter(|b| b.key == key && b.effective_strength(now_ms) > 0.0)
            .max_by_key(|b| b.updated_ms)
            .map(|b| b.id.clone())
    }
}

impl AiEngine for MemEngine {
    type Scene = MemScene;
    type Command = MemCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-mem",
            env!("CARGO_PKG_VERSION"),
            "memory",
            "Shared breadcrumb memory & learning store (pheromone decay, parent trails, TSV export)",
        )
        .with_formats(&["json", "tsv"])
    }

    fn schema(&self) -> &'static str {
        SCHEMA
    }

    fn render_scene(
        &mut self,
        scene: Self::Scene,
        _opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError> {
        let now = now_ms();
        let q = scene.query.to_lowercase();
        let mut list: Vec<Breadcrumb> = self
            .entries
            .values()
            .filter(|b| {
                b.effective_strength(now) >= MIN_ALIVE_STRENGTH
                    && (q.is_empty()
                        || b.key.to_lowercase().contains(&q)
                        || b.value.to_string().to_lowercase().contains(&q))
            })
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            b.effective_strength(now)
                .partial_cmp(&a.effective_strength(now))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        list.truncate(scene.limit);
        self.last_snapshot = list;
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        let now = now_ms();
        match cmd {
            MemCommand::Drop {
                key,
                value,
                tags,
                source,
                parent_id,
                ttl_secs,
                pin,
            } => {
                let key = key.trim().to_string();
                if key.is_empty() {
                    return Err(EngineError::invalid("`key` must not be empty"));
                }
                // If an active breadcrumb with the same key exists and no new parent_id is given,
                // reinforce it in place (pheromone trail behavior).
                let existing_id = if parent_id.is_none() {
                    self.latest_id_for_key(&key, now)
                } else {
                    None
                };

                let (bc, reinforced) = if let Some(id) = existing_id {
                    let entry = self.entries.get_mut(&id).unwrap();
                    let eff = entry.effective_strength(now);
                    entry.value = value;
                    entry.strength = (eff + 0.5).min(10.0);
                    entry.hits += 1;
                    entry.updated_ms = now;
                    if !tags.is_empty() {
                        for t in tags {
                            if !entry.tags.contains(&t) {
                                entry.tags.push(t);
                            }
                        }
                    }
                    if source.is_some() {
                        entry.source = source;
                    }
                    if ttl_secs.is_some() {
                        entry.ttl_secs = ttl_secs;
                    }
                    if pin {
                        entry.pinned = true;
                    }
                    (entry.clone(), true)
                } else {
                    let id = format!("bc_{}", self.next_seq);
                    self.next_seq += 1;
                    let bc = Breadcrumb {
                        id: id.clone(),
                        key,
                        value,
                        tags,
                        source,
                        parent_id,
                        strength: if pin { 2.0 } else { 1.0 },
                        hits: 1,
                        created_ms: now,
                        updated_ms: now,
                        ttl_secs,
                        pinned: pin,
                    };
                    self.entries.insert(id, bc.clone());
                    (bc, false)
                };

                self.save_all()?;
                Ok(json!({
                    "id": bc.id,
                    "key": bc.key,
                    "value": bc.value,
                    "strength": bc.strength,
                    "hits": bc.hits,
                    "pinned": bc.pinned,
                    "reinforced": reinforced,
                }))
            }
            MemCommand::Get { key } => {
                let Some(id) = self.latest_id_for_key(key.trim(), now) else {
                    return Err(EngineError::not_found(format!("no breadcrumb for key '{key}'")));
                };
                let entry = self.entries.get_mut(&id).unwrap();
                entry.hits += 1;
                entry.strength = (entry.effective_strength(now) + 0.1).min(10.0);
                entry.updated_ms = now;
                let snap = entry.clone();
                self.save_all()?;
                Ok(json!({
                    "id": snap.id,
                    "key": snap.key,
                    "value": snap.value,
                    "tags": snap.tags,
                    "source": snap.source,
                    "strength": snap.strength,
                    "hits": snap.hits,
                    "pinned": snap.pinned,
                }))
            }
            MemCommand::Recall {
                query,
                tag,
                prefix,
                limit,
            } => {
                let terms: Vec<String> = query
                    .to_lowercase()
                    .split(|c: char| !c.is_alphanumeric() && c != '.' && c != '_')
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
                let tag_lower = tag.map(|t| t.to_lowercase());

                let mut scored: Vec<(f64, String)> = Vec::new();
                for bc in self.entries.values() {
                    let eff = bc.effective_strength(now);
                    if eff < MIN_ALIVE_STRENGTH {
                        continue;
                    }
                    if let Some(ref p) = prefix {
                        if !bc.key.starts_with(p.as_str()) {
                            continue;
                        }
                    }
                    if let Some(ref t) = tag_lower {
                        if !bc.tags.iter().any(|bt| bt.to_lowercase() == *t) {
                            continue;
                        }
                    }
                    let relevance = if terms.is_empty() {
                        1.0
                    } else {
                        let key_l = bc.key.to_lowercase();
                        let val_l = bc.value.to_string().to_lowercase();
                        let tags_l = bc.tags.join(" ").to_lowercase();
                        let mut rel = 0.0;
                        for term in &terms {
                            if key_l.contains(term) {
                                rel += 3.0;
                            }
                            if tags_l.contains(term) {
                                rel += 2.0;
                            }
                            if val_l.contains(term) {
                                rel += 1.0;
                            }
                        }
                        rel
                    };
                    if relevance > 0.0 {
                        scored.push((relevance * eff, bc.id.clone()));
                    }
                }

                scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
                scored.truncate(limit);

                let mut matches = Vec::with_capacity(scored.len());
                for (score, id) in scored {
                    if let Some(bc) = self.entries.get_mut(&id) {
                        bc.hits += 1;
                        bc.updated_ms = now;
                        matches.push(json!({
                            "id": bc.id,
                            "key": bc.key,
                            "value": bc.value,
                            "tags": bc.tags,
                            "score": (score * 100.0).round() / 100.0,
                            "strength": (bc.strength * 100.0).round() / 100.0,
                            "hits": bc.hits,
                            "pinned": bc.pinned,
                        }));
                    }
                }
                if !matches.is_empty() {
                    let _ = self.save_all();
                }
                let top_value = matches.first().and_then(|m| m.get("value")).cloned();
                Ok(json!({
                    "count": matches.len(),
                    "top_value": top_value,
                    "matches": matches,
                }))
            }
            MemCommand::Trail { id, key, limit } => {
                let start_id = match (id, key) {
                    (Some(i), _) => i,
                    (None, Some(k)) => self
                        .latest_id_for_key(k.trim(), now)
                        .ok_or_else(|| EngineError::not_found(format!("no breadcrumb for key '{k}'")))?,
                    (None, None) => return Err(EngineError::invalid("provide either `id` or `key`")),
                };

                let mut chain = Vec::new();
                let mut visited = HashSet::new();
                let mut cur = Some(start_id);
                while let Some(cid) = cur {
                    if chain.len() >= limit || !visited.insert(cid.clone()) {
                        break;
                    }
                    let Some(bc) = self.entries.get(&cid) else { break };
                    chain.push(bc.clone());
                    cur = bc.parent_id.clone();
                }
                chain.reverse(); // chronological: oldest ancestor -> target
                Ok(json!({ "count": chain.len(), "trail": chain }))
            }
            MemCommand::Pin { key, pinned } => {
                let Some(id) = self.latest_id_for_key(key.trim(), now) else {
                    return Err(EngineError::not_found(format!("no breadcrumb for key '{key}'")));
                };
                let entry = self.entries.get_mut(&id).unwrap();
                entry.pinned = pinned;
                if pinned {
                    entry.strength = entry.strength.max(2.0);
                }
                self.save_all()?;
                Ok(json!({ "id": id, "key": key, "pinned": pinned }))
            }
            MemCommand::Forget { id, key } => {
                let target_id = match (id, key) {
                    (Some(i), _) => i,
                    (None, Some(k)) => self
                        .latest_id_for_key(k.trim(), now)
                        .ok_or_else(|| EngineError::not_found(format!("no breadcrumb for key '{k}'")))?,
                    (None, None) => return Err(EngineError::invalid("provide either `id` or `key`")),
                };
                let removed = self.entries.remove(&target_id).is_some();
                if !removed {
                    return Err(EngineError::not_found(format!("breadcrumb '{target_id}' not found")));
                }
                self.save_all()?;
                Ok(json!({ "id": target_id, "removed": true }))
            }
            MemCommand::Prune { min_strength } => {
                let before = self.entries.len();
                self.entries
                    .retain(|_, bc| bc.effective_strength(now) >= min_strength);
                let removed = before - self.entries.len();
                if removed > 0 {
                    self.save_all()?;
                }
                Ok(json!({ "before": before, "after": self.entries.len(), "removed": removed }))
            }
            MemCommand::ExportTsv { path, min_hits } => {
                let out_path = PathBuf::from(&path);
                if let Some(parent) = out_path.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent)
                            .map_err(|e| EngineError::io(format!("create export dir: {e}")))?;
                    }
                }
                let mut rows = 0usize;
                let mut buf = String::new();
                for bc in self.entries.values() {
                    if bc.hits < min_hits {
                        continue;
                    }
                    if let (Some(prompt), Some(aiep_val)) =
                        (bc.value.get("prompt").and_then(Value::as_str), bc.value.get("aiep_json"))
                    {
                        let json_str = match aiep_val {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        let clean_p = prompt.replace(['\t', '\r', '\n'], " ");
                        let clean_j = json_str.replace(['\t', '\r', '\n'], " ");
                        buf.push_str(&format!("{clean_p}\t{clean_j}\n"));
                        rows += 1;
                    }
                }
                fs::write(&out_path, buf)
                    .map_err(|e| EngineError::io(format!("write export tsv {path}: {e}")))?;
                Ok(json!({ "path": path, "rows_exported": rows }))
            }
            MemCommand::Stats => {
                let total = self.entries.len();
                let pinned = self.entries.values().filter(|b| b.pinned).count();
                let active = self
                    .entries
                    .values()
                    .filter(|b| b.effective_strength(now) >= MIN_ALIVE_STRENGTH)
                    .count();
                let recipes = self
                    .entries
                    .values()
                    .filter(|b| b.value.get("prompt").is_some() && b.value.get("aiep_json").is_some())
                    .count();
                let bytes = fs::metadata(&self.db_path).map(|m| m.len()).unwrap_or(0);
                Ok(json!({
                    "db_path": self.db_path.to_string_lossy(),
                    "total": total,
                    "active": active,
                    "pinned": pinned,
                    "recipes": recipes,
                    "bytes": bytes,
                }))
            }
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        let now = now_ms();
        let nodes = self
            .last_snapshot
            .iter()
            .take(50)
            .map(|b| NodeReport {
                id: b.id.clone(),
                kind: if b.pinned { "pinned" } else { "breadcrumb" }.to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "key": b.key,
                    "value": b.value,
                    "strength": (b.effective_strength(now) * 100.0).round() / 100.0,
                    "hits": b.hits,
                }),
            })
            .collect();
        Ok(InspectEnvelope {
            domain: "memory".to_string(),
            summary: json!({
                "total": self.entries.len(),
                "shown": self.last_snapshot.len(),
                "db_path": self.db_path.to_string_lossy(),
            }),
            nodes,
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let all: Vec<&Breadcrumb> = self.entries.values().collect();
        let encoded = serde_json::to_string_pretty(&all)
            .map_err(|e| EngineError::render(format!("serialize failed: {e}")))?;
        fs::write(path, encoded).map_err(|e| EngineError::io(format!("write {path}: {e}")))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({ "count": all.len() }),
        })
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".tmp");
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(label: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("aiep_mem_{label}_{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&p);
        p
    }

    #[test]
    fn passes_aiep_conformance() {
        let db = temp_db("conf");
        let mut engine = MemEngine::open(db.clone());
        aiep_core::conformance::verify_engine(
            &mut engine,
            r#"{"query":"","limit":5}"#,
            r#"{"cmd":"stats"}"#,
        )
        .expect("aiep-mem must conform to AIEP v0.2");
        let _ = fs::remove_file(&db);
    }

    #[test]
    fn drop_reinforce_recall_trail_and_export() {
        let db = temp_db("ops");
        let tsv = std::env::temp_dir().join(format!("aiep_mem_export_{}.tsv", std::process::id()));
        let _ = fs::remove_file(&tsv);

        let mut eng = MemEngine::open(db.clone());

        let r1 = eng
            .exec_command(MemCommand::Drop {
                key: "pref.blur".into(),
                value: json!(6),
                tags: vec!["pref".into(), "image".into()],
                source: Some("pcai".into()),
                parent_id: None,
                ttl_secs: None,
                pin: true,
            })
            .unwrap();
        let id1 = r1["id"].as_str().unwrap().to_string();

        // Drop a child breadcrumb linked to id1.
        let r2 = eng
            .exec_command(MemCommand::Drop {
                key: "last.edit".into(),
                value: json!("/tmp/out/edited.png"),
                tags: vec!["image".into()],
                source: Some("pcai".into()),
                parent_id: Some(id1.clone()),
                ttl_secs: None,
                pin: false,
            })
            .unwrap();
        assert_eq!(r2["reinforced"], false);

        // Reinforce pref.blur in place.
        let r1b = eng
            .exec_command(MemCommand::Drop {
                key: "pref.blur".into(),
                value: json!(8),
                tags: vec![],
                source: None,
                parent_id: None,
                ttl_secs: None,
                pin: false,
            })
            .unwrap();
        assert_eq!(r1b["reinforced"], true);
        assert_eq!(r1b["hits"], 2);

        // Store a learned recipe breadcrumb and export to TSV.
        eng.exec_command(MemCommand::Drop {
            key: "recipe.blur_bg".into(),
            value: json!({
                "prompt": "blur background",
                "aiep_json": {"op":"filter","kind":"gaussian","radius":8}
            }),
            tags: vec!["recipe".into()],
            source: Some("escalation".into()),
            parent_id: None,
            ttl_secs: None,
            pin: false,
        })
        .unwrap();

        let trail = eng
            .exec_command(MemCommand::Trail {
                id: None,
                key: Some("last.edit".into()),
                limit: 5,
            })
            .unwrap();
        assert_eq!(trail["count"], 2);
        assert_eq!(trail["trail"][0]["key"], "pref.blur");
        assert_eq!(trail["trail"][1]["key"], "last.edit");

        let exp = eng
            .exec_command(MemCommand::ExportTsv {
                path: tsv.to_string_lossy().into(),
                min_hits: 1,
            })
            .unwrap();
        assert_eq!(exp["rows_exported"], 1);
        let content = fs::read_to_string(&tsv).unwrap();
        assert!(content.starts_with("blur background\t{"));

        // Verify persistence across reopen.
        let mut eng2 = MemEngine::open(db.clone());
        let got = eng2.exec_command(MemCommand::Get { key: "pref.blur".into() }).unwrap();
        assert_eq!(got["value"], 8);

        let _ = fs::remove_file(&db);
        let _ = fs::remove_file(&tsv);
    }
}
