use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;

use crate::model::{
    axpy, dot, read_f32_slice, rms_norm_forward, write_f32_slice, KvCache, ModelConfig, RopeTable,
    Transformer,
};
use crate::rng::Rng;
use crate::tokenizer::{Tokenizer, EOS_ID};

const MAGIC: &[u8; 4] = b"MAI1";
const FMT_F32: u8 = 0;
const FMT_Q8: u8 = 1;

/// Per-row symmetric Int8 quantized matrix (~4x smaller than f32).
#[derive(Clone, Debug)]
pub struct Q8Matrix {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<i8>,
    pub scales: Vec<f32>,
}

impl Q8Matrix {
    pub fn from_f32(src: &[f32], rows: usize, cols: usize) -> Self {
        assert_eq!(src.len(), rows * cols);
        let mut data = vec![0i8; rows * cols];
        let mut scales = vec![0.0f32; rows];
        for r in 0..rows {
            let row = &src[r * cols..(r + 1) * cols];
            let mut max_abs = 0.0f32;
            for &v in row {
                let a = v.abs();
                if a > max_abs {
                    max_abs = a;
                }
            }
            let scale = if max_abs > 1e-12 { max_abs / 127.0 } else { 1.0 };
            let inv_scale = 1.0 / scale;
            scales[r] = scale;
            let dst = &mut data[r * cols..(r + 1) * cols];
            for c in 0..cols {
                dst[c] = (row[c] * inv_scale).round().clamp(-127.0, 127.0) as i8;
            }
        }
        Self {
            rows,
            cols,
            data,
            scales,
        }
    }

    #[inline]
    pub fn matvec(&self, x: &[f32], out: &mut [f32]) {
        let cols = self.cols;
        if self.rows * cols >= 131_072 && self.rows >= 32 {
            let nt = std::thread::available_parallelism()
                .map(|n| n.get().min(4))
                .unwrap_or(1);
            if nt > 1 {
                let rows_per_chunk = (self.rows + nt - 1) / nt;
                let data = &self.data;
                let scales = &self.scales;
                std::thread::scope(|s| {
                    for (c_idx, out_chunk) in out.chunks_mut(rows_per_chunk).enumerate() {
                        let r_start = c_idx * rows_per_chunk;
                        s.spawn(move || {
                            for (local_r, out_val) in out_chunk.iter_mut().enumerate() {
                                let r = r_start + local_r;
                                let row = &data[r * cols..(r + 1) * cols];
                                let mut acc = 0.0f32;
                                for c in 0..cols {
                                    acc += (row[c] as f32) * x[c];
                                }
                                *out_val = acc * scales[r];
                            }
                        });
                    }
                });
                return;
            }
        }
        for r in 0..self.rows {
            let row = &self.data[r * cols..(r + 1) * cols];
            let mut acc = 0.0f32;
            for c in 0..cols {
                acc += (row[c] as f32) * x[c];
            }
            out[r] = acc * self.scales[r];
        }
    }

    #[inline]
    pub fn dequant_row(&self, row_idx: usize, dst: &mut [f32]) {
        let cols = self.cols;
        let row = &self.data[row_idx * cols..(row_idx + 1) * cols];
        let scale = self.scales[row_idx];
        for c in 0..cols {
            dst[c] = (row[c] as f32) * scale;
        }
    }

    pub fn write_to<W: Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_all(&(self.rows as u32).to_le_bytes())?;
        w.write_all(&(self.cols as u32).to_le_bytes())?;
        write_f32_slice(w, &self.scales)?;
        // Cast i8 slice to u8 bytes safely.
        let bytes: Vec<u8> = self.data.iter().map(|&v| v as u8).collect();
        w.write_all(&bytes)?;
        Ok(())
    }

    pub fn read_from<R: Read>(r: &mut R) -> io::Result<Self> {
        let mut b4 = [0u8; 4];
        r.read_exact(&mut b4)?;
        let rows = u32::from_le_bytes(b4) as usize;
        r.read_exact(&mut b4)?;
        let cols = u32::from_le_bytes(b4) as usize;
        let mut scales = vec![0.0f32; rows];
        read_f32_slice(r, &mut scales)?;
        let mut raw = vec![0u8; rows * cols];
        r.read_exact(&mut raw)?;
        let data = raw.into_iter().map(|b| b as i8).collect();
        Ok(Self {
            rows,
            cols,
            data,
            scales,
        })
    }

    pub fn byte_size(&self) -> usize {
        self.data.len() + self.scales.len() * 4
    }
}

