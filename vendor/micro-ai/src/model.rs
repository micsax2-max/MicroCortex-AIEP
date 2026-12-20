use std::io::{self, Read, Write};

use crate::rng::Rng;

const RMS_EPS: f32 = 1e-5;

/// Architecture configuration for a Micro-Transformer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelConfig {
    pub vocab_size: usize,
    pub d_model: usize,
    pub n_layers: usize,
    pub n_heads: usize,
    pub d_ff: usize,
    pub max_seq_len: usize,
}

impl ModelConfig {
    pub fn preset(name: &str) -> Result<Self, String> {
        match name {
            "nano" => Ok(Self {
                vocab_size: 512,
                d_model: 64,
                n_layers: 2,
                n_heads: 4,
                d_ff: 192,
                max_seq_len: 192,
            }),
            "micro" => Ok(Self {
                vocab_size: 768,
                d_model: 128,
                n_layers: 4,
                n_heads: 4,
                d_ff: 384,
                max_seq_len: 256,
            }),
            "mini" => Ok(Self {
                vocab_size: 1536,
                d_model: 256,
                n_layers: 6,
                n_heads: 8,
                d_ff: 768,
                max_seq_len: 256,
            }),
            "small" => Ok(Self {
                vocab_size: 2048,
                d_model: 384,
                n_layers: 8,
                n_heads: 8,
                d_ff: 1024,
                max_seq_len: 256,
            }),
            "10m" => Ok(Self {
                vocab_size: 1024,
                d_model: 320,
                n_layers: 8,
                n_heads: 8,
                d_ff: 864,
                max_seq_len: 192,
            }),
            other => Err(format!(
                "Unknown preset '{}'. Valid presets: nano, micro, mini, 10m, small",
                other
            )),
        }
    }

    pub fn head_dim(&self) -> usize {
        self.d_model / self.n_heads
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.d_model == 0 || self.n_heads == 0 || self.d_model % self.n_heads != 0 {
            return Err("d_model must be a positive multiple of n_heads".into());
        }
        if (self.d_model / self.n_heads) % 2 != 0 {
            return Err("head_dim (d_model / n_heads) must be even for RoPE".into());
        }
        if self.n_layers == 0 || self.vocab_size == 0 || self.max_seq_len < 4 {
            return Err("n_layers, vocab_size must be > 0 and max_seq_len >= 4".into());
        }
        Ok(())
    }

    pub fn param_count(&self) -> usize {
        let emb = self.vocab_size * self.d_model;
        let per_layer = self.d_model // norm1
            + 4 * self.d_model * self.d_model // wq, wk, wv, wo
            + self.d_model // norm2
            + 3 * self.d_ff * self.d_model; // w_gate, w_up, w_down
        let final_norm = self.d_model;
        emb + self.n_layers * per_layer + final_norm
    }

    pub fn memory_report(&self) -> MemoryReport {
        let params = self.param_count();
        let weights_f32 = params * 4;
        let grads_f32 = params * 4;
        let adam_state = params * 8; // m + v in f32
        let t = self.max_seq_len;
        let d = self.d_model;
        let ff = self.d_ff;
        let h = self.n_heads;
        let per_layer_act = (
            t * d * 8       // x_in, xn1, q, k, v, attn_out, x_mid, xn2
            + t * 2         // inv_rms1, inv_rms2
            + h * t * t     // attn_probs
            + t * ff * 3    // gate, up, silu_gate
        ) * 4;
        let scratch_bytes = self.n_layers * per_layer_act
            + (t * d * 3 + t + self.vocab_size) * 4;
        // Quantized inference: ~1 byte/weight + 1 f32 scale per row + KV cache
        let q8_weights = params + (self.n_layers * (4 * d + 2 * ff + d) + self.vocab_size) * 4;
        let kv_cache = self.n_layers * 2 * t * d * 4;

        MemoryReport {
            params,
            weights_f32,
            grads_f32,
            adam_state,
            scratch_bytes,
            total_train_bytes: weights_f32 + grads_f32 + adam_state + scratch_bytes,
            q8_inference_bytes: q8_weights + kv_cache,
        }
    }

    pub fn write_to<W: Write>(&self, w: &mut W) -> io::Result<()> {
        for &v in &[
            self.vocab_size,
            self.d_model,
            self.n_layers,
            self.n_heads,
            self.d_ff,
            self.max_seq_len,
        ] {
            w.write_all(&(v as u32).to_le_bytes())?;
        }
        Ok(())
    }

    pub fn read_from<R: Read>(r: &mut R) -> io::Result<Self> {
        let mut vals = [0usize; 6];
        let mut buf = [0u8; 4];
        for v in &mut vals {
            r.read_exact(&mut buf)?;
            *v = u32::from_le_bytes(buf) as usize;
        }
        Ok(Self {
            vocab_size: vals[0],
            d_model: vals[1],
            n_layers: vals[2],
            n_heads: vals[3],
            d_ff: vals[4],
            max_seq_len: vals[5],
        })
    }
}

#[derive(Clone, Debug)]
pub struct MemoryReport {
    pub params: usize,
    pub weights_f32: usize,
    pub grads_f32: usize,
    pub adam_state: usize,
    pub scratch_bytes: usize,
    pub total_train_bytes: usize,
    pub q8_inference_bytes: usize,
}

impl MemoryReport {
    pub fn format_bytes(b: usize) -> String {
        if b < 1024 {
            format!("{} B", b)
        } else if b < 1024 * 1024 {
            format!("{:.1} KB", b as f64 / 1024.0)
        } else {
            format!("{:.2} MB", b as f64 / (1024.0 * 1024.0))
        }
    }
}

