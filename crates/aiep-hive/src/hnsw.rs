use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

pub const EMBED_DIM: usize = 256;
pub const L0_STRIDE: usize = 12;
pub const EMPTY_SLOT: u32 = u32::MAX;
const MAGIC_V4: &[u8; 8] = b"HNSW0004";

pub const KIND_CORE: u8 = 0;
pub const KIND_DRONE: u8 = 1;
pub const KIND_SHARD: u8 = 2;

/// 256-bit Binary Quantized vector (`[u64; 4]` = 32 bytes/neuron, 8.1x smaller than int8).
/// Similarity uses 4-instruction CPU `XOR + popcount` Hamming distance (~4 ns/comparison).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BinVec(pub [u64; 4]);

impl BinVec {
    #[inline]
    pub fn quantize(v: &[f32; EMBED_DIM]) -> Self {
        let mut words = [0u64; 4];
        for w in 0..4 {
            let mut bits = 0u64;
            let base = w * 64;
            for b in 0..64 {
                if v[base + b] > 0.0 {
                    bits |= 1u64 << b;
                }
            }
            words[w] = bits;
        }
        Self(words)
    }

    #[inline]
    pub fn similarity(&self, other: &BinVec) -> f32 {
        let diff = (self.0[0] ^ other.0[0]).count_ones()
            + (self.0[1] ^ other.0[1]).count_ones()
            + (self.0[2] ^ other.0[2]).count_ones()
            + (self.0[3] ^ other.0[3]).count_ones();
        (256 - diff) as f32 * (1.0 / 256.0)
    }

    #[inline]
    pub fn to_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for i in 0..4 {
            out[i * 8..(i + 1) * 8].copy_from_slice(&self.0[i].to_le_bytes());
        }
        out
    }

    #[inline]
    pub fn from_bytes(b: &[u8; 32]) -> Self {
        let mut words = [0u64; 4];
        for i in 0..4 {
            words[i] = u64::from_le_bytes(b[i * 8..(i + 1) * 8].try_into().unwrap());
        }
        Self(words)
    }
}

/// Compact 4-byte per-neuron metadata tag:
/// - top 2 bits: `kind` (`KIND_CORE`, `KIND_DRONE`, `KIND_SHARD`)
/// - lower 30 bits: `domain_idx` (index into `HnswIndex::domains`)
#[derive(Clone, Copy, Debug, Default)]
pub struct NeuronMeta(pub u32);

impl NeuronMeta {
    #[inline]
    pub fn pack(kind: u8, domain_idx: u32) -> Self {
        Self(((kind as u32 & 0x3) << 30) | (domain_idx & 0x3FFF_FFFF))
    }

    #[inline]
    pub fn kind(self) -> u8 {
        ((self.0 >> 30) & 0x3) as u8
    }

    #[inline]
    pub fn domain_idx(self) -> usize {
        (self.0 & 0x3FFF_FFFF) as usize
    }
}