#[derive(Clone, Debug)]
pub struct Q8Layer {
    pub norm1: Vec<f32>,
    pub wq: Q8Matrix,
    pub wk: Q8Matrix,
    pub wv: Q8Matrix,
    pub wo: Q8Matrix,
    pub norm2: Vec<f32>,
    pub w_gate: Q8Matrix,
    pub w_up: Q8Matrix,
    pub w_down: Q8Matrix,
}

/// Int8 quantized Micro-Transformer for ultra-low-memory embedded inference.
#[derive(Clone, Debug)]
pub struct QuantizedTransformer {
    pub cfg: ModelConfig,
    pub tok_emb: Q8Matrix,
    pub layers: Vec<Q8Layer>,
    pub final_norm: Vec<f32>,
    pub rope: RopeTable,
}

impl QuantizedTransformer {
    pub fn from_f32(m: &Transformer) -> Self {
        let d = m.cfg.d_model;
        let ff = m.cfg.d_ff;
        let tok_emb = Q8Matrix::from_f32(&m.tok_emb, m.cfg.vocab_size, d);
        let layers = m
            .layers
            .iter()
            .map(|l| Q8Layer {
                norm1: l.norm1.clone(),
                wq: Q8Matrix::from_f32(&l.wq, d, d),
                wk: Q8Matrix::from_f32(&l.wk, d, d),
                wv: Q8Matrix::from_f32(&l.wv, d, d),
                wo: Q8Matrix::from_f32(&l.wo, d, d),
                norm2: l.norm2.clone(),
                w_gate: Q8Matrix::from_f32(&l.w_gate, ff, d),
                w_up: Q8Matrix::from_f32(&l.w_up, ff, d),
                w_down: Q8Matrix::from_f32(&l.w_down, d, ff),
            })
            .collect();
        Self {
            cfg: m.cfg.clone(),
            tok_emb,
            layers,
            final_norm: m.final_norm.clone(),
            rope: m.rope.clone(),
        }
    }

    pub fn weight_bytes(&self) -> usize {
        let mut total = self.tok_emb.byte_size() + self.final_norm.len() * 4;
        for l in &self.layers {
            total += l.norm1.len() * 4
                + l.norm2.len() * 4
                + l.wq.byte_size()
                + l.wk.byte_size()
                + l.wv.byte_size()
                + l.wo.byte_size()
                + l.w_gate.byte_size()
                + l.w_up.byte_size()
                + l.w_down.byte_size();
        }
        total
    }