/// Weights (or gradients) for a single Transformer block.
#[derive(Clone, Debug)]
pub struct LayerWeights {
    pub norm1: Vec<f32>,  // [d_model]
    pub wq: Vec<f32>,     // [d_model, d_model]
    pub wk: Vec<f32>,     // [d_model, d_model]
    pub wv: Vec<f32>,     // [d_model, d_model]
    pub wo: Vec<f32>,     // [d_model, d_model]
    pub norm2: Vec<f32>,  // [d_model]
    pub w_gate: Vec<f32>, // [d_ff, d_model]
    pub w_up: Vec<f32>,   // [d_ff, d_model]
    pub w_down: Vec<f32>, // [d_model, d_ff]
}

impl LayerWeights {
    pub fn zeros(cfg: &ModelConfig) -> Self {
        let d = cfg.d_model;
        let ff = cfg.d_ff;
        Self {
            norm1: vec![0.0; d],
            wq: vec![0.0; d * d],
            wk: vec![0.0; d * d],
            wv: vec![0.0; d * d],
            wo: vec![0.0; d * d],
            norm2: vec![0.0; d],
            w_gate: vec![0.0; ff * d],
            w_up: vec![0.0; ff * d],
            w_down: vec![0.0; d * ff],
        }
    }

    pub fn init(cfg: &ModelConfig, rng: &mut Rng) -> Self {
        let d = cfg.d_model;
        let ff = cfg.d_ff;
        let std_in = (1.0 / (d as f32)).sqrt() * 0.5;
        let std_res = std_in / ((2.0 * cfg.n_layers as f32).sqrt());
        let std_ff = (1.0 / (ff as f32)).sqrt() * 0.5 / ((2.0 * cfg.n_layers as f32).sqrt());

        let mut init_mat = |len: usize, std: f32| -> Vec<f32> {
            (0..len).map(|_| rng.next_normal() * std).collect()
        };

        Self {
            norm1: vec![1.0; d],
            wq: init_mat(d * d, std_in),
            wk: init_mat(d * d, std_in),
            wv: init_mat(d * d, std_in),
            wo: init_mat(d * d, std_res),
            norm2: vec![1.0; d],
            w_gate: init_mat(ff * d, std_in),
            w_up: init_mat(ff * d, std_in),
            w_down: init_mat(d * ff, std_ff),
        }
    }

    pub fn zero_out(&mut self) {
        self.norm1.fill(0.0);
        self.wq.fill(0.0);
        self.wk.fill(0.0);
        self.wv.fill(0.0);
        self.wo.fill(0.0);
        self.norm2.fill(0.0);
        self.w_gate.fill(0.0);
        self.w_up.fill(0.0);
        self.w_down.fill(0.0);
    }

    pub fn slices(&self) -> [&[f32]; 9] {
        [
            &self.norm1,
            &self.wq,
            &self.wk,
            &self.wv,
            &self.wo,
            &self.norm2,
            &self.w_gate,
            &self.w_up,
            &self.w_down,
        ]
    }

    pub fn slices_mut(&mut self) -> [&mut [f32]; 9] {
        [
            &mut self.norm1,
            &mut self.wq,
            &mut self.wk,
            &mut self.wv,
            &mut self.wo,
            &mut self.norm2,
            &mut self.w_gate,
            &mut self.w_up,
            &mut self.w_down,
        ]
    }
}

/// Precomputed RoPE cosine and sine tables for `[max_seq_len, head_dim / 2]`.
#[derive(Clone, Debug)]
pub struct RopeTable {
    pub cos: Vec<f32>,
    pub sin: Vec<f32>,
    pub half_dim: usize,
}

impl RopeTable {
    pub fn new(max_seq_len: usize, head_dim: usize) -> Self {
        let half = head_dim / 2;
        let mut cos = vec![0.0; max_seq_len * half];
        let mut sin = vec![0.0; max_seq_len * half];
        for pos in 0..max_seq_len {
            for j in 0..half {
                let freq = 1.0 / (10000.0f32).powf((2 * j) as f32 / head_dim as f32);
                let angle = (pos as f32) * freq;
                cos[pos * half + j] = angle.cos();
                sin[pos * half + j] = angle.sin();
            }
        }
        Self {
            cos,
            sin,
            half_dim: half,
        }
    }

    #[inline]
    pub fn apply_forward(&self, vec: &mut [f32], pos: usize, n_heads: usize, head_dim: usize) {
        let half = self.half_dim;
        let base = pos * half;
        let cos = &self.cos[base..base + half];
        let sin = &self.sin[base..base + half];
        for h in 0..n_heads {
            let head = &mut vec[h * head_dim..(h + 1) * head_dim];
            for j in 0..half {
                let x0 = head[2 * j];
                let x1 = head[2 * j + 1];
                head[2 * j] = x0 * cos[j] - x1 * sin[j];
                head[2 * j + 1] = x0 * sin[j] + x1 * cos[j];
            }
        }
    }

    #[inline]
    pub fn apply_backward(&self, grad: &mut [f32], pos: usize, n_heads: usize, head_dim: usize) {
        let half = self.half_dim;
        let base = pos * half;
        let cos = &self.cos[base..base + half];
        let sin = &self.sin[base..base + half];
        for h in 0..n_heads {
            let head = &mut grad[h * head_dim..(h + 1) * head_dim];
            for j in 0..half {
                let g0 = head[2 * j];
                let g1 = head[2 * j + 1];
                head[2 * j] = g0 * cos[j] + g1 * sin[j];
                head[2 * j + 1] = -g0 * sin[j] + g1 * cos[j];
            }
        }
    }
}

/// Full f32 Micro-Transformer (used for training and f32 inference).
#[derive(Clone, Debug)]
pub struct Transformer {
    pub cfg: ModelConfig,
    pub tok_emb: Vec<f32>, // [vocab_size, d_model], weight-tied with LM head
    pub layers: Vec<LayerWeights>,
    pub final_norm: Vec<f32>, // [d_model]
    pub rope: RopeTable,
}

