use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

pub const EMBED_DIM: usize = 256;
const MAGIC_V2: &[u8; 8] = b"HNSW0002";
const MAGIC_V3: &[u8; 8] = b"HNSW0003";

/// Compact int8-quantized 256-dim vector (256 bytes + 4-byte scale = 260 bytes/neuron).
#[derive(Clone, Debug)]
pub struct QVec {
    pub q: [i8; EMBED_DIM],
    pub scale: f32,
}

impl QVec {
    pub fn quantize(v: &[f32; EMBED_DIM]) -> Self {
        let mut max_abs = 0.0f32;
        for &x in v {
            let a = x.abs();
            if a > max_abs {
                max_abs = a;
            }
        }
        if max_abs < 1e-8 {
            return Self {
                q: [0; EMBED_DIM],
                scale: 1.0,
            };
        }
        let inv = 127.0 / max_abs;
        let mut q = [0i8; EMBED_DIM];
        for i in 0..EMBED_DIM {
            q[i] = (v[i] * inv).round().clamp(-127.0, 127.0) as i8;
        }
        Self {
            q,
            scale: max_abs / 127.0,
        }
    }

    #[inline]
    pub fn cosine_q(&self, other: &QVec) -> f32 {
        let mut acc: i32 = 0;
        for i in 0..EMBED_DIM {
            acc += (self.q[i] as i32) * (other.q[i] as i32);
        }
        ((acc as f32) * self.scale * other.scale).max(0.0)
    }

    #[inline]
    pub fn cosine_f32(&self, query: &[f32; EMBED_DIM]) -> f32 {
        let mut acc = 0.0f32;
        for i in 0..EMBED_DIM {
            acc += (self.q[i] as f32) * query[i];
        }
        (acc * self.scale).max(0.0)
    }
}

/// Compact HNSW node using 4-byte `u32` neighbor indices (supports up to 4.29B neurons
/// while cutting graph edge RAM in half on 64-bit CPUs!).
#[derive(Clone, Debug)]
pub struct HnswNode {
    pub id: String,
    pub kind: String,
    pub domain: String,
    pub vec: QVec,
    pub layers: Vec<Vec<u32>>,
}

#[derive(Clone, Copy, Debug)]
struct Cand {
    idx: u32,
    sim: f32,
}

impl PartialEq for Cand {
    fn eq(&self, other: &Self) -> bool {
        self.idx == other.idx
    }
}
impl Eq for Cand {}