    pub fn forward_token<'a>(&self, token: u16, pos: usize, cache: &'a mut KvCache) -> &'a [f32] {
        let d = self.cfg.d_model;
        let ff = self.cfg.d_ff;
        let n_heads = self.cfg.n_heads;
        let hd = self.cfg.head_dim();
        let attn_scale = 1.0 / (hd as f32).sqrt();

        self.tok_emb.dequant_row(token as usize, &mut cache.x);

        for (l_idx, layer) in self.layers.iter().enumerate() {
            rms_norm_forward(&cache.x, &layer.norm1, &mut cache.xn);

            layer.wq.matvec(&cache.xn, &mut cache.q);
            let k_dst = &mut cache.k_cache[l_idx][pos * d..(pos + 1) * d];
            layer.wk.matvec(&cache.xn, k_dst);
            let v_dst = &mut cache.v_cache[l_idx][pos * d..(pos + 1) * d];
            layer.wv.matvec(&cache.xn, v_dst);

            self.rope.apply_forward(&mut cache.q, pos, n_heads, hd);
            self.rope.apply_forward(k_dst, pos, n_heads, hd);

            cache.attn_out.fill(0.0);
            for h in 0..n_heads {
                let h_off = h * hd;
                let q_h = &cache.q[h_off..h_off + hd];
                let mut max_s = f32::NEG_INFINITY;
                for s in 0..=pos {
                    let k_s = &cache.k_cache[l_idx][s * d + h_off..s * d + h_off + hd];
                    let sc = dot(q_h, k_s) * attn_scale;
                    cache.scores[s] = sc;
                    if sc > max_s {
                        max_s = sc;
                    }
                }
                let mut sum_exp = 0.0f32;
                for s in 0..=pos {
                    let e = (cache.scores[s] - max_s).exp();
                    cache.scores[s] = e;
                    sum_exp += e;
                }
                let inv_sum = 1.0 / sum_exp;
                let out_h = &mut cache.attn_out[h_off..h_off + hd];
                for s in 0..=pos {
                    let p = cache.scores[s] * inv_sum;
                    let v_s = &cache.v_cache[l_idx][s * d + h_off..s * d + h_off + hd];
                    axpy(out_h, v_s, p);
                }
            }

            layer.wo.matvec(&cache.attn_out, &mut cache.tmp);
            for i in 0..d {
                cache.x[i] += cache.tmp[i];
            }

            rms_norm_forward(&cache.x, &layer.norm2, &mut cache.xn);
            layer.w_gate.matvec(&cache.xn, &mut cache.gate);
            layer.w_up.matvec(&cache.xn, &mut cache.up);
            for i in 0..ff {
                let g = cache.gate[i];
                let sig = 1.0 / (1.0 + (-g).exp());
                cache.gate[i] = g * sig * cache.up[i];
            }
            layer.w_down.matvec(&cache.gate, &mut cache.tmp);
            for i in 0..d {
                cache.x[i] += cache.tmp[i];
            }
        }

        rms_norm_forward(&cache.x, &self.final_norm, &mut cache.xn);
        self.tok_emb.matvec(&cache.xn, &mut cache.logits);
        &cache.logits
    }

    pub fn write_weights<W: Write>(&self, w: &mut W) -> io::Result<()> {
        self.tok_emb.write_to(w)?;
        for l in &self.layers {
            write_f32_slice(w, &l.norm1)?;
            l.wq.write_to(w)?;
            l.wk.write_to(w)?;
            l.wv.write_to(w)?;
            l.wo.write_to(w)?;
            write_f32_slice(w, &l.norm2)?;
            l.w_gate.write_to(w)?;
            l.w_up.write_to(w)?;
            l.w_down.write_to(w)?;
        }
        write_f32_slice(w, &self.final_norm)?;
        Ok(())
    }

    pub fn read_weights<R: Read>(cfg: ModelConfig, r: &mut R) -> io::Result<Self> {
        let tok_emb = Q8Matrix::read_from(r)?;
        let mut layers = Vec::with_capacity(cfg.n_layers);
        for _ in 0..cfg.n_layers {
            let mut norm1 = vec![0.0f32; cfg.d_model];
            read_f32_slice(r, &mut norm1)?;
            let wq = Q8Matrix::read_from(r)?;
            let wk = Q8Matrix::read_from(r)?;
            let wv = Q8Matrix::read_from(r)?;
            let wo = Q8Matrix::read_from(r)?;
            let mut norm2 = vec![0.0f32; cfg.d_model];
            read_f32_slice(r, &mut norm2)?;
            let w_gate = Q8Matrix::read_from(r)?;
            let w_up = Q8Matrix::read_from(r)?;
            let w_down = Q8Matrix::read_from(r)?;
            layers.push(Q8Layer {
                norm1,
                wq,
                wk,
                wv,
                wo,
                norm2,
                w_gate,
                w_up,
                w_down,
            });
        }
        let mut final_norm = vec![0.0f32; cfg.d_model];
        read_f32_slice(r, &mut final_norm)?;
        let rope = RopeTable::new(cfg.max_seq_len, cfg.head_dim());
        Ok(Self {
            cfg,
            tok_emb,
            layers,
            final_norm,
            rope,
        })
    }
}

/// High-level embeddable Micro-AI model bundle (config + tokenizer + f32 or Q8 weights).
pub enum ModelWeights {
    F32(Transformer),
    Q8(QuantizedTransformer),
}

pub struct MicroAi {
    pub tokenizer: Tokenizer,
    pub weights: ModelWeights,
}

impl MicroAi {
    pub fn config(&self) -> &ModelConfig {
        match &self.weights {
            ModelWeights::F32(m) => &m.cfg,
            ModelWeights::Q8(m) => &m.cfg,
        }
    }