impl Transformer {
    pub fn new(cfg: ModelConfig, rng: &mut Rng) -> Result<Self, String> {
        cfg.validate()?;
        let emb_std = 0.02;
        let tok_emb = (0..cfg.vocab_size * cfg.d_model)
            .map(|_| rng.next_normal() * emb_std)
            .collect();
        let layers = (0..cfg.n_layers)
            .map(|_| LayerWeights::init(&cfg, rng))
            .collect();
        let final_norm = vec![1.0; cfg.d_model];
        let rope = RopeTable::new(cfg.max_seq_len, cfg.head_dim());
        Ok(Self {
            cfg,
            tok_emb,
            layers,
            final_norm,
            rope,
        })
    }

    pub fn zeros_like(cfg: &ModelConfig) -> Self {
        Self {
            cfg: cfg.clone(),
            tok_emb: vec![0.0; cfg.vocab_size * cfg.d_model],
            layers: (0..cfg.n_layers)
                .map(|_| LayerWeights::zeros(cfg))
                .collect(),
            final_norm: vec![0.0; cfg.d_model],
            rope: RopeTable::new(cfg.max_seq_len, cfg.head_dim()),
        }
    }

    pub fn zero_out(&mut self) {
        self.tok_emb.fill(0.0);
        for l in &mut self.layers {
            l.zero_out();
        }
        self.final_norm.fill(0.0);
    }

    /// Iterate over all parameter tensors in a deterministic order (with weight_decay flag).
    pub fn for_each_param_mut<F>(&mut self, grads: &Self, mut f: F)
    where
        F: FnMut(&mut [f32], &[f32], bool),
    {
        f(&mut self.tok_emb, &grads.tok_emb, false);
        for (lw, lg) in self.layers.iter_mut().zip(grads.layers.iter()) {
            f(&mut lw.norm1, &lg.norm1, false);
            f(&mut lw.wq, &lg.wq, true);
            f(&mut lw.wk, &lg.wk, true);
            f(&mut lw.wv, &lg.wv, true);
            f(&mut lw.wo, &lg.wo, true);
            f(&mut lw.norm2, &lg.norm2, false);
            f(&mut lw.w_gate, &lg.w_gate, true);
            f(&mut lw.w_up, &lg.w_up, true);
            f(&mut lw.w_down, &lg.w_down, true);
        }
        f(&mut self.final_norm, &grads.final_norm, false);
    }

    pub fn grad_l2_norm(&self) -> f32 {
        let mut sum = 0.0f64;
        for &v in &self.tok_emb {
            sum += (v as f64) * (v as f64);
        }
        for l in &self.layers {
            for s in l.slices() {
                for &v in s {
                    sum += (v as f64) * (v as f64);
                }
            }
        }
        for &v in &self.final_norm {
            sum += (v as f64) * (v as f64);
        }
        sum.sqrt() as f32
    }

    pub fn scale_in_place(&mut self, factor: f32) {
        for v in &mut self.tok_emb {
            *v *= factor;
        }
        for l in &mut self.layers {
            for s in l.slices_mut() {
                for v in s {
                    *v *= factor;
                }
            }
        }
        for v in &mut self.final_norm {
            *v *= factor;
        }
    }