/// Full string metadata stored ONLY for real named specialists & drones (~65 entries),
/// keeping millions of cortex shards at 0 heap String bytes!
#[derive(Clone, Debug)]
pub struct NamedNeuron {
    pub id: String,
    pub kind: String,
    pub domain: String,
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

/// Phase 3 Pinhead Brain: Binary-Quantized (`32 B/vec`) + Flat `u32` Arena HNSW (`~84 B/neuron`).
/// Fits 10,000,000 neurons in ~840 MB RAM and 1,000,000,000 neurons in ~84 GB RAM.
pub struct HnswIndex {
    pub vecs: Vec<BinVec>,
    pub meta: Vec<NeuronMeta>,
    /// Contiguous flat Layer-0 adjacency table (`vecs.len() * L0_STRIDE`, `EMPTY_SLOT` = unused).
    pub layer0: Vec<u32>,
    /// Sparse upper layers (`level >= 1`) — only ~8% of neurons have upper layers.
    pub upper: HashMap<u32, Vec<Vec<u32>>>,
    /// Domain string intern table (only ~15 unique domains across 10M+ neurons).
    pub domains: Vec<String>,
    /// Explicit names for real core specialists & hatched drones (~65 entries).
    pub named: HashMap<u32, NamedNeuron>,
    pub entry_point: Option<u32>,
    pub max_level: usize,
    pub m: usize,
    pub m_max0: usize,
    pub ef_construction: usize,
    rng: u64,
    visited_marks: Vec<u32>,
    visit_gen: u32,
}

impl Default for HnswIndex {
    fn default() -> Self {
        Self::new(8, 32)
    }
}

impl HnswIndex {
    pub fn new(m: usize, ef_construction: usize) -> Self {
        let m = m.clamp(4, L0_STRIDE);
        Self {
            vecs: Vec::new(),
            meta: Vec::new(),
            layer0: Vec::new(),
            upper: HashMap::new(),
            domains: Vec::new(),
            named: HashMap::new(),
            entry_point: None,
            max_level: 0,
            m,
            m_max0: L0_STRIDE,
            ef_construction: ef_construction.max(m * 2),
            rng: 0x9E37_79B9_7F4A_7C15,
            visited_marks: Vec::new(),
            visit_gen: 0,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.vecs.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.vecs.is_empty()
    }

    pub fn reserve_additional(&mut self, additional: usize) {
        self.vecs.reserve(additional);
        self.meta.reserve(additional);
        self.layer0.reserve(additional * L0_STRIDE);
        self.visited_marks.reserve(additional);
    }

    pub fn count_by_kind(&self) -> (usize, usize, usize) {
        let mut core = 0usize;
        let mut drones = 0usize;
        let mut shards = 0usize;
        for &m in &self.meta {
            match m.kind() {
                KIND_CORE => core += 1,
                KIND_DRONE => drones += 1,
                _ => shards += 1,
            }
        }
        (core, drones, shards)
    }

    pub fn node_id(&self, idx: usize) -> String {
        if let Some(n) = self.named.get(&(idx as u32)) {
            return n.id.clone();
        }
        let dom = self.node_domain(idx);
        format!("cortex/{dom}/shard_{idx:07}")
    }

    pub fn node_kind(&self, idx: usize) -> String {
        if let Some(n) = self.named.get(&(idx as u32)) {
            return n.kind.clone();
        }
        match self.meta[idx].kind() {
            KIND_CORE => "core".to_string(),
            KIND_DRONE => "drone".to_string(),
            _ => "cortex_shard".to_string(),
        }
    }

    pub fn node_domain(&self, idx: usize) -> &str {
        self.domains
            .get(self.meta[idx].domain_idx())
            .map(String::as_str)
            .unwrap_or("general")
    }

    pub fn approx_ram_bytes(&self) -> usize {
        let vec_bytes = self.vecs.len() * std::mem::size_of::<BinVec>();
        let meta_bytes = self.meta.len() * std::mem::size_of::<NeuronMeta>();
        let l0_bytes = self.layer0.len() * std::mem::size_of::<u32>();
        let upper_bytes: usize = self
            .upper
            .values()
            .map(|layers| {
                32 + layers
                    .iter()
                    .map(|l| 24 + l.len() * std::mem::size_of::<u32>())
                    .sum::<usize>()
            })
            .sum();
        let named_bytes: usize = self
            .named
            .values()
            .map(|n| 64 + n.id.len() + n.kind.len() + n.domain.len())
            .sum();
        vec_bytes + meta_bytes + l0_bytes + upper_bytes + named_bytes
    }

    fn intern_domain(&mut self, domain: &str) -> u32 {
        if let Some(pos) = self.domains.iter().position(|d| d == domain) {
            return pos as u32;
        }
        let idx = self.domains.len() as u32;
        self.domains.push(domain.to_string());
        idx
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
        // Use m=12 for level distribution so only ~8% of nodes allocate upper layers
        let ml = 1.0 / (12.0f64).ln();
        let r = self.next_f64();
        ((-r.ln()) * ml).floor() as usize
    }

    #[inline]
    fn next_visit_gen(&mut self) -> u32 {
        if self.visited_marks.len() < self.vecs.len() {
            self.visited_marks.resize(self.vecs.len(), 0);
        }
        self.visit_gen = self.visit_gen.wrapping_add(1);
        if self.visit_gen == 0 {
            self.visited_marks.fill(0);
            self.visit_gen = 1;
        }
        self.visit_gen
    }

    #[inline]
    fn l0_slice(&self, idx: usize) -> &[u32] {
        let start = idx * L0_STRIDE;
        &self.layer0[start..start + L0_STRIDE]
    }

    #[inline]
    fn set_l0(&mut self, idx: usize, neighbors: &[u32]) {
        let start = idx * L0_STRIDE;
        let slot = &mut self.layer0[start..start + L0_STRIDE];
        let take = neighbors.len().min(L0_STRIDE);
        slot[..take].copy_from_slice(&neighbors[..take]);
        for s in &mut slot[take..] {
            *s = EMPTY_SLOT;
        }
    }

    fn add_l0_neighbor(&mut self, idx: usize, new_nb: u32) {
        let start = idx * L0_STRIDE;
        for i in 0..L0_STRIDE {
            let cur = self.layer0[start + i];
            if cur == new_nb {
                return;
            }
            if cur == EMPTY_SLOT {
                self.layer0[start + i] = new_nb;
                return;
            }
        }
        // Full: replace the weakest neighbor if `new_nb` is closer
        let v = self.vecs[idx];
        let new_sim = self.vecs[new_nb as usize].similarity(&v);
        let mut worst_pos = 0usize;
        let mut worst_sim = f32::MAX;
        for i in 0..L0_STRIDE {
            let nb = self.layer0[start + i] as usize;
            let s = self.vecs[nb].similarity(&v);
            if s < worst_sim {
                worst_sim = s;
                worst_pos = i;
            }
        }
        if new_sim > worst_sim {
            self.layer0[start + worst_pos] = new_nb;
        }
    }

    /// Insert a named core specialist or hatched drone.
    pub fn insert(&mut self, id: String, kind: String, domain: String, raw_vec: &[f32; EMBED_DIM]) -> usize {
        let kind_tag = if kind == "core" {
            KIND_CORE
        } else if kind.starts_with("drone") {
            KIND_DRONE
        } else {
            KIND_SHARD
        };
        let bvec = BinVec::quantize(raw_vec);
        let idx = self.insert_binary(kind_tag, &domain, bvec);
        if kind_tag != KIND_SHARD {
            self.named.insert(idx as u32, NamedNeuron { id, kind, domain });
        }
        idx
    }

    /// Ultra-fast zero-allocation insertion for millions of binary cortex shards!
    pub fn insert_shard(&mut self, domain_idx: u32, bvec: BinVec) -> usize {
        self.insert_binary_with_domain_idx(KIND_SHARD, domain_idx, bvec)
    }

    pub fn ensure_domain(&mut self, domain: &str) -> u32 {
        self.intern_domain(domain)
    }

    fn insert_binary(&mut self, kind_tag: u8, domain: &str, bvec: BinVec) -> usize {
        let dom_idx = self.intern_domain(domain);
        self.insert_binary_with_domain_idx(kind_tag, dom_idx, bvec)
    }

    fn insert_binary_with_domain_idx(&mut self, kind_tag: u8, dom_idx: u32, bvec: BinVec) -> usize {
        let level = self.random_level().min(7);
        let new_idx = self.vecs.len() as u32;
        self.vecs.push(bvec);
        self.meta.push(NeuronMeta::pack(kind_tag, dom_idx));
        self.layer0.extend_from_slice(&[EMPTY_SLOT; L0_STRIDE]);
        self.visited_marks.push(0);
        if level >= 1 {
            self.upper.insert(new_idx, vec![Vec::new(); level]);
        }

        let Some(mut curr_ep) = self.entry_point else {
            self.entry_point = Some(new_idx);
            self.max_level = level;
            return new_idx as usize;
        };

        let mut curr_sim = self.vecs[curr_ep as usize].similarity(&bvec);

        // Greedy descent on upper layers above `level`
        if self.max_level > level {
            for lc in (level + 1..=self.max_level).rev() {
                loop {
                    let mut improved = false;
                    if let Some(layers) = self.upper.get(&curr_ep) {
                        if let Some(nbs) = layers.get(lc - 1) {
                            let mut next_ep = curr_ep;
                            for &nb in nbs {
                                let s = self.vecs[nb as usize].similarity(&bvec);
                                if s > curr_sim {
                                    curr_sim = s;
                                    next_ep = nb;
                                    improved = true;
                                }
                            }
                            curr_ep = next_ep;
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
            let candidates = self.search_layer_bin(bvec, curr_ep, self.ef_construction, lc);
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

            if lc == 0 {
                self.set_l0(new_idx as usize, &chosen);
                for &nb in &chosen {
                    self.add_l0_neighbor(nb as usize, new_idx);
                }
            } else {
                if let Some(layers) = self.upper.get_mut(&new_idx) {
                    layers[lc - 1] = chosen.clone();
                }
                for &nb in &chosen {
                    if let Some(layers) = self.upper.get_mut(&nb) {
                        if lc - 1 < layers.len() {
                            if !layers[lc - 1].contains(&new_idx) {
                                layers[lc - 1].push(new_idx);
                            }
                            if layers[lc - 1].len() > m_lim {
                                let nb_vec = self.vecs[nb as usize];
                                let mut scored: Vec<(u32, f32)> = layers[lc - 1]
                                    .iter()
                                    .map(|&x| (x, self.vecs[x as usize].similarity(&nb_vec)))
                                    .collect();
                                scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
                                scored.truncate(m_lim);
                                layers[lc - 1] = scored.into_iter().map(|(x, _)| x).collect();
                            }
                        }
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

    fn search_layer_bin(&mut self, query: BinVec, ep: u32, ef: usize, level: usize) -> Vec<Cand> {
        let gen = self.next_visit_gen();
        let mut candidates: BinaryHeap<Cand> = BinaryHeap::with_capacity(ef);
        let mut results: BinaryHeap<MinCand> = BinaryHeap::with_capacity(ef + 1);

        let ep_sim = self.vecs[ep as usize].similarity(&query);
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
            if level == 0 {
                let start = ci * L0_STRIDE;
                for i in 0..L0_STRIDE {
                    let nb = self.layer0[start + i];
                    if nb == EMPTY_SLOT {
                        break;
                    }
                    let nbi = nb as usize;
                    if self.visited_marks[nbi] == gen {
                        continue;
                    }
                    self.visited_marks[nbi] = gen;
                    let s = self.vecs[nbi].similarity(&query);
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
            } else if let Some(layers) = self.upper.get(&c.idx) {
                if let Some(nbs) = layers.get(level - 1) {
                    let n_nb = nbs.len();
                    for i in 0..n_nb {
                        let nb = nbs[i];
                        let nbi = nb as usize;
                        if self.visited_marks[nbi] == gen {
                            continue;
                        }
                        self.visited_marks[nbi] = gen;
                        let s = self.vecs[nbi].similarity(&query);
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
            }
        }

        let mut out: Vec<Cand> = results.into_iter().map(|m| m.0).collect();
        out.sort_by(|a, b| b.sim.partial_cmp(&a.sim).unwrap_or(Ordering::Equal));
        out
    }

    /// Sub-millisecond Binary HNSW search returning `(results, nodes_visited)`.
    pub fn search(&self, query: &[f32; EMBED_DIM], top_k: usize, ef_search: usize) -> (Vec<(usize, f32)>, usize) {
        let Some(mut curr_ep) = self.entry_point else {
            return (Vec::new(), 0);
        };
        let qbin = BinVec::quantize(query);
        let ef = ef_search.max(top_k);
        let mut visited_count = 1usize;
        let mut curr_sim = self.vecs[curr_ep as usize].similarity(&qbin);

        for lc in (1..=self.max_level).rev() {
            loop {
                let mut improved = false;
                if let Some(layers) = self.upper.get(&curr_ep) {
                    if let Some(nbs) = layers.get(lc - 1) {
                        for &nb in nbs {
                            visited_count += 1;
                            let s = self.vecs[nb as usize].similarity(&qbin);
                            if s > curr_sim {
                                curr_sim = s;
                                curr_ep = nb;
                                improved = true;
                            }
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

        while let Some(c) = candidates.pop() {
            let worst_sim = results.peek().map(|w| w.0.sim).unwrap_or(-1.0);
            if c.sim < worst_sim && results.len() >= ef {
                break;
            }
            for &nb in self.l0_slice(c.idx as usize) {
                if nb == EMPTY_SLOT {
                    break;
                }
                if !visited.insert(nb) {
                    continue;
                }
                visited_count += 1;
                let s = self.vecs[nb as usize].similarity(&qbin);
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

    /// Exact brute-force Binary Hamming scan for head-to-head HNSW benchmarking.
    pub fn search_brute(&self, query: &[f32; EMBED_DIM], top_k: usize) -> Vec<(usize, f32)> {
        let qbin = BinVec::quantize(query);
        let mut heap: BinaryHeap<MinCand> = BinaryHeap::with_capacity(top_k + 1);
        for (i, v) in self.vecs.iter().enumerate() {
            let s = v.similarity(&qbin);
            if heap.len() < top_k || s > heap.peek().map(|w| w.0.sim).unwrap_or(-1.0) {
                heap.push(MinCand(Cand { idx: i as u32, sim: s }));
                if heap.len() > top_k {
                    heap.pop();
                }
            }
        }
        let mut out: Vec<(usize, f32)> = heap
            .into_iter()
            .map(|m| (m.0.idx as usize, m.0.sim))
            .collect();
        out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
        out
    }

    /// Persist compact Phase 3 binary HNSW (`HNSW0004`) to disk with contiguous block writes.
    pub fn save(&self, path: &Path) -> Result<u64, String> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("bin.tmp");
        let file = File::create(&tmp).map_err(|e| format!("create hnsw file: {e}"))?;
        let mut w = BufWriter::with_capacity(1 << 20, file);

        w.write_all(MAGIC_V4).map_err(|e| e.to_string())?;
        write_u32(&mut w, self.vecs.len() as u32)?;
        write_u32(&mut w, self.entry_point.unwrap_or(u32::MAX))?;
        write_u32(&mut w, self.max_level as u32)?;
        write_u32(&mut w, self.m as u32)?;
        write_u32(&mut w, self.m_max0 as u32)?;
        write_u32(&mut w, self.ef_construction as u32)?;

        // Domain intern table
        write_u32(&mut w, self.domains.len() as u32)?;
        for d in &self.domains {
            write_str(&mut w, d)?;
        }

        // Named core/drone neurons
        write_u32(&mut w, self.named.len() as u32)?;
        for (&idx, n) in &self.named {
            write_u32(&mut w, idx)?;
            write_str(&mut w, &n.id)?;
            write_str(&mut w, &n.kind)?;
            write_str(&mut w, &n.domain)?;
        }

        // Contiguous binary vectors (32 bytes each)
        for v in &self.vecs {
            w.write_all(&v.to_bytes()).map_err(|e| e.to_string())?;
        }

        // Contiguous 4-byte metadata tags
        for m in &self.meta {
            write_u32(&mut w, m.0)?;
        }

        // Contiguous flat Layer-0 u32 adjacency table
        for &nb in &self.layer0 {
            write_u32(&mut w, nb)?;
        }

        // Sparse upper layers
        write_u32(&mut w, self.upper.len() as u32)?;
        for (&idx, layers) in &self.upper {
            write_u32(&mut w, idx)?;
            write_u32(&mut w, layers.len() as u32)?;
            for l in layers {
                write_u32(&mut w, l.len() as u32)?;
                for &nb in l {
                    write_u32(&mut w, nb)?;
                }
            }
        }

        w.flush().map_err(|e| e.to_string())?;
        drop(w);
        fs::rename(&tmp, path).map_err(|e| format!("rename hnsw file: {e}"))?;
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Ok(size)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("open hnsw file: {e}"))?;
        let mut r = BufReader::with_capacity(1 << 20, file);

        let mut magic = [0u8; 8];
        r.read_exact(&mut magic).map_err(|e| e.to_string())?;
        if &magic != MAGIC_V4 {
            return Err("old or invalid HNSW magic (will rebuild as Phase 3 Binary HNSW0004)".to_string());
        }

        let count = read_u32(&mut r)? as usize;
        let ep_raw = read_u32(&mut r)?;
        let entry_point = if ep_raw == u32::MAX { None } else { Some(ep_raw) };
        let max_level = read_u32(&mut r)? as usize;
        let m = read_u32(&mut r)? as usize;
        let m_max0 = read_u32(&mut r)? as usize;
        let ef_construction = read_u32(&mut r)? as usize;

        let dom_count = read_u32(&mut r)? as usize;
        let mut domains = Vec::with_capacity(dom_count);
        for _ in 0..dom_count {
            domains.push(read_str(&mut r)?);
        }

        let named_count = read_u32(&mut r)? as usize;
        let mut named = HashMap::with_capacity(named_count);
        for _ in 0..named_count {
            let idx = read_u32(&mut r)?;
            let id = read_str(&mut r)?;
            let kind = read_str(&mut r)?;
            let domain = read_str(&mut r)?;
            named.insert(idx, NamedNeuron { id, kind, domain });
        }

        let mut vecs = Vec::with_capacity(count);
        let mut buf32 = [0u8; 32];
        for _ in 0..count {
            r.read_exact(&mut buf32).map_err(|e| e.to_string())?;
            vecs.push(BinVec::from_bytes(&buf32));
        }

        let mut meta = Vec::with_capacity(count);
        for _ in 0..count {
            meta.push(NeuronMeta(read_u32(&mut r)?));
        }

        let l0_len = count * L0_STRIDE;
        let mut layer0 = Vec::with_capacity(l0_len);
        for _ in 0..l0_len {
            layer0.push(read_u32(&mut r)?);
        }

        let upper_count = read_u32(&mut r)? as usize;
        let mut upper = HashMap::with_capacity(upper_count);
        for _ in 0..upper_count {
            let idx = read_u32(&mut r)?;
            let num_layers = read_u32(&mut r)? as usize;
            let mut layers = Vec::with_capacity(num_layers);
            for _ in 0..num_layers {
                let n = read_u32(&mut r)? as usize;
                let mut l = Vec::with_capacity(n);
                for _ in 0..n {
                    l.push(read_u32(&mut r)?);
                }
                layers.push(l);
            }
            upper.insert(idx, layers);
        }

        Ok(Self {
            vecs,
            meta,
            layer0,
            upper,
            domains,
            named,
            entry_point,
            max_level,
            m,
            m_max0,
            ef_construction,
            rng: 0x9E37_79B9_7F4A_7C15,
            visited_marks: vec![0; count],
            visit_gen: 0,
        })
    }
}

fn write_u32<W: Write>(w: &mut W, v: u32) -> Result<(), String> {
    w.write_all(&v.to_le_bytes()).map_err(|e| e.to_string())
}

fn read_u32<R: Read>(r: &mut R) -> Result<u32, String> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(u32::from_le_bytes(b))
}

fn write_str<W: Write>(w: &mut W, s: &str) -> Result<(), String> {
    let bytes = s.as_bytes();
    write_u32(w, bytes.len() as u32)?;
    w.write_all(bytes).map_err(|e| e.to_string())
}

fn read_str<R: Read>(r: &mut R) -> Result<String, String> {
    let len = read_u32(r)? as usize;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).map_err(|e| e.to_string())?;
    String::from_utf8(buf).map_err(|e| e.to_string())
}
