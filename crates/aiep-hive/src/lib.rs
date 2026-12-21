pub mod hnsw;
pub mod knowledge;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use aiep_drone::DroneDna;
use hnsw::{BinVec, HnswIndex, EMBED_DIM, L0_STRIDE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCHEMA: &str = r#"# aiep-hive — AIEP v0.2 Pinhead Brain (Phase 2: 10K+ Neuron HNSW Vector Thalamus)
Domain: hive | Indexes 10K–100K+ micro-neurons in an int8-quantized pure-Rust HNSW graph, runs multi-wave spreading activation, and reinforces Hebbian synapses.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:        { "cmd":"info" }
- brain_stats: { "cmd":"brain_stats" }
- synapses:    { "cmd":"synapses", "limit":20 }
- benchmark:   { "cmd":"benchmark", "queries":50, "top_k":5 }

Write:
- reindex:     { "cmd":"reindex" }
- grow_cortex: { "cmd":"grow_cortex", "count":10000 }
- think:       { "cmd":"think", "goal":"remove background from my photo and save it", "top_k":5, "waves":2, "reinforce":true }
- wire:        { "cmd":"wire", "from":"find", "to":"open", "delta":0.35 }
- sleep_prune: { "cmd":"sleep_prune", "decay":0.95, "min_weight":0.08 }
- nl:          { "cmd":"nl", "text":"grow cortex 10000" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct HiveScene {
    #[serde(default)]
    pub dry: bool,
}

fn default_top_k() -> usize {
    5
}
fn default_waves() -> usize {
    2
}
fn default_true() -> bool {
    true
}
fn default_limit() -> usize {
    20
}
fn default_delta() -> f32 {
    0.25
}
fn default_decay() -> f32 {
    0.95
}
fn default_min_weight() -> f32 {
    0.08
}
fn default_grow_count() -> usize {
    10_000
}
fn default_bench_queries() -> usize {
    50
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum HiveCmd {
    Info,
    BrainStats,
    Synapses {
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Reindex,
    GrowCortex {
        #[serde(default = "default_grow_count")]
        count: usize,
    },
    Benchmark {
        #[serde(default = "default_bench_queries")]
        queries: usize,
        #[serde(default = "default_top_k")]
        top_k: usize,
    },
    Think {
        goal: String,
        #[serde(default = "default_top_k")]
        top_k: usize,
        #[serde(default = "default_waves")]
        waves: usize,
        #[serde(default = "default_true")]
        reinforce: bool,
    },
    Wire {
        from: String,
        to: String,
        #[serde(default = "default_delta")]
        delta: f32,
    },
    SleepPrune {
        #[serde(default = "default_decay")]
        decay: f32,
        #[serde(default = "default_min_weight")]
        min_weight: f32,
    },
    IngestFolder {
        path: String,
        #[serde(default = "default_bench_queries")]
        max_files: usize,
    },
    StudyTopic {
        topic: String,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Recall {
        query: String,
        #[serde(default = "default_top_k")]
        top_k: usize,
    },
    Nl {
        text: String,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct SynapticGraph {
    pub edges: BTreeMap<String, f32>,
    pub fire_counts: BTreeMap<String, u64>,
    pub total_thoughts: u64,
    pub updated_ms: u64,
}

pub struct HiveEngine {
    config_path: PathBuf,
    registry_dir: PathBuf,
    mem_path: PathBuf,
    synapse_path: PathBuf,
    hnsw_path: PathBuf,
    knowledge_path: PathBuf,
    index: HnswIndex,
    graph: SynapticGraph,
    last_thought: Option<Value>,
}

impl Default for HiveEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl HiveEngine {
    pub fn from_env() -> Self {
        let root_dir = std::env::var("AIEP_SWARM_ROOT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm")
            });

        let config_path = root_dir.join("swarm.example.json");
        let registry_dir = std::env::var("AIEP_REGISTRY_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("registry"));

        let cfg_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join(".config/aiep-swarm"))
            .unwrap_or_else(|_| PathBuf::from("."));

        let mem_path = std::env::var("AIEP_MEM_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| cfg_dir.join("memory.jsonl"));

        let synapse_path = root_dir.join("data/synapses.json");
        let hnsw_path = std::env::var("AIEP_HNSW_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("data/thalamus.hnsw.bin"));
        Self::with_all_paths(config_path, registry_dir, mem_path, synapse_path, hnsw_path)
    }

    pub fn with_paths(
        config_path: PathBuf,
        registry_dir: PathBuf,
        mem_path: PathBuf,
        synapse_path: PathBuf,
    ) -> Self {
        let hnsw_path = synapse_path.with_file_name("thalamus.hnsw.bin");
        Self::with_all_paths(config_path, registry_dir, mem_path, synapse_path, hnsw_path)
    }

    pub fn with_all_paths(
        config_path: PathBuf,
        registry_dir: PathBuf,
        mem_path: PathBuf,
        synapse_path: PathBuf,
        hnsw_path: PathBuf,
    ) -> Self {
        let knowledge_path = synapse_path.with_file_name("knowledge.jsonl");
        let index = HnswIndex::load(&hnsw_path).unwrap_or_default();
        let mut eng = Self {
            config_path,
            registry_dir,
            mem_path,
            synapse_path,
            hnsw_path,
            knowledge_path,
            index,
            graph: SynapticGraph::default(),
            last_thought: None,
        };
        eng.graph = load_graph(&eng.synapse_path);
        eng.seed_innate_reflexes();
        if eng.index.is_empty() {
            eng.rebuild_index();
        }
        eng
    }

    fn seed_innate_reflexes(&mut self) {
        if !self.graph.edges.is_empty() {
            return;
        }
        let innate = [
            ("find", "open", 0.65),
            ("find", "fs", 0.55),
            ("find", "pixelmator", 0.45),
            ("web", "clip", 0.70),
            ("scout", "queen", 0.80),
            ("queen", "coach", 0.75),
            ("coach", "dream", 0.60),
            ("teach", "coach", 0.65),
            ("medic", "mem", 0.60),
            ("ask", "mem", 0.55),
            ("mesh", "guard", 0.50),
            ("voice", "hive", 0.50),
        ];
        for (a, b, w) in innate {
            self.graph.edges.insert(format!("{a}->{b}"), w);
        }
    }

    fn reload_graph(&mut self) {
        let fresh = load_graph(&self.synapse_path);
        if !fresh.edges.is_empty() || !fresh.fire_counts.is_empty() || fresh.total_thoughts > 0 {
            self.graph = fresh;
        }
    }

    fn save_graph(&self) {
        if let Some(parent) = self.synapse_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(body) = serde_json::to_string_pretty(&self.graph) {
            let _ = fs::write(&self.synapse_path, body);
        }
    }

    /// Rebuild HNSW index from core specialists + hatched drones in `registry/`.
    pub fn rebuild_index(&mut self) -> usize {
        let mut idx = HnswIndex::new(12, 40);

        if let Ok(raw) = fs::read_to_string(&self.config_path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(arr) = val.get("engines").and_then(Value::as_array) {
                    for e in arr {
                        if e.get("enabled").and_then(Value::as_bool) == Some(false) {
                            continue;
                        }
                        let Some(name) = e.get("name").and_then(Value::as_str) else {
                            continue;
                        };
                        let domain = e.get("domain").and_then(Value::as_str).unwrap_or(name);
                        let desc = e.get("description").and_then(Value::as_str).unwrap_or("");
                        let kws: Vec<&str> = e
                            .get("keywords")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        let corpus = format!("{name} {domain} {desc} {}", kws.join(" "));
                        idx.insert(
                            name.to_string(),
                            "core".to_string(),
                            domain.to_string(),
                            &embed_text(&corpus),
                        );
                    }
                }
            }
        }

        if let Ok(entries) = fs::read_dir(&self.registry_dir) {
            for ent in entries.flatten() {
                let dir = ent.path();
                let dna_path = dir.join("dna.json");
                if !dir.is_dir() || !dna_path.is_file() {
                    continue;
                }
                let Ok(raw) = fs::read_to_string(&dna_path) else {
                    continue;
                };
                let Ok(dna) = serde_json::from_str::<DroneDna>(&raw) else {
                    continue;
                };
                let mut phrases = Vec::new();
                for act in &dna.actions {
                    phrases.push(act.name.replace('_', " "));
                    phrases.push(act.description.clone());
                    for p in &act.phrases {
                        phrases.push(p.clone());
                    }
                }
                let corpus = format!(
                    "{} {} {} {} {}",
                    dna.name,
                    dna.app,
                    dna.kind,
                    dna.description,
                    phrases.join(" ")
                );
                idx.insert(
                    format!("{}/{}", dna.name, dna.name),
                    format!("drone:{}", dna.kind),
                    dna.name.clone(),
                    &embed_text(&corpus),
                );
            }
        }

        self.index = idx;
        let _ = self.index.save(&self.hnsw_path);
        self.index.len()
    }

    /// Grow the Pinhead Brain cortex by inserting up to 10,000,000 binary-quantized micro-neurons into HNSW.
    fn exec_grow_cortex(&mut self, count: usize) -> Result<Value, EngineError> {
        let n = count.clamp(100, 10_000_000);
        let t0 = Instant::now();
        self.index.reserve_additional(n);
        if n >= 500_000 {
            self.index.ef_construction = 16;
        } else if n >= 50_000 && self.index.ef_construction > 24 {
            self.index.ef_construction = 24;
        }

        let regions: &[(&str, &[&str], &[&str])] = &[
            ("os", &["window", "finder", "disk", "volume", "battery", "spotlight", "hotkey", "clipboard", "screen", "notification"], &["inspect", "toggle", "arrange", "monitor", "optimize", "clean", "sync", "backup", "restore", "audit"]),
            ("code", &["rust", "python", "swift", "git", "cargo", "compiler", "linter", "debugger", "test", "refactor"], &["compile", "format", "profile", "benchmark", "diff", "commit", "bisect", "verify", "parse", "generate"]),
            ("photo", &["image", "layer", "mask", "exposure", "saturation", "sharpness", "denoise", "upscale", "background", "export"], &["enhance", "crop", "resize", "retouch", "blend", "grade", "filter", "trim", "convert", "render"]),
            ("music", &["violin", "piano", "melody", "chord", "tempo", "rhythm", "harmony", "midi", "synth", "reverb"], &["compose", "transpose", "quantize", "harmonize", "arpeggiate", "mix", "master", "play", "record", "score"]),
            ("security", &["sha256", "sandbox", "quarantine", "firewall", "malware", "startup", "permission", "certificate", "audit", "hash"], &["scan", "verify", "pin", "isolate", "block", "inspect", "alert", "harden", "encrypt", "sign"]),
            ("web", &["browser", "search", "article", "summary", "url", "bookmark", "feed", "wiki", "download", "clip"], &["fetch", "extract", "summarize", "open", "archive", "index", "translate", "compare", "cite", "monitor"]),
            ("science", &["physics", "biology", "chemistry", "astronomy", "neural", "colony", "stigmergy", "quantum", "optics", "genetics"], &["simulate", "model", "compute", "analyze", "plot", "verify", "derive", "classify", "cluster", "predict"]),
            ("automation", &["workflow", "schedule", "trigger", "macro", "pipeline", "webhook", "timer", "watcher", "queue", "batch"], &["run", "chain", "fanout", "retry", "debounce", "log", "notify", "route", "dispatch", "throttle"]),
            ("writing", &["grammar", "spelling", "outline", "draft", "email", "notes", "markdown", "report", "title", "tone"], &["proofread", "rewrite", "condense", "expand", "format", "polish", "check", "organize", "tag", "export"]),
            ("network", &["lan", "peer", "mesh", "socket", "dns", "ping", "latency", "packet", "sync", "tunnel"], &["discover", "connect", "delegate", "broadcast", "measure", "route", "mirror", "probe", "verify", "bridge"]),
        ];

        // Precompute domain IDs and 1000 base semantic binary prototypes (10 regions * 10 nouns * 10 verbs)
        // so growing 10,000,000 neurons performs ZERO heap String allocations in the hot loop!
        let mut dom_ids = Vec::with_capacity(regions.len());
        let mut prototypes: Vec<(u32, BinVec)> = Vec::with_capacity(1000);
        for (region, nouns, verbs) in regions {
            let did = self.index.ensure_domain(region);
            dom_ids.push(did);
            for &noun in *nouns {
                for &verb in *verbs {
                    let corpus = format!("{region} {verb} {noun} micro neuron shard");
                    prototypes.push((did, BinVec::quantize(&embed_text(&corpus))));
                }
            }
        }

        let before = self.index.len();
        let proto_len = prototypes.len();
        for i in 0..n {
            let (dom_idx, base) = prototypes[i % proto_len];
            // Deterministically perturb 12 sparse bits per shard so every neuron has a unique
            // semantic neighborhood around its region/verb/noun prototype.
            let mut words = base.0;
            let mut h = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(0xBF58_476D_1CE4_E5B9);
            for _ in 0..12 {
                h ^= h >> 30;
                h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                let bit = (h & 255) as usize;
                words[bit >> 6] ^= 1u64 << (bit & 63);
            }
            self.index.insert_shard(dom_idx, BinVec(words));
        }

        let build_ms = t0.elapsed().as_millis();
        let disk_bytes = self
            .index
            .save(&self.hnsw_path)
            .map_err(EngineError::io)?;
        let ram_bytes = self.index.approx_ram_bytes();
        let bpn = if !self.index.is_empty() {
            ram_bytes / self.index.len()
        } else {
            0
        };

        Ok(json!({
            "grown": true,
            "phase": "Phase 3 (1-bit Binary Quantized + Flat u32 Arena)",
            "neurons_before": before,
            "neurons_added": n,
            "neurons_total": self.index.len(),
            "hnsw_max_level": self.index.max_level,
            "build_ms": build_ms,
            "bytes_per_neuron": bpn,
            "approx_ram_mb": ((ram_bytes as f64 / 1_048_576.0) * 100.0).round() / 100.0,
            "disk_file": self.hnsw_path.to_string_lossy(),
            "disk_mb": ((disk_bytes as f64 / 1_048_576.0) * 100.0).round() / 100.0,
        }))
    }

    /// Head-to-head HNSW vs exact brute-force benchmark across all indexed neurons.
    fn exec_benchmark(&self, queries: usize, top_k: usize) -> Value {
        let q_count = queries.clamp(5, 200);
        let k = top_k.clamp(1, 20);
        let sample_queries = [
            "remove background from my photo and export png",
            "find rust compiler git diff and check status",
            "compose violin melody with piano harmony",
            "scan startup items sha256 malware quarantine",
            "sync drones across lan peer mesh network",
            "proofread spelling grammar email markdown",
            "simulate quantum biology ant colony stigmergy",
            "schedule automated batch workflow pipeline",
            "monitor battery volume window finder disk",
            "extract article summary from browser webpage",
        ];

        let mut hnsw_us_total: u128 = 0;
        let mut brute_us_total: u128 = 0;
        let mut visited_total: usize = 0;
        let mut recall_hits: usize = 0;
        let mut recall_possible: usize = 0;

        for i in 0..q_count {
            let q = sample_queries[i % sample_queries.len()];
            let qv = embed_text(&format!("{q} {i}"));

            let t0 = Instant::now();
            let (h_res, visited) = self.index.search(&qv, k, 128);
            hnsw_us_total += t0.elapsed().as_micros();
            visited_total += visited;

            let t1 = Instant::now();
            let b_res = self.index.search_brute(&qv, k);
            brute_us_total += t1.elapsed().as_micros();

            let b_set: HashSet<usize> = b_res.iter().map(|(idx, _)| *idx).collect();
            let b_cutoff = b_res.last().map(|(_, s)| *s).unwrap_or(0.0);
            for (idx, sim) in &h_res {
                if b_set.contains(idx) || *sim >= b_cutoff - 1e-6 {
                    recall_hits += 1;
                }
            }
            recall_possible += b_res.len();
        }

        let hnsw_avg_us = (hnsw_us_total as f64) / (q_count as f64);
        let brute_avg_us = (brute_us_total as f64) / (q_count as f64);
        let speedup = if hnsw_avg_us > 0.0 {
            brute_avg_us / hnsw_avg_us
        } else {
            1.0
        };
        let recall_pct = if recall_possible > 0 {
            (recall_hits as f64 / recall_possible as f64) * 100.0
        } else {
            100.0
        };

        json!({
            "neurons_total": self.index.len(),
            "hnsw_max_level": self.index.max_level,
            "queries_run": q_count,
            "top_k": k,
            "hnsw_avg_us": (hnsw_avg_us * 10.0).round() / 10.0,
            "brute_avg_us": (brute_avg_us * 10.0).round() / 10.0,
            "speedup_x": (speedup * 100.0).round() / 100.0,
            "avg_nodes_visited": visited_total / q_count,
            "sparsity_pct": if !self.index.is_empty() {
                (((visited_total as f64 / q_count as f64) / self.index.len() as f64) * 10000.0).round() / 100.0
            } else { 0.0 },
            "recall_at_k_pct": (recall_pct * 10.0).round() / 10.0,
            "approx_ram_mb": ((self.index.approx_ram_bytes() as f64 / 1_048_576.0) * 100.0).round() / 100.0,
        })
    }

    fn exec_think(
        &mut self,
        goal: &str,
        top_k: usize,
        waves: usize,
        reinforce: bool,
    ) -> Result<Value, EngineError> {
        let trimmed = goal.trim();
        if trimmed.is_empty() {
            return Err(EngineError::invalid("`goal` must not be empty"));
        }
        if self.index.is_empty() {
            self.rebuild_index();
        }

        let t0 = Instant::now();
        let q_vec = embed_text(trimmed);
        let k = top_k.clamp(1, 12);

        let (raw_hits, nodes_visited, mode) = if self.index.len() > 128 {
            let (hits, vis) = self.index.search(&q_vec, k, 128);
            (hits, vis, "hnsw")
        } else {
            let hits = self.index.search_brute(&q_vec, k);
            (hits, self.index.len(), "exact")
        };

        let wave1: Vec<(String, f32, String)> = raw_hits
            .iter()
            .map(|&(idx, sim)| (self.index.node_id(idx), sim, self.index.node_kind(idx)))
            .collect();

        let mut activations: BTreeMap<String, f32> = BTreeMap::new();
        for (id, score, _) in &wave1 {
            if *score > 0.05 {
                activations.insert(id.clone(), *score);
            }
        }

        let mut spread_events = Vec::new();
        let num_waves = waves.clamp(1, 4);
        for w in 2..=num_waves {
            let snapshot: Vec<(String, f32)> = activations
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            for (src, src_act) in snapshot {
                let prefix = format!("{src}->");
                for (edge_key, weight) in &self.graph.edges {
                    if let Some(dst) = edge_key.strip_prefix(&prefix) {
                        if *weight >= 0.25 {
                            let boost = src_act * (*weight) * 0.45;
                            if boost >= 0.04 {
                                let e = activations.entry(dst.to_string()).or_insert(0.0);
                                *e = (*e + boost).min(1.5);
                                spread_events.push(json!({
                                    "wave": w,
                                    "from": src,
                                    "to": dst,
                                    "synapse_weight": ((*weight as f64) * 100.0).round() / 100.0,
                                    "boost": ((boost as f64) * 1000.0).round() / 1000.0,
                                }));
                            }
                        }
                    }
                }
            }
        }

        let mut coalition: Vec<(String, f32)> = activations.into_iter().collect();
        coalition.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        coalition.truncate(k);

        let memories = recall_engrams(&self.mem_path, trimmed, 3);

        let mut reinforced_edges = Vec::new();
        if reinforce && coalition.len() >= 2 {
            let primary = coalition[0].0.clone();
            let secondary = coalition[1].0.clone();
            if primary != secondary && coalition[0].1 >= 0.12 && coalition[1].1 >= 0.10 {
                let key = format!("{primary}->{secondary}");
                let w = self.graph.edges.entry(key.clone()).or_insert(0.20);
                *w = (*w + 0.12).min(3.0);
                reinforced_edges.push(json!({
                    "edge": key,
                    "new_weight": ((*w as f64) * 100.0).round() / 100.0
                }));
            }
        }
        for (id, _) in coalition.iter().take(3) {
            *self.graph.fire_counts.entry(id.clone()).or_insert(0) += 1;
        }
        self.graph.total_thoughts += 1;
        self.graph.updated_ms = now_ms();
        self.save_graph();

        let elapsed_us = t0.elapsed().as_micros();
        let report = json!({
            "goal": trimmed,
            "search_mode": mode,
            "neurons_indexed": self.index.len(),
            "nodes_visited": nodes_visited,
            "thalamus_latency_us": elapsed_us,
            "wave1_sensory": wave1.iter().map(|(id, sc, kind)| json!({
                "neuron": id,
                "kind": kind,
                "activation": ((*sc as f64) * 1000.0).round() / 1000.0,
            })).collect::<Vec<_>>(),
            "spreading_activation": spread_events,
            "global_workspace_coalition": coalition.iter().map(|(id, sc)| json!({
                "neuron": id,
                "score": ((*sc as f64) * 1000.0).round() / 1000.0,
            })).collect::<Vec<_>>(),
            "recommended_lead": coalition.first().map(|(id, _)| id.as_str()),
            "episodic_memories": memories,
            "hebbian_reinforced": reinforced_edges,
        });
        self.last_thought = Some(report.clone());
        Ok(report)
    }

    fn exec_sleep_prune(&mut self, decay: f32, min_weight: f32) -> Value {
        let d = decay.clamp(0.5, 0.999);
        let floor = min_weight.clamp(0.01, 0.5);
        let before = self.graph.edges.len();
        let mut kept = BTreeMap::new();
        for (k, w) in &self.graph.edges {
            let nw = (*w) * d;
            if nw >= floor {
                kept.insert(k.clone(), nw);
            }
        }
        let pruned = before.saturating_sub(kept.len());
        self.graph.edges = kept;
        self.graph.updated_ms = now_ms();
        self.save_graph();
        json!({
            "synapses_before": before,
            "synapses_after": self.graph.edges.len(),
            "pruned": pruned,
            "decay_factor": d,
            "min_weight": floor,
        })
    }

    fn exec_nl(&mut self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low.contains("brain stats") || low.contains("hive stats") || low == "hive status" {
            self.reload_graph();
            return Ok(self.brain_stats_json());
        }
        if low.contains("habits") || low.contains("learned workflows") || low.starts_with("what follows ") {
            self.reload_graph();
            return Ok(self.habits_json(trimmed));
        }
        if low.starts_with("ingest folder ") || low.starts_with("learn folder ") || low.starts_with("ingest ") {
            let p = trimmed
                .splitn(2, ' ')
                .nth(1)
                .unwrap_or("")
                .trim()
                .strip_prefix("folder ")
                .or_else(|| trimmed.splitn(2, ' ').nth(1).map(str::trim))
                .unwrap_or("")
                .trim();
            return self.exec_ingest_folder(p, 100);
        }
        if low.starts_with("study topic ") || low.starts_with("hive study ") {
            let topic = trimmed[12..].trim().trim_start_matches("topic ").trim();
            return self.exec_study_topic(topic, 15);
        }
        if low.starts_with("what do you know about ")
            || low.starts_with("hive recall ")
            || low.starts_with("recall ")
            || low == "knowledge stats"
        {
            let q = if low == "knowledge stats" {
                ""
            } else if low.starts_with("what do you know about ") {
                trimmed[23..].trim().trim_end_matches('?').trim()
            } else if low.starts_with("hive recall ") {
                trimmed[12..].trim()
            } else {
                trimmed[7..].trim()
            };
            return Ok(self.exec_recall(q, default_top_k()));
        }
        if low.contains("benchmark") {
            return Ok(self.exec_benchmark(default_bench_queries(), default_top_k()));
        }
        if low.contains("grow cortex") || low.contains("grow neurons") || (low.starts_with("grow ") && low.contains("neuron")) {
            let count = trimmed
                .split_whitespace()
                .find_map(parse_neuron_count)
                .unwrap_or(default_grow_count());
            return self.exec_grow_cortex(count);
        }
        if low.contains("reindex") || low.contains("rebuild index") {
            let n = self.rebuild_index();
            return Ok(json!({ "reindexed": true, "neurons_indexed": n }));
        }
        if low.contains("prune") || low.contains("sleep prune") {
            return Ok(self.exec_sleep_prune(default_decay(), default_min_weight()));
        }
        if low.contains("synapses") || low.contains("show wiring") {
            self.reload_graph();
            return Ok(self.synapses_json(default_limit()));
        }
        if low.starts_with("wire ") && low.contains(" to ") {
            if let Some(ti) = low.find(" to ") {
                let from = trimmed[5..ti].trim();
                let to = trimmed[ti + 4..].trim();
                if !from.is_empty() && !to.is_empty() {
                    let key = format!("{from}->{to}");
                    let w = self.graph.edges.entry(key.clone()).or_insert(0.0);
                    *w = (*w + 0.35).min(3.0);
                    let new_w = *w;
                    self.save_graph();
                    return Ok(json!({ "wired": true, "edge": key, "weight": new_w }));
                }
            }
        }

        let goal = trimmed
            .strip_prefix("hive think ")
            .or_else(|| trimmed.strip_prefix("Hive think "))
            .or_else(|| trimmed.strip_prefix("think about "))
            .or_else(|| trimmed.strip_prefix("think "))
            .or_else(|| trimmed.strip_prefix("hive "))
            .unwrap_or(trimmed);

        self.exec_think(goal, default_top_k(), default_waves(), true)
    }

    fn brain_stats_json(&self) -> Value {
        let (core, drones, shards) = self.index.count_by_kind();
        let ram_bytes = self.index.approx_ram_bytes();
        let bpn = if !self.index.is_empty() {
            ram_bytes / self.index.len()
        } else {
            0
        };
        json!({
            "phase": "Phase 3 (Binary Quantized + Flat u32 Arena)",
            "neurons_total": self.index.len(),
            "core_neurons": core,
            "drone_neurons": drones,
            "cortex_shards": shards,
            "embedding_dim": EMBED_DIM,
            "quantization": "1-bit binary ([u64; 4], 32 bytes/neuron)",
            "edge_layout": format!("flat u32 arena (L0_STRIDE={L0_STRIDE})"),
            "bytes_per_neuron": bpn,
            "hnsw_max_level": self.index.max_level,
            "approx_ram_mb": ((ram_bytes as f64 / 1_048_576.0) * 100.0).round() / 100.0,
            "synapses_count": self.graph.edges.len(),
            "total_thoughts": self.graph.total_thoughts,
            "hnsw_file": self.hnsw_path.to_string_lossy(),
            "synapse_file": self.synapse_path.to_string_lossy(),
        })
    }

    fn exec_ingest_folder(&mut self, raw_path: &str, max_files: usize) -> Result<Value, EngineError> {
        let p = expand_tilde(raw_path);
        let (engrams, added) = knowledge::ingest_folder(&p, &self.knowledge_path, max_files)
            .map_err(EngineError::io)?;
        self.wire_engrams(&engrams);
        let total = knowledge::load_engrams(&self.knowledge_path).len();
        Ok(json!({
            "ingested": true,
            "path": p.to_string_lossy(),
            "engrams_extracted": engrams.len(),
            "new_engrams_added": added,
            "total_knowledge_engrams": total,
            "knowledge_file": self.knowledge_path.to_string_lossy(),
            "summary": format!("Ingested {} new knowledge engram(s) from {} ({} total in brain)", added, p.display(), total),
        }))
    }

    fn exec_study_topic(&mut self, topic: &str, limit: usize) -> Result<Value, EngineError> {
        if topic.trim().is_empty() {
            return Err(EngineError::invalid("topic must not be empty"));
        }
        let (engrams, added) = knowledge::study_wikipedia_topic(topic, limit, &self.knowledge_path)
            .map_err(EngineError::io)?;
        self.wire_engrams(&engrams);
        let total = knowledge::load_engrams(&self.knowledge_path).len();
        let sample_titles: Vec<String> = engrams.iter().take(6).map(|e| e.title.clone()).collect();
        Ok(json!({
            "studied": true,
            "topic": topic,
            "articles_fetched": engrams.len(),
            "new_engrams_added": added,
            "total_knowledge_engrams": total,
            "sample_titles": sample_titles,
            "summary": format!("Studied '{}' -> learned {} new engram(s) ({} total in brain)", topic, added, total),
        }))
    }

    fn wire_engrams(&mut self, engrams: &[knowledge::Engram]) {
        self.reload_graph();
        for e in engrams {
            let corpus = format!("{} {} {}", e.title, e.topic, e.fact);
            self.index.insert(
                e.id.clone(),
                "knowledge".to_string(),
                e.topic.clone(),
                &embed_text(&corpus),
            );
        }
        for win in engrams.windows(2) {
            let key = format!("{}->{}", win[0].id, win[1].id);
            let w = self.graph.edges.entry(key).or_insert(0.25);
            *w = (*w + 0.10).min(3.0);
        }
        self.graph.updated_ms = now_ms();
        self.save_graph();
    }

    fn exec_recall(&self, query: &str, top_k: usize) -> Value {
        let total = knowledge::load_engrams(&self.knowledge_path).len();
        if query.trim().is_empty() {
            return json!({
                "total_knowledge_engrams": total,
                "knowledge_file": self.knowledge_path.to_string_lossy(),
                "summary": format!("Brain holds {} offline knowledge engram(s)", total),
            });
        }
        let hits = knowledge::recall_knowledge(&self.knowledge_path, query, top_k);
        let summary = if hits.is_empty() {
            format!("No offline engrams found for '{query}' yet (try `study topic {query}` or `ingest folder <path>`).")
        } else {
            hits.iter()
                .take(3)
                .map(|(_, e)| format!("• {}: {}", e.title, e.fact))
                .collect::<Vec<_>>()
                .join("\n")
        };
        json!({
            "query": query,
            "offline": true,
            "total_knowledge_engrams": total,
            "matches": hits.into_iter().map(|(score, e)| json!({
                "score": ((score as f64) * 100.0).round() / 100.0,
                "title": e.title,
                "topic": e.topic,
                "fact": e.fact,
                "source": e.source,
            })).collect::<Vec<_>>(),
            "corrected": summary,
            "summary": summary,
        })
    }

    fn habits_json(&self, raw: &str) -> Value {
        let low = raw.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("what follows ") {
            let target = rest.trim().trim_end_matches('?').trim();
            let prefix = format!("{target}->");
            let mut next: Vec<(String, f32)> = self
                .graph
                .edges
                .iter()
                .filter_map(|(k, &w)| k.strip_prefix(&prefix).map(|to| (to.to_string(), w)))
                .collect();
            next.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            return json!({
                "from": target,
                "predicted_next": next.into_iter().take(8).map(|(to, w)| json!({
                    "specialist": to,
                    "weight": ((w as f64) * 100.0).round() / 100.0,
                })).collect::<Vec<_>>(),
            });
        }

        let mut top_fired: Vec<(&String, &u64)> = self.graph.fire_counts.iter().collect();
        top_fired.sort_by(|a, b| b.1.cmp(a.1));
        top_fired.truncate(10);

        let mut top_edges: Vec<(&String, &f32)> = self.graph.edges.iter().collect();
        top_edges.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
        top_edges.truncate(12);

        json!({
            "total_thoughts": self.graph.total_thoughts,
            "most_active_specialists": top_fired.into_iter().map(|(k, c)| json!({
                "specialist": k,
                "fires": c,
            })).collect::<Vec<_>>(),
            "strongest_pathways": top_edges.into_iter().map(|(k, w)| json!({
                "pathway": k,
                "weight": ((*w as f64) * 100.0).round() / 100.0,
            })).collect::<Vec<_>>(),
        })
    }

    fn synapses_json(&self, limit: usize) -> Value {
        let mut list: Vec<(&String, &f32)> = self.graph.edges.iter().collect();
        list.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
        list.truncate(limit);
        json!({
            "total_synapses": self.graph.edges.len(),
            "strongest": list.into_iter().map(|(k, w)| json!({
                "edge": k,
                "weight": ((*w as f64) * 100.0).round() / 100.0,
            })).collect::<Vec<_>>(),
        })
    }
}

pub fn embed_text(text: &str) -> [f32; EMBED_DIM] {
    let mut v = [0.0f32; EMBED_DIM];
    let low = text.to_ascii_lowercase();
    for tok in low.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        if tok.len() < 2 {
            continue;
        }
        let h = fnv1a(tok.as_bytes());
        let idx = (h as usize) % EMBED_DIM;
        let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
        v[idx] += 2.0 * sign;

        let bytes = tok.as_bytes();
        if bytes.len() >= 3 {
            for win in bytes.windows(3) {
                let th = fnv1a(win);
                let tidx = (th as usize) % EMBED_DIM;
                let tsign = if (th >> 63) == 0 { 1.0 } else { -1.0 };
                v[tidx] += 0.65 * tsign;
            }
        }
    }
    let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for x in &mut v {
            *x /= norm;
        }
    }
    v
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn cosine(a: &[f32; EMBED_DIM], b: &[f32; EMBED_DIM]) -> f32 {
    let mut dot = 0.0f32;
    for i in 0..EMBED_DIM {
        dot += a[i] * b[i];
    }
    dot.max(0.0)
}

fn recall_engrams(mem_path: &Path, goal: &str, limit: usize) -> Vec<Value> {
    let Ok(raw) = fs::read_to_string(mem_path) else {
        return Vec::new();
    };
    let q_vec = embed_text(goal);
    let mut scored: Vec<(f32, Value)> = Vec::new();
    for line in raw.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let key = v.get("key").and_then(Value::as_str).unwrap_or("");
        let val_s = v.get("value").map(|x| x.to_string()).unwrap_or_default();
        let sim = cosine(&q_vec, &embed_text(&format!("{key} {val_s}")));
        if sim > 0.15 {
            scored.push((
                sim,
                json!({
                    "key": key,
                    "similarity": ((sim as f64) * 1000.0).round() / 1000.0,
                    "source": v.get("source").cloned().unwrap_or(Value::Null),
                }),
            ));
        }
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(limit).map(|(_, v)| v).collect()
}

fn load_graph(path: &Path) -> SynapticGraph {
    fs::read_to_string(path)
        .ok()
        .and_then(|r| serde_json::from_str::<SynapticGraph>(&r).ok())
        .unwrap_or_default()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn parse_neuron_count(tok: &str) -> Option<usize> {
    let clean = tok.trim().replace(',', "").to_ascii_lowercase();
    if let Some(num) = clean.strip_suffix('m') {
        let v: f64 = num.parse().ok()?;
        return Some((v * 1_000_000.0).round() as usize);
    }
    if let Some(num) = clean.strip_suffix('k') {
        let v: f64 = num.parse().ok()?;
        return Some((v * 1_000.0).round() as usize);
    }
    clean.parse::<usize>().ok()
}

impl AiEngine for HiveEngine {
    type Scene = HiveScene;
    type Command = HiveCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-hive",
            env!("CARGO_PKG_VERSION"),
            "hive",
            "Pinhead Brain (Phase 2): 10K+ Neuron int8 HNSW Vector Thalamus, Hebbian Synapses & Global Workspace",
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
        match command {
            HiveCmd::Info => Ok(self.brain_stats_json()),
            HiveCmd::BrainStats => Ok(self.brain_stats_json()),
            HiveCmd::Synapses { limit } => Ok(self.synapses_json(limit)),
            HiveCmd::Reindex => {
                let n = self.rebuild_index();
                Ok(json!({ "reindexed": true, "neurons_indexed": n }))
            }
            HiveCmd::GrowCortex { count } => self.exec_grow_cortex(count),
            HiveCmd::Benchmark { queries, top_k } => Ok(self.exec_benchmark(queries, top_k)),
            HiveCmd::Think {
                goal,
                top_k,
                waves,
                reinforce,
            } => self.exec_think(&goal, top_k, waves, reinforce),
            HiveCmd::Wire { from, to, delta } => {
                let key = format!("{}->{}", from.trim(), to.trim());
                let w = self.graph.edges.entry(key.clone()).or_insert(0.0);
                *w = (*w + delta).clamp(0.0, 3.0);
                let new_w = *w;
                self.save_graph();
                Ok(json!({ "wired": true, "edge": key, "weight": new_w }))
            }
            HiveCmd::SleepPrune { decay, min_weight } => Ok(self.exec_sleep_prune(decay, min_weight)),
            HiveCmd::IngestFolder { path, max_files } => self.exec_ingest_folder(&path, max_files),
            HiveCmd::StudyTopic { topic, limit } => self.exec_study_topic(&topic, limit),
            HiveCmd::Recall { query, top_k } => Ok(self.exec_recall(&query, top_k)),
            HiveCmd::Nl { text } => self.exec_nl(&text),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "hive".to_string(),
            summary: self.brain_stats_json(),
            nodes: vec![NodeReport {
                id: "hive".to_string(),
                kind: "brain".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({
                    "neurons": self.index.len(),
                    "synapses": self.graph.edges.len(),
                    "thoughts": self.graph.total_thoughts,
                }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_vec_pretty(&self.graph)
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len(), "synapses": self.graph.edges.len() }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let tmp = std::env::temp_dir().join("aiep_hive_test_conf2");
        let _ = fs::remove_dir_all(&tmp);
        let mut eng = HiveEngine::with_paths(
            tmp.join("none.json"),
            tmp.join("reg"),
            tmp.join("mem.jsonl"),
            tmp.join("syn.json"),
        );
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-hive must conform to AIEP v0.2");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hnsw_persists_and_achieves_high_recall_on_500_neurons() {
        let tmp = std::env::temp_dir().join("aiep_hive_test_hnsw");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let hnsw_file = tmp.join("thalamus.hnsw.bin");
        let mut hive = HiveEngine::with_all_paths(
            tmp.join("none.json"),
            tmp.join("reg"),
            tmp.join("mem.jsonl"),
            tmp.join("syn.json"),
            hnsw_file.clone(),
        );
        let g = hive.exec_grow_cortex(500).unwrap();
        assert_eq!(g["neurons_total"], 500);
        assert!(hnsw_file.is_file());

        // Reload from binary disk file and benchmark recall
        let reloaded = HiveEngine::with_all_paths(
            tmp.join("none.json"),
            tmp.join("reg"),
            tmp.join("mem.jsonl"),
            tmp.join("syn.json"),
            hnsw_file,
        );
        assert_eq!(reloaded.index.len(), 500);
        let bench = reloaded.exec_benchmark(10, 5);
        assert!(bench["recall_at_k_pct"].as_f64().unwrap() >= 80.0);
        let _ = fs::remove_dir_all(&tmp);
    }
}