    /// Forward + backward pass on a single token sequence `tokens[0..seq_len]`.
    /// Computes next-token cross-entropy loss ONLY for positions `t` where `t + 1 >= loss_start_pos`.
    /// Accumulates gradients into `grads` (scaled by `grad_scale`, e.g. `1.0 / accum_steps`).
    /// Returns `(mean_loss, num_active_targets)`.
    pub fn forward_backward(
        &self,
        tokens: &[u16],
        loss_start_pos: usize,
        scratch: &mut TrainScratch,
        grads: &mut Transformer,
        grad_scale: f32,
    ) -> (f32, usize) {
        let seq_len = tokens.len().min(self.cfg.max_seq_len);
        assert!(seq_len >= 2, "Sequence must have at least 2 tokens");
        let n_pos = seq_len - 1; // input positions 0..n_pos predict tokens[1..seq_len]
        let d = self.cfg.d_model;
        let ff = self.cfg.d_ff;
        let n_heads = self.cfg.n_heads;
        let hd = self.cfg.head_dim();
        let attn_scale = 1.0 / (hd as f32).sqrt();
        let vocab = self.cfg.vocab_size;

        // 1. Token embeddings -> x_cur [n_pos, d]
        for t in 0..n_pos {
            let tok = tokens[t] as usize;
            let dst = &mut scratch.x_cur[t * d..(t + 1) * d];
            let src = &self.tok_emb[tok * d..(tok + 1) * d];
            dst.copy_from_slice(src);
        }

        // 2. Transformer layers forward
        for (l_idx, layer) in self.layers.iter().enumerate() {
            let la = &mut scratch.layers[l_idx];
            la.x_in[..n_pos * d].copy_from_slice(&scratch.x_cur[..n_pos * d]);

            // RMSNorm 1
            for t in 0..n_pos {
                let x = &la.x_in[t * d..(t + 1) * d];
                let y = &mut la.xn1[t * d..(t + 1) * d];
                la.inv_rms1[t] = rms_norm_forward(x, &layer.norm1, y);
            }

            // Q, K, V projections
            matmul_nt(&la.xn1[..n_pos * d], &layer.wq, &mut la.q[..n_pos * d], n_pos, d, d);
            matmul_nt(&la.xn1[..n_pos * d], &layer.wk, &mut la.k[..n_pos * d], n_pos, d, d);
            matmul_nt(&la.xn1[..n_pos * d], &layer.wv, &mut la.v[..n_pos * d], n_pos, d, d);

            // Apply RoPE to Q and K
            for t in 0..n_pos {
                self.rope
                    .apply_forward(&mut la.q[t * d..(t + 1) * d], t, n_heads, hd);
                self.rope
                    .apply_forward(&mut la.k[t * d..(t + 1) * d], t, n_heads, hd);
            }

            // Causal Multi-Head Attention
            la.attn_out[..n_pos * d].fill(0.0);
            for h in 0..n_heads {
                let h_off = h * hd;
                let prob_head_base = h * n_pos * n_pos;
                for t in 0..n_pos {
                    let q_t = &la.q[t * d + h_off..t * d + h_off + hd];
                    let p_row = &mut la.attn_probs[prob_head_base + t * n_pos..prob_head_base + t * n_pos + t + 1];

                    let mut max_s = f32::NEG_INFINITY;
                    for s in 0..=t {
                        let k_s = &la.k[s * d + h_off..s * d + h_off + hd];
                        let score = dot(q_t, k_s) * attn_scale;
                        p_row[s] = score;
                        if score > max_s {
                            max_s = score;
                        }
                    }

                    let mut sum_exp = 0.0f32;
                    for s in 0..=t {
                        let e = (p_row[s] - max_s).exp();
                        p_row[s] = e;
                        sum_exp += e;
                    }
                    let inv_sum = 1.0 / sum_exp;
                    for s in 0..=t {
                        p_row[s] *= inv_sum;
                    }

                    let out_t = &mut la.attn_out[t * d + h_off..t * d + h_off + hd];
                    for s in 0..=t {
                        let p = p_row[s];
                        let v_s = &la.v[s * d + h_off..s * d + h_off + hd];
                        axpy(out_t, v_s, p);
                    }
                }
            }

            // Output projection + residual 1
            matmul_nt(
                &la.attn_out[..n_pos * d],
                &layer.wo,
                &mut scratch.tmp_d[..n_pos * d],
                n_pos,
                d,
                d,
            );
            for i in 0..n_pos * d {
                la.x_mid[i] = la.x_in[i] + scratch.tmp_d[i];
            }

            // RMSNorm 2
            for t in 0..n_pos {
                let x = &la.x_mid[t * d..(t + 1) * d];
                let y = &mut la.xn2[t * d..(t + 1) * d];
                la.inv_rms2[t] = rms_norm_forward(x, &layer.norm2, y);
            }

            // SwiGLU MLP: silu(xn2 @ W_gate^T) * (xn2 @ W_up^T) @ W_down^T
            matmul_nt(
                &la.xn2[..n_pos * d],
                &layer.w_gate,
                &mut la.gate[..n_pos * ff],
                n_pos,
                d,
                ff,
            );
            matmul_nt(
                &la.xn2[..n_pos * d],
                &layer.w_up,
                &mut la.up[..n_pos * ff],
                n_pos,
                d,
                ff,
            );
            for i in 0..n_pos * ff {
                let g = la.gate[i];
                let sig = 1.0 / (1.0 + (-g).exp());
                let silu_g = g * sig;
                la.silu_gate[i] = silu_g;
                la.mlp_h[i] = silu_g * la.up[i];
            }
            matmul_nt(
                &la.mlp_h[..n_pos * ff],
                &layer.w_down,
                &mut scratch.tmp_d[..n_pos * d],
                n_pos,
                ff,
                d,
            );

            // Residual 2 -> x_cur
            for i in 0..n_pos * d {
                scratch.x_cur[i] = la.x_mid[i] + scratch.tmp_d[i];
            }
        }

        // 3. Final RMSNorm
        scratch.x_pre_final[..n_pos * d].copy_from_slice(&scratch.x_cur[..n_pos * d]);
        for t in 0..n_pos {
            let x = &scratch.x_pre_final[t * d..(t + 1) * d];
            let y = &mut scratch.x_final[t * d..(t + 1) * d];
            scratch.final_inv_rms[t] = rms_norm_forward(x, &self.final_norm, y);
        }

        // 4. Weight-tied LM Head + Masked Cross-Entropy (fused forward + backward per token to avoid [T, V] allocation!)
        let mut active_targets = 0usize;
        for t in 0..n_pos {
            if t + 1 >= loss_start_pos {
                active_targets += 1;
            }
        }
        if active_targets == 0 {
            return (0.0, 0);
        }

        let inv_active = 1.0 / (active_targets as f32);
        let d_scale = inv_active * grad_scale;
        let mut total_loss = 0.0f32;
        scratch.dx_cur[..n_pos * d].fill(0.0);

        for t in 0..n_pos {
            if t + 1 < loss_start_pos {
                continue;
            }
            let target = tokens[t + 1] as usize;
            let h_t = &scratch.x_final[t * d..(t + 1) * d];
            let logits = &mut scratch.logits[..vocab];

            let mut max_l = f32::NEG_INFINITY;
            for v in 0..vocab {
                let val = dot(h_t, &self.tok_emb[v * d..(v + 1) * d]);
                logits[v] = val;
                if val > max_l {
                    max_l = val;
                }
            }

            let mut sum_exp = 0.0f32;
            for v in 0..vocab {
                let e = (logits[v] - max_l).exp();
                logits[v] = e;
                sum_exp += e;
            }
            let inv_sum = 1.0 / sum_exp;
            let p_target = (logits[target] * inv_sum).max(1e-12);
            total_loss -= p_target.ln();

            // d_logits = (probs - one_hot(target)) * d_scale
            let dh_t = &mut scratch.dx_cur[t * d..(t + 1) * d];
            for v in 0..vocab {
                let mut p = logits[v] * inv_sum;
                if v == target {
                    p -= 1.0;
                }
                let dl = p * d_scale;
                if dl != 0.0 {
                    // dh_t += dl * tok_emb[v]
                    axpy(dh_t, &self.tok_emb[v * d..(v + 1) * d], dl);
                    // d_tok_emb[v] += dl * h_t
                    axpy(&mut grads.tok_emb[v * d..(v + 1) * d], h_t, dl);
                }
            }
        }

        // 5. Final RMSNorm backward: dx_cur -> tmp_d
        scratch.tmp_d[..n_pos * d].fill(0.0);
        for t in 0..n_pos {
            rms_norm_backward(
                &scratch.x_pre_final[t * d..(t + 1) * d],
                &self.final_norm,
                scratch.final_inv_rms[t],
                &scratch.dx_cur[t * d..(t + 1) * d],
                &mut scratch.tmp_d[t * d..(t + 1) * d],
                &mut grads.final_norm,
            );
        }
        scratch.dx_cur[..n_pos * d].copy_from_slice(&scratch.tmp_d[..n_pos * d]);

        // 6. Transformer layers backward (reverse order)
        for l_idx in (0..self.cfg.n_layers).rev() {
            let layer = &self.layers[l_idx];
            let g_layer = &mut grads.layers[l_idx];
            let la = &scratch.layers[l_idx];

            // dx_cur is d(x_out) = d(x_mid + mlp_out)
            // --- MLP backward ---
            // dW_down += dx_cur^T @ mlp_h ; d_mlp_h = dx_cur @ W_down
            matmul_tn_acc(
                &scratch.dx_cur[..n_pos * d],
                &la.mlp_h[..n_pos * ff],
                &mut g_layer.w_down,
                n_pos,
                d,
                ff,
            );
            matmul_nn(
                &scratch.dx_cur[..n_pos * d],
                &layer.w_down,
                &mut scratch.d_mlp_h[..n_pos * ff],
                n_pos,
                d,
                ff,
            );

            // SwiGLU activation backward
            for i in 0..n_pos * ff {
                let dh = scratch.d_mlp_h[i];
                let g = la.gate[i];
                let sig = 1.0 / (1.0 + (-g).exp());
                let silu_grad = sig * (1.0 + g * (1.0 - sig));
                scratch.d_up[i] = dh * la.silu_gate[i];
                scratch.d_gate[i] = dh * la.up[i] * silu_grad;
            }

            // dW_gate, dW_up, d_xn2
            matmul_tn_acc(
                &scratch.d_gate[..n_pos * ff],
                &la.xn2[..n_pos * d],
                &mut g_layer.w_gate,
                n_pos,
                ff,
                d,
            );
            matmul_tn_acc(
                &scratch.d_up[..n_pos * ff],
                &la.xn2[..n_pos * d],
                &mut g_layer.w_up,
                n_pos,
                ff,
                d,
            );
            matmul_nn(
                &scratch.d_gate[..n_pos * ff],
                &layer.w_gate,
                &mut scratch.tmp_d[..n_pos * d],
                n_pos,
                ff,
                d,
            );
            matmul_nn_acc(
                &scratch.d_up[..n_pos * ff],
                &layer.w_up,
                &mut scratch.tmp_d[..n_pos * d],
                n_pos,
                ff,
                d,
            );

            // RMSNorm 2 backward + add residual dx_cur -> d_x_mid (stored in dx_cur)
            for t in 0..n_pos {
                let mut dx_norm = [0.0f32; 512]; // stack fast-path for d <= 512
                if d <= 512 {
                    rms_norm_backward(
                        &la.x_mid[t * d..(t + 1) * d],
                        &layer.norm2,
                        la.inv_rms2[t],
                        &scratch.tmp_d[t * d..(t + 1) * d],
                        &mut dx_norm[..d],
                        &mut g_layer.norm2,
                    );
                    for i in 0..d {
                        scratch.dx_cur[t * d + i] += dx_norm[i];
                    }
                } else {
                    let mut v = vec![0.0f32; d];
                    rms_norm_backward(
                        &la.x_mid[t * d..(t + 1) * d],
                        &layer.norm2,
                        la.inv_rms2[t],
                        &scratch.tmp_d[t * d..(t + 1) * d],
                        &mut v,
                        &mut g_layer.norm2,
                    );
                    for i in 0..d {
                        scratch.dx_cur[t * d + i] += v[i];
                    }
                }
            }

            // --- Attention backward ---
            // dx_cur is now d(x_mid) = d(x_in + wo_out)
            matmul_tn_acc(
                &scratch.dx_cur[..n_pos * d],
                &la.attn_out[..n_pos * d],
                &mut g_layer.wo,
                n_pos,
                d,
                d,
            );
            matmul_nn(
                &scratch.dx_cur[..n_pos * d],
                &layer.wo,
                &mut scratch.tmp_d[..n_pos * d], // d_attn_out
                n_pos,
                d,
                d,
            );

            scratch.dq[..n_pos * d].fill(0.0);
            scratch.dk[..n_pos * d].fill(0.0);
            scratch.dv[..n_pos * d].fill(0.0);

            for h in 0..n_heads {
                let h_off = h * hd;
                let prob_head_base = h * n_pos * n_pos;
                for t in 0..n_pos {
                    let d_ctx = &scratch.tmp_d[t * d + h_off..t * d + h_off + hd];
                    let p_row = &la.attn_probs[prob_head_base + t * n_pos..prob_head_base + t * n_pos + t + 1];

                    // d_prob[s] = dot(d_ctx, v[s]), and dv[s] += p[s] * d_ctx
                    let mut dot_p = 0.0f32;
                    for s in 0..=t {
                        let p = p_row[s];
                        let v_s = &la.v[s * d + h_off..s * d + h_off + hd];
                        let dp = dot(d_ctx, v_s);
                        scratch.d_probs[s] = dp;
                        dot_p += p * dp;
                        axpy(&mut scratch.dv[s * d + h_off..s * d + h_off + hd], d_ctx, p);
                    }

                    // Softmax backward & Q/K grads
                    let q_t = &la.q[t * d + h_off..t * d + h_off + hd];
                    for s in 0..=t {
                        let d_score = p_row[s] * (scratch.d_probs[s] - dot_p) * attn_scale;
                        let k_s = &la.k[s * d + h_off..s * d + h_off + hd];
                        axpy(&mut scratch.dq[t * d + h_off..t * d + h_off + hd], k_s, d_score);
                        axpy(&mut scratch.dk[s * d + h_off..s * d + h_off + hd], q_t, d_score);
                    }
                }
            }

            // RoPE backward on dQ and dK
            for t in 0..n_pos {
                self.rope
                    .apply_backward(&mut scratch.dq[t * d..(t + 1) * d], t, n_heads, hd);
                self.rope
                    .apply_backward(&mut scratch.dk[t * d..(t + 1) * d], t, n_heads, hd);
            }

            // Q, K, V weight grads & d_xn1
            matmul_tn_acc(&scratch.dq[..n_pos * d], &la.xn1[..n_pos * d], &mut g_layer.wq, n_pos, d, d);
            matmul_tn_acc(&scratch.dk[..n_pos * d], &la.xn1[..n_pos * d], &mut g_layer.wk, n_pos, d, d);
            matmul_tn_acc(&scratch.dv[..n_pos * d], &la.xn1[..n_pos * d], &mut g_layer.wv, n_pos, d, d);

            matmul_nn(&scratch.dq[..n_pos * d], &layer.wq, &mut scratch.tmp_d[..n_pos * d], n_pos, d, d);
            matmul_nn_acc(&scratch.dk[..n_pos * d], &layer.wk, &mut scratch.tmp_d[..n_pos * d], n_pos, d, d);
            matmul_nn_acc(&scratch.dv[..n_pos * d], &layer.wv, &mut scratch.tmp_d[..n_pos * d], n_pos, d, d);

            // RMSNorm 1 backward + residual -> dx_cur (which becomes d(x_in))
            for t in 0..n_pos {
                let mut dx_norm = [0.0f32; 512];
                if d <= 512 {
                    rms_norm_backward(
                        &la.x_in[t * d..(t + 1) * d],
                        &layer.norm1,
                        la.inv_rms1[t],
                        &scratch.tmp_d[t * d..(t + 1) * d],
                        &mut dx_norm[..d],
                        &mut g_layer.norm1,
                    );
                    for i in 0..d {
                        scratch.dx_cur[t * d + i] += dx_norm[i];
                    }
                } else {
                    let mut v = vec![0.0f32; d];
                    rms_norm_backward(
                        &la.x_in[t * d..(t + 1) * d],
                        &layer.norm1,
                        la.inv_rms1[t],
                        &scratch.tmp_d[t * d..(t + 1) * d],
                        &mut v,
                        &mut g_layer.norm1,
                    );
                    for i in 0..d {
                        scratch.dx_cur[t * d + i] += v[i];
                    }
                }
            }
        }

        // 7. Input embedding backward
        for t in 0..n_pos {
            let tok = tokens[t] as usize;
            let dst = &mut grads.tok_emb[tok * d..(tok + 1) * d];
            let src = &scratch.dx_cur[t * d..(t + 1) * d];
            for i in 0..d {
                dst[i] += src[i];
            }
        }

        (total_loss * inv_active, active_targets)
    }