    pub fn is_quantized(&self) -> bool {
        matches!(self.weights, ModelWeights::Q8(_))
    }

    pub fn save<P: AsRef<Path>>(&self, path: P) -> io::Result<()> {
        let f = File::create(path)?;
        let mut w = BufWriter::new(f);
        w.write_all(MAGIC)?;
        match &self.weights {
            ModelWeights::F32(m) => {
                w.write_all(&[FMT_F32])?;
                m.cfg.write_to(&mut w)?;
                self.tokenizer.write_to(&mut w)?;
                m.write_weights(&mut w)?;
            }
            ModelWeights::Q8(m) => {
                w.write_all(&[FMT_Q8])?;
                m.cfg.write_to(&mut w)?;
                self.tokenizer.write_to(&mut w)?;
                m.write_weights(&mut w)?;
            }
        }
        w.flush()
    }

    pub fn load<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        let f = File::open(path)?;
        let mut r = BufReader::new(f);
        Self::from_reader(&mut r)
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        let mut cursor = io::Cursor::new(bytes);
        Self::from_reader(&mut cursor)
    }

    pub fn from_reader<R: Read>(r: &mut R) -> io::Result<Self> {
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid .mai model file header",
            ));
        }
        let mut fmt = [0u8; 1];
        r.read_exact(&mut fmt)?;
        let cfg = ModelConfig::read_from(r)?;
        let tokenizer = Tokenizer::read_from(r)?;
        let weights = match fmt[0] {
            FMT_F32 => ModelWeights::F32(Transformer::read_weights(cfg, r)?),
            FMT_Q8 => ModelWeights::Q8(QuantizedTransformer::read_weights(cfg, r)?),
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Unsupported .mai format code: {}", other),
                ))
            }
        };
        Ok(Self { tokenizer, weights })
    }

    /// Generate a completion for `prompt`. Set `temperature = 0.0` for deterministic greedy decoding.
    pub fn complete(&self, prompt: &str, max_new_tokens: usize, temperature: f32) -> String {
        let cfg = self.config();
        let mut cache = KvCache::new(cfg);
        let prompt_tokens = self.tokenizer.encode_prompt(prompt);
        let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);

        let max_len = cfg.max_seq_len;
        if prompt_tokens.is_empty() || prompt_tokens.len() >= max_len {
            return String::new();
        }

        // Prefill prompt tokens into KV cache.
        let mut pos = 0;
        for &tok in &prompt_tokens {
            match &self.weights {
                ModelWeights::F32(m) => {
                    m.forward_token(tok, pos, &mut cache);
                }
                ModelWeights::Q8(m) => {
                    m.forward_token(tok, pos, &mut cache);
                }
            }
            pos += 1;
        }

        let mut generated = Vec::with_capacity(max_new_tokens);
        for _ in 0..max_new_tokens {
            if pos >= max_len {
                break;
            }
            let next_tok = sample_logits(&cache.logits, temperature, &mut rng);
            if next_tok == EOS_ID {
                break;
            }
            generated.push(next_tok);
            match &self.weights {
                ModelWeights::F32(m) => {
                    m.forward_token(next_tok, pos, &mut cache);
                }
                ModelWeights::Q8(m) => {
                    m.forward_token(next_tok, pos, &mut cache);
                }
            }
            pos += 1;
        }

        self.tokenizer.decode(&generated)
    }
}

fn sample_logits(logits: &[f32], temperature: f32, rng: &mut Rng) -> u16 {
    if temperature <= 1e-4 {
        let mut best_id = 0usize;
        let mut best_val = f32::NEG_INFINITY;
        for (i, &v) in logits.iter().enumerate() {
            if v > best_val {
                best_val = v;
                best_id = i;
            }
        }
        return best_id as u16;
    }

    let inv_t = 1.0 / temperature;
    let max_l = logits
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let mut probs = vec![0.0f32; logits.len()];
    let mut sum = 0.0f32;
    for (i, &v) in logits.iter().enumerate() {
        let e = ((v - max_l) * inv_t).exp();
        probs[i] = e;
        sum += e;
    }
    let mut r = rng.next_f32() * sum;
    for (i, &p) in probs.iter().enumerate() {
        r -= p;
        if r <= 0.0 {
            return i as u16;
        }
    }
    (logits.len() - 1) as u16
}