impl Ord for Cand {
    fn cmp(&self, other: &Self) -> Ordering {
        self.sim
            .partial_cmp(&other.sim)
            .unwrap_or(Ordering::Equal)
            .then_with(|| self.idx.cmp(&other.idx))
    }
}
impl PartialOrd for Cand {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy, Debug)]
struct MinCand(Cand);
impl PartialEq for MinCand {
    fn eq(&self, other: &Self) -> bool {
        self.0.idx == other.0.idx
    }
}
impl Eq for MinCand {}
impl Ord for MinCand {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.cmp(&self.0)
    }
}
impl PartialOrd for MinCand {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Pure-Rust Hierarchical Navigable Small World (HNSW) vector index for 10K–1M+ micro-neurons.
pub struct HnswIndex {
    pub nodes: Vec<HnswNode>,
    pub entry_point: Option<u32>,
    pub max_level: usize,
    pub m: usize,
    pub m_max0: usize,
    pub ef_construction: usize,
    rng: u64,
    /// Reusable generation-stamped visited array for zero-allocation HNSW insertion!
    visited_marks: Vec<u32>,
    visit_gen: u32,
}

impl Default for HnswIndex {
    fn default() -> Self {
        Self::new(12, 48)
    }
}

impl HnswIndex {
    pub fn new(m: usize, ef_construction: usize) -> Self {
        let m = m.max(4);
        Self {
            nodes: Vec::new(),
            entry_point: None,
            max_level: 0,
            m,
            m_max0: m * 2,
            ef_construction: ef_construction.max(m * 2),
            rng: 0x9E37_79B9_7F4A_7C15,
            visited_marks: Vec::new(),
            visit_gen: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn reserve_additional(&mut self, additional: usize) {
        self.nodes.reserve(additional);
        self.visited_marks.reserve(additional);
    }

    pub fn approx_ram_bytes(&self) -> usize {
        let mut total = 0usize;
        for n in &self.nodes {
            total += EMBED_DIM + 4 + n.id.len() + n.kind.len() + n.domain.len();
            for l in &n.layers {
                total += l.len() * std::mem::size_of::<u32>();
            }
        }
        total
    }

    fn next_f64(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
        ((v as f64) + 1.0) / ((1u64 << 53) as f64 + 1.0)
    }

    fn random_level(&mut self) -> usize {
        let ml = 1.0 / (self.m as f64).ln();
        let r = self.next_f64();
        ((-r.ln()) * ml).floor() as usize
    }

    #[inline]
    fn next_visit_gen(&mut self) -> u32 {
        if self.visited_marks.len() < self.nodes.len() {
            self.visited_marks.resize(self.nodes.len(), 0);
        }
        self.visit_gen = self.visit_gen.wrapping_add(1);
        if self.visit_gen == 0 {
            self.visited_marks.fill(0);
            self.visit_gen = 1;
        }
        self.visit_gen
    }

    pub fn insert(&mut self, id: String, kind: String, domain: String, raw_vec: &[f32; EMBED_DIM]) -> usize {
        let qv = QVec::quantize(raw_vec);
        let level = self.random_level().min(8);
        let new_idx = self.nodes.len() as u32;
        self.nodes.push(HnswNode {
            id,
            kind,
            domain,
            vec: qv.clone(),
            layers: vec![Vec::new(); level + 1],
        });
        self.visited_marks.push(0);

        let Some(mut curr_ep) = self.entry_point else {
            self.entry_point = Some(new_idx);
            self.max_level = level;
            return new_idx as usize;
        };

        let mut curr_sim = self.nodes[curr_ep as usize].vec.cosine_q(&qv);

        // Greedy descent on upper layers above `level`
        if self.max_level > level {
            for lc in (level + 1..=self.max_level).rev() {
                loop {
                    let mut improved = false;
                    let n_nb = self.nodes[curr_ep as usize].layers[lc].len();
                    for i in 0..n_nb {
                        let nb = self.nodes[curr_ep as usize].layers[lc][i];
                        let s = self.nodes[nb as usize].vec.cosine_q(&qv);
                        if s > curr_sim {
                            curr_sim = s;
                            curr_ep = nb;
                            improved = true;
                        }
                    }
                    if !improved {
                        break;
                    }
                }
            }
        }

        // Insert & link on layers min(level, max_level) down to 0
        let top = level.min(self.max_level);
        for lc in (0..=top).rev() {
            let candidates = self.search_layer_q(&qv, curr_ep, self.ef_construction, lc);
            let m_lim = if lc == 0 { self.m_max0 } else { self.m };
            let chosen: Vec<u32> = candidates
                .iter()
                .filter(|c| c.idx != new_idx)
                .take(m_lim)
                .map(|c| c.idx)
                .collect();

            if let Some(best) = candidates.first() {
                curr_ep = best.idx;
            }

            self.nodes[new_idx as usize].layers[lc] = chosen.clone();
            for &nb in &chosen {
                let nbi = nb as usize;
                if lc < self.nodes[nbi].layers.len() {
                    if !self.nodes[nbi].layers[lc].contains(&new_idx) {
                        self.nodes[nbi].layers[lc].push(new_idx);
                    }
                    if self.nodes[nbi].layers[lc].len() > m_lim {
                        let nb_vec = self.nodes[nbi].vec.clone();
                        let mut scored: Vec<(u32, f32)> = self.nodes[nbi].layers[lc]
                            .iter()
                            .map(|&x| (x, self.nodes[x as usize].vec.cosine_q(&nb_vec)))
                            .collect();
                        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
                        scored.truncate(m_lim);
                        self.nodes[nbi].layers[lc] = scored.into_iter().map(|(x, _)| x).collect();
                    }
                }
            }
        }

        if level > self.max_level {
            self.max_level = level;
            self.entry_point = Some(new_idx);
        }
        new_idx as usize
    }

    fn search_layer_q(&mut self, query: &QVec, ep: u32, ef: usize, level: usize) -> Vec<Cand> {
        let gen = self.next_visit_gen();
        let mut candidates: BinaryHeap<Cand> = BinaryHeap::with_capacity(ef);
        let mut results: BinaryHeap<MinCand> = BinaryHeap::with_capacity(ef + 1);

        let ep_sim = self.nodes[ep as usize].vec.cosine_q(query);
        let ep_c = Cand { idx: ep, sim: ep_sim };
        self.visited_marks[ep as usize] = gen;
        candidates.push(ep_c);
        results.push(MinCand(ep_c));

        while let Some(c) = candidates.pop() {
            let worst_sim = results.peek().map(|w| w.0.sim).unwrap_or(-1.0);
            if c.sim < worst_sim && results.len() >= ef {
                break;
            }
            let ci = c.idx as usize;
            if level >= self.nodes[ci].layers.len() {
                continue;
            }
            let n_nb = self.nodes[ci].layers[level].len();
            for i in 0..n_nb {
                let nb = self.nodes[ci].layers[level][i];
                let nbi = nb as usize;
                if self.visited_marks[nbi] == gen {
                    continue;
                }
                self.visited_marks[nbi] = gen;
                let s = self.nodes[nbi].vec.cosine_q(query);
                let worst = results.peek().map(|w| w.0.sim).unwrap_or(-1.0);
                if results.len() < ef || s > worst {
                    let nc = Cand { idx: nb, sim: s };
                    candidates.push(nc);
                    results.push(MinCand(nc));
                    if results.len() > ef {
                        results.pop();
                    }
                }
            }
        }

        let mut out: Vec<Cand> = results.into_iter().map(|m| m.0).collect();
        out.sort_by(|a, b| b.sim.partial_cmp(&a.sim).unwrap_or(Ordering::Equal));
        out
    }

    /// Sub-millisecond HNSW search returning `(results, nodes_visited)`.
    pub fn search(&self, query: &[f32; EMBED_DIM], top_k: usize, ef_search: usize) -> (Vec<(usize, f32)>, usize) {
        let Some(mut curr_ep) = self.entry_point else {
            return (Vec::new(), 0);
        };
        let ef = ef_search.max(top_k);
        let mut visited_count = 1usize;
        let mut curr_sim = self.nodes[curr_ep as usize].vec.cosine_f32(query);

        for lc in (1..=self.max_level).rev() {
            loop {
                let mut improved = false;
                let epi = curr_ep as usize;
                if lc < self.nodes[epi].layers.len() {
                    for &nb in &self.nodes[epi].layers[lc] {
                        visited_count += 1;
                        let s = self.nodes[nb as usize].vec.cosine_f32(query);
                        if s > curr_sim {
                            curr_sim = s;
                            curr_ep = nb;
                            improved = true;
                        }
                    }
                }
                if !improved {
                    break;
                }
            }
        }

        let mut visited = HashSet::with_capacity(ef * 2);
        let mut candidates: BinaryHeap<Cand> = BinaryHeap::new();
        let mut results: BinaryHeap<MinCand> = BinaryHeap::new();

        let ep_c = Cand { idx: curr_ep, sim: curr_sim };
        visited.insert(curr_ep);
        candidates.push(ep_c);
        results.push(MinCand(ep_c));

        // Seed layer-0 beam with strided cortical landmarks to prevent zero-similarity local traps.
        let n_nodes = self.nodes.len();
        let stride = (n_nodes / 24).max(1);
        let mut seed = 0usize;
        while seed < n_nodes {
            let s_u32 = seed as u32;
            if visited.insert(s_u32) {
                visited_count += 1;
                let s = self.nodes[seed].vec.cosine_f32(query);
                let sc = Cand { idx: s_u32, sim: s };
                candidates.push(sc);
                results.push(MinCand(sc));
                if results.len() > ef {
                    results.pop();
                }
            }
            seed += stride;
        }

        while let Some(c) = candidates.pop() {
            let worst_sim = results.peek().map(|w| w.0.sim).unwrap_or(-1.0);
            if c.sim < worst_sim && results.len() >= ef {
                break;
            }
            for &nb in &self.nodes[c.idx as usize].layers[0] {
                if !visited.insert(nb) {
                    continue;
                }
                visited_count += 1;
                let s = self.nodes[nb as usize].vec.cosine_f32(query);
                let worst = results.peek().map(|w| w.0.sim).unwrap_or(-1.0);
                if results.len() < ef || s > worst {
                    let nc = Cand { idx: nb, sim: s };
                    candidates.push(nc);
                    results.push(MinCand(nc));
                    if results.len() > ef {
                        results.pop();
                    }
                }
            }
        }

        let mut out: Vec<(usize, f32)> = results
            .into_iter()
            .map(|m| (m.0.idx as usize, m.0.sim))
            .collect();
        out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
        out.truncate(top_k);
        (out, visited_count)
    }

    pub fn search_brute(&self, query: &[f32; EMBED_DIM], top_k: usize) -> Vec<(usize, f32)> {
        let mut scored: Vec<(usize, f32)> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (i, n.vec.cosine_f32(query)))
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
        scored.truncate(top_k);
        scored
    }

    pub fn save(&self, path: &Path) -> Result<usize, String> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
        let mut w = BufWriter::new(file);
        w.write_all(MAGIC_V3).map_err(|e| e.to_string())?;
        write_u32(&mut w, self.nodes.len() as u32)?;
        write_u32(&mut w, self.entry_point.unwrap_or(u32::MAX))?;
        write_u32(&mut w, self.max_level as u32)?;
        write_u32(&mut w, self.m as u32)?;
        write_u32(&mut w, self.ef_construction as u32)?;

        for n in &self.nodes {
            write_str(&mut w, &n.id)?;
            write_str(&mut w, &n.kind)?;
            write_str(&mut w, &n.domain)?;
            w.write_all(&n.vec.scale.to_le_bytes()).map_err(|e| e.to_string())?;
            let raw_q: [u8; EMBED_DIM] = unsafe { std::mem::transmute(n.vec.q) };
            w.write_all(&raw_q).map_err(|e| e.to_string())?;
            write_u32(&mut w, n.layers.len() as u32)?;
            for layer in &n.layers {
                write_u32(&mut w, layer.len() as u32)?;
                for &nb in layer {
                    write_u32(&mut w, nb)?;
                }
            }
        }
        w.flush().map_err(|e| e.to_string())?;
        Ok(fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0))
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        let mut r = BufReader::new(file);
        let mut magic = [0u8; 8];
        r.read_exact(&mut magic).map_err(|e| e.to_string())?;
        if &magic != MAGIC_V3 && &magic != MAGIC_V2 {
            return Err("invalid HNSW magic header".to_string());
        }
        let count = read_u32(&mut r)? as usize;
        let ep_raw = read_u32(&mut r)?;
        let entry_point = if ep_raw == u32::MAX { None } else { Some(ep_raw) };
        let max_level = read_u32(&mut r)? as usize;
        let m = read_u32(&mut r)? as usize;
        let ef_construction = read_u32(&mut r)? as usize;