    /// Single-token KV-cached forward pass for fast low-memory inference.
    /// Returns logits `[vocab_size]` written into `cache.logits`.
    pub fn forward_token<'a>(&self, token: u16, pos: usize, cache: &'a mut KvCache) -> &'a [f32] {
        let d = self.cfg.d_model;
        let ff = self.cfg.d_ff;
        let n_heads = self.cfg.n_heads;
        let hd = self.cfg.head_dim();
        let attn_scale = 1.0 / (hd as f32).sqrt();
        let vocab = self.cfg.vocab_size;

        let tok = token as usize;
        cache.x.copy_from_slice(&self.tok_emb[tok * d..(tok + 1) * d]);

        for (l_idx, layer) in self.layers.iter().enumerate() {
            rms_norm_forward(&cache.x, &layer.norm1, &mut cache.xn);

            matvec(&layer.wq, &cache.xn, &mut cache.q, d, d);
            let k_dst = &mut cache.k_cache[l_idx][pos * d..(pos + 1) * d];
            matvec(&layer.wk, &cache.xn, k_dst, d, d);
            let v_dst = &mut cache.v_cache[l_idx][pos * d..(pos + 1) * d];
            matvec(&layer.wv, &cache.xn, v_dst, d, d);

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

            matvec(&layer.wo, &cache.attn_out, &mut cache.tmp, d, d);
            for i in 0..d {
                cache.x[i] += cache.tmp[i];
            }

            rms_norm_forward(&cache.x, &layer.norm2, &mut cache.xn);
            matvec(&layer.w_gate, &cache.xn, &mut cache.gate, ff, d);
            matvec(&layer.w_up, &cache.xn, &mut cache.up, ff, d);
            for i in 0..ff {
                let g = cache.gate[i];
                let sig = 1.0 / (1.0 + (-g).exp());
                cache.gate[i] = g * sig * cache.up[i];
            }
            matvec(&layer.w_down, &cache.gate, &mut cache.tmp, d, ff);
            for i in 0..d {
                cache.x[i] += cache.tmp[i];
            }
        }

        rms_norm_forward(&cache.x, &self.final_norm, &mut cache.xn);
        matvec(&self.tok_emb, &cache.xn, &mut cache.logits, vocab, d);
        &cache.logits
    }

    pub fn write_weights<W: Write>(&self, w: &mut W) -> io::Result<()> {
        write_f32_slice(w, &self.tok_emb)?;
        for l in &self.layers {
            for s in l.slices() {
                write_f32_slice(w, s)?;
            }
        }
        write_f32_slice(w, &self.final_norm)?;
        Ok(())
    }

    pub fn read_weights<R: Read>(cfg: ModelConfig, r: &mut R) -> io::Result<Self> {
        let mut model = Self::zeros_like(&cfg);
        read_f32_slice(r, &mut model.tok_emb)?;
        for l in &mut model.layers {
            for s in l.slices_mut() {
                read_f32_slice(r, s)?;
            }
        }
        read_f32_slice(r, &mut model.final_norm)?;
        Ok(model)
    }
}

/// Pre-allocated activation buffers for one layer (zero allocations per step).
pub struct LayerActivations {
    pub x_in: Vec<f32>,
    pub xn1: Vec<f32>,
    pub inv_rms1: Vec<f32>,
    pub q: Vec<f32>,
    pub k: Vec<f32>,
    pub v: Vec<f32>,
    pub attn_probs: Vec<f32>,
    pub attn_out: Vec<f32>,
    pub x_mid: Vec<f32>,
    pub xn2: Vec<f32>,
    pub inv_rms2: Vec<f32>,
    pub gate: Vec<f32>,
    pub up: Vec<f32>,
    pub silu_gate: Vec<f32>,
    pub mlp_h: Vec<f32>,
}

impl LayerActivations {
    pub fn new(cfg: &ModelConfig) -> Self {
        let t = cfg.max_seq_len;
        let d = cfg.d_model;
        let ff = cfg.d_ff;
        let h = cfg.n_heads;
        Self {
            x_in: vec![0.0; t * d],
            xn1: vec![0.0; t * d],
            inv_rms1: vec![0.0; t],
            q: vec![0.0; t * d],
            k: vec![0.0; t * d],
            v: vec![0.0; t * d],
            attn_probs: vec![0.0; h * t * t],
            attn_out: vec![0.0; t * d],
            x_mid: vec![0.0; t * d],
            xn2: vec![0.0; t * d],
            inv_rms2: vec![0.0; t],
            gate: vec![0.0; t * ff],
            up: vec![0.0; t * ff],
            silu_gate: vec![0.0; t * ff],
            mlp_h: vec![0.0; t * ff],
        }
    }
}