        let mut nodes = Vec::with_capacity(count);
        for _ in 0..count {
            let id = read_str(&mut r)?;
            let kind = read_str(&mut r)?;
            let domain = read_str(&mut r)?;
            let mut sb = [0u8; 4];
            r.read_exact(&mut sb).map_err(|e| e.to_string())?;
            let scale = f32::from_le_bytes(sb);
            let mut raw_q = [0u8; EMBED_DIM];
            r.read_exact(&mut raw_q).map_err(|e| e.to_string())?;
            let q: [i8; EMBED_DIM] = unsafe { std::mem::transmute(raw_q) };
            let n_layers = read_u32(&mut r)? as usize;
            let mut layers = Vec::with_capacity(n_layers);
            for _ in 0..n_layers {
                let n_nb = read_u32(&mut r)? as usize;
                let mut layer = Vec::with_capacity(n_nb);
                for _ in 0..n_nb {
                    layer.push(read_u32(&mut r)?);
                }
                layers.push(layer);
            }
            nodes.push(HnswNode {
                id,
                kind,
                domain,
                vec: QVec { q, scale },
                layers,
            });
        }

        let visited_marks = vec![0u32; nodes.len()];
        Ok(Self {
            nodes,
            entry_point,
            max_level,
            m,
            m_max0: m * 2,
            ef_construction,
            rng: 0x9E37_79B9_7F4A_7C15,
            visited_marks,
            visit_gen: 0,
        })
    }
}

fn write_u32(w: &mut impl Write, v: u32) -> Result<(), String> {
    w.write_all(&v.to_le_bytes()).map_err(|e| e.to_string())
}

fn read_u32(r: &mut impl Read) -> Result<u32, String> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(u32::from_le_bytes(b))
}

fn write_str(w: &mut impl Write, s: &str) -> Result<(), String> {
    let bytes = s.as_bytes();
    write_u32(w, bytes.len() as u32)?;
    w.write_all(bytes).map_err(|e| e.to_string())
}

fn read_str(r: &mut impl Read) -> Result<String, String> {
    let len = read_u32(r)? as usize;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).map_err(|e| e.to_string())?;
    String::from_utf8(buf).map_err(|e| e.to_string())
}