/// Reusable training scratchpad (allocated once, reused for all steps).
pub struct TrainScratch {
    pub layers: Vec<LayerActivations>,
    pub x_cur: Vec<f32>,
    pub x_pre_final: Vec<f32>,
    pub x_final: Vec<f32>,
    pub final_inv_rms: Vec<f32>,
    pub logits: Vec<f32>,
    pub dx_cur: Vec<f32>,
    pub tmp_d: Vec<f32>,
    pub dq: Vec<f32>,
    pub dk: Vec<f32>,
    pub dv: Vec<f32>,
    pub d_probs: Vec<f32>,
    pub d_mlp_h: Vec<f32>,
    pub d_gate: Vec<f32>,
    pub d_up: Vec<f32>,
}

impl TrainScratch {
    pub fn new(cfg: &ModelConfig) -> Self {
        let t = cfg.max_seq_len;
        let d = cfg.d_model;
        let ff = cfg.d_ff;
        Self {
            layers: (0..cfg.n_layers)
                .map(|_| LayerActivations::new(cfg))
                .collect(),
            x_cur: vec![0.0; t * d],
            x_pre_final: vec![0.0; t * d],
            x_final: vec![0.0; t * d],
            final_inv_rms: vec![0.0; t],
            logits: vec![0.0; cfg.vocab_size],
            dx_cur: vec![0.0; t * d],
            tmp_d: vec![0.0; t * d],
            dq: vec![0.0; t * d],
            dk: vec![0.0; t * d],
            dv: vec![0.0; t * d],
            d_probs: vec![0.0; t],
            d_mlp_h: vec![0.0; t * ff],
            d_gate: vec![0.0; t * ff],
            d_up: vec![0.0; t * ff],
        }
    }
}

/// KV-Cache + scratch buffers for single-token autoregressive inference.
pub struct KvCache {
    pub k_cache: Vec<Vec<f32>>,
    pub v_cache: Vec<Vec<f32>>,
    pub x: Vec<f32>,
    pub xn: Vec<f32>,
    pub q: Vec<f32>,
    pub attn_out: Vec<f32>,
    pub tmp: Vec<f32>,
    pub gate: Vec<f32>,
    pub up: Vec<f32>,
    pub scores: Vec<f32>,
    pub logits: Vec<f32>,
}

impl KvCache {
    pub fn new(cfg: &ModelConfig) -> Self {
        let t = cfg.max_seq_len;
        let d = cfg.d_model;
        let ff = cfg.d_ff;
        Self {
            k_cache: (0..cfg.n_layers).map(|_| vec![0.0; t * d]).collect(),
            v_cache: (0..cfg.n_layers).map(|_| vec![0.0; t * d]).collect(),
            x: vec![0.0; d],
            xn: vec![0.0; d],
            q: vec![0.0; d],
            attn_out: vec![0.0; d],
            tmp: vec![0.0; d],
            gate: vec![0.0; ff],
            up: vec![0.0; ff],
            scores: vec![0.0; t],
            logits: vec![0.0; cfg.vocab_size],
        }
    }
}

// ============================================================================
// Math kernels (LLVM auto-vectorization friendly)
// ============================================================================

#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = 0.0f32;
    for i in 0..a.len() {
        sum += a[i] * b[i];
    }
    sum
}

#[inline]
pub fn axpy(dst: &mut [f32], src: &[f32], alpha: f32) {
    for i in 0..dst.len() {
        dst[i] += alpha * src[i];
    }
}

#[inline]
pub fn rms_norm_forward(x: &[f32], g: &[f32], y: &mut [f32]) -> f32 {
    let mut ss = 0.0f32;
    for &v in x {
        ss += v * v;
    }
    let inv_rms = 1.0 / (ss / (x.len() as f32) + RMS_EPS).sqrt();
    for i in 0..x.len() {
        y[i] = x[i] * inv_rms * g[i];
    }
    inv_rms
}

#[inline]
pub fn rms_norm_backward(
    x: &[f32],
    g: &[f32],
    inv_rms: f32,
    dy: &[f32],
    dx: &mut [f32],
    dg: &mut [f32],
) {
    let n = x.len() as f32;
    let mut dot_ux = 0.0f32;
    for i in 0..x.len() {
        dg[i] += dy[i] * x[i] * inv_rms;
        dot_ux += (dy[i] * g[i]) * x[i];
    }
    let scale = (dot_ux / n) * inv_rms * inv_rms;
    for i in 0..x.len() {
        dx[i] = (dy[i] * g[i] - x[i] * scale) * inv_rms;
    }
}

fn num_threads() -> usize {
    static THREADS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *THREADS.get_or_init(|| {
        std::thread::available_parallelism()
            .map(|n| n.get().min(8))
            .unwrap_or(1)
    })
}

/// `out[m, n] = a[m, k] @ b[n, k]^T`
#[inline]
pub fn matmul_nt(a: &[f32], b: &[f32], out: &mut [f32], m: usize, k: usize, n: usize) {
    let nt = num_threads();
    if nt > 1 && m >= 4 && m * n * k >= 131_072 {
        let rows_per_chunk = (m + nt - 1) / nt;
        std::thread::scope(|s| {
            for (c_idx, out_chunk) in out.chunks_mut(rows_per_chunk * n).enumerate() {
                let row_start = c_idx * rows_per_chunk;
                let chunk_m = out_chunk.len() / n;
                let a_chunk = &a[row_start * k..(row_start + chunk_m) * k];
                s.spawn(move || {
                    for i in 0..chunk_m {
                        let a_row = &a_chunk[i * k..(i + 1) * k];
                        let out_row = &mut out_chunk[i * n..(i + 1) * n];
                        for j in 0..n {
                            let b_row = &b[j * k..(j + 1) * k];
                            out_row[j] = dot(a_row, b_row);
                        }
                    }
                });
            }
        });
        return;
    }
    for i in 0..m {
        let a_row = &a[i * k..(i + 1) * k];
        let out_row = &mut out[i * n..(i + 1) * n];
        for j in 0..n {
            let b_row = &b[j * k..(j + 1) * k];
            out_row[j] = dot(a_row, b_row);
        }
    }
}

/// `out[m, n] = a[m, k] @ b[k, n]`
#[inline]
pub fn matmul_nn(a: &[f32], b: &[f32], out: &mut [f32], m: usize, k: usize, n: usize) {
    out[..m * n].fill(0.0);
    matmul_nn_acc(a, b, out, m, k, n);
}

/// `out[m, n] += a[m, k] @ b[k, n]`
#[inline]
pub fn matmul_nn_acc(a: &[f32], b: &[f32], out: &mut [f32], m: usize, k: usize, n: usize) {
    let nt = num_threads();
    if nt > 1 && m >= 4 && m * n * k >= 131_072 {
        let rows_per_chunk = (m + nt - 1) / nt;
        std::thread::scope(|s| {
            for (c_idx, out_chunk) in out.chunks_mut(rows_per_chunk * n).enumerate() {
                let row_start = c_idx * rows_per_chunk;
                let chunk_m = out_chunk.len() / n;
                let a_chunk = &a[row_start * k..(row_start + chunk_m) * k];
                s.spawn(move || {
                    for i in 0..chunk_m {
                        let a_row = &a_chunk[i * k..(i + 1) * k];
                        let out_row = &mut out_chunk[i * n..(i + 1) * n];
                        for p in 0..k {
                            let a_ip = a_row[p];
                            if a_ip != 0.0 {
                                let b_row = &b[p * n..(p + 1) * n];
                                axpy(out_row, b_row, a_ip);
                            }
                        }
                    }
                });
            }
        });
        return;
    }
    for i in 0..m {
        let a_row = &a[i * k..(i + 1) * k];
        let out_row = &mut out[i * n..(i + 1) * n];
        for p in 0..k {
            let a_ip = a_row[p];
            if a_ip != 0.0 {
                let b_row = &b[p * n..(p + 1) * n];
                axpy(out_row, b_row, a_ip);
            }
        }
    }
}

/// `out[n1, n2] += a[m, n1]^T @ b[m, n2]`
#[inline]
pub fn matmul_tn_acc(a: &[f32], b: &[f32], out: &mut [f32], m: usize, n1: usize, n2: usize) {
    let nt = num_threads();
    if nt > 1 && n1 >= 16 && m * n1 * n2 >= 131_072 {
        let rows_per_chunk = (n1 + nt - 1) / nt;
        std::thread::scope(|s| {
            for (c_idx, out_chunk) in out.chunks_mut(rows_per_chunk * n2).enumerate() {
                let i_start = c_idx * rows_per_chunk;
                let chunk_n1 = out_chunk.len() / n2;
                s.spawn(move || {
                    for t in 0..m {
                        let a_row = &a[t * n1 + i_start..t * n1 + i_start + chunk_n1];
                        let b_row = &b[t * n2..(t + 1) * n2];
                        for i in 0..chunk_n1 {
                            let a_ti = a_row[i];
                            if a_ti != 0.0 {
                                let out_row = &mut out_chunk[i * n2..(i + 1) * n2];
                                axpy(out_row, b_row, a_ti);
                            }
                        }
                    }
                });
            }
        });
        return;
    }
    for t in 0..m {
        let a_row = &a[t * n1..(t + 1) * n1];
        let b_row = &b[t * n2..(t + 1) * n2];
        for i in 0..n1 {
            let a_ti = a_row[i];
            if a_ti != 0.0 {
                let out_row = &mut out[i * n2..(i + 1) * n2];
                axpy(out_row, b_row, a_ti);
            }
        }
    }
}

/// `out[rows] = w[rows, cols] @ x[cols]`
#[inline]
pub fn matvec(w: &[f32], x: &[f32], out: &mut [f32], rows: usize, cols: usize) {
    for r in 0..rows {
        out[r] = dot(&w[r * cols..(r + 1) * cols], x);
    }
}

pub fn write_f32_slice<W: Write>(w: &mut W, data: &[f32]) -> io::Result<()> {
    for &v in data {
        w.write_all(&v.to_le_bytes())?;
    }
    Ok(())
}

pub fn read_f32_slice<R: Read>(r: &mut R, data: &mut [f32]) -> io::Result<()> {
    let mut buf = [0u8; 4];
    for v in data.iter_mut() {
        r.read_exact(&mut buf)?;
        *v = f32::from_le_bytes(buf);
    }
    Ok(())
}
