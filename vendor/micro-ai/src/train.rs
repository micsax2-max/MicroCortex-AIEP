use std::time::Instant;

use crate::model::{MemoryReport, ModelConfig, TrainScratch, Transformer};
use crate::rng::Rng;
use crate::tokenizer::Tokenizer;

#[derive(Clone, Debug)]
pub struct TrainConfig {
    pub steps: usize,
    pub grad_accum: usize,
    pub lr: f32,
    pub min_lr: f32,
    pub warmup_steps: usize,
    pub weight_decay: f32,
    pub grad_clip: f32,
    pub seed: u64,
    pub log_every: usize,
}

impl Default for TrainConfig {
    fn default() -> Self {
        Self {
            steps: 500,
            grad_accum: 8,
            lr: 3e-3,
            min_lr: 3e-4,
            warmup_steps: 40,
            weight_decay: 0.01,
            grad_clip: 1.0,
            seed: 42,
            log_every: 50,
        }
    }
}

/// Pre-tokenized training sample `(tokens, response_start)`.
#[derive(Clone, Debug)]
pub struct TokenizedSample {
    pub tokens: Vec<u16>,
    pub response_start: usize,
}

pub struct AdamW {
    pub m: Transformer,
    pub v: Transformer,
    pub step: usize,
    pub beta1: f32,
    pub beta2: f32,
    pub eps: f32,
}

impl AdamW {
    pub fn new(cfg: &ModelConfig) -> Self {
        Self {
            m: Transformer::zeros_like(cfg),
            v: Transformer::zeros_like(cfg),
            step: 0,
            beta1: 0.9,
            beta2: 0.999,
            eps: 1e-8,
        }
    }

    pub fn update(&mut self, model: &mut Transformer, grads: &Transformer, lr: f32, wd: f32) {
        self.step += 1;
        let t = self.step as i32;
        let bc1 = 1.0 - self.beta1.powi(t);
        let bc2 = 1.0 - self.beta2.powi(t);
        let b1 = self.beta1;
        let b2 = self.beta2;
        let eps = self.eps;

        let update_tensor = |w: &mut [f32], g: &[f32], m: &mut [f32], v: &mut [f32], decay: bool| {
            let decay_mult = if decay { 1.0 - lr * wd } else { 1.0 };
            for i in 0..w.len() {
                let gi = g[i];
                let mi = b1 * m[i] + (1.0 - b1) * gi;
                let vi = b2 * v[i] + (1.0 - b2) * gi * gi;
                m[i] = mi;
                v[i] = vi;
                let m_hat = mi / bc1;
                let v_hat = vi / bc2;
                w[i] = w[i] * decay_mult - lr * m_hat / (v_hat.sqrt() + eps);
            }
        };

        update_tensor(
            &mut model.tok_emb,
            &grads.tok_emb,
            &mut self.m.tok_emb,
            &mut self.v.tok_emb,
            false,
        );
        for l in 0..model.layers.len() {
            let lw = &mut model.layers[l];
            let lg = &grads.layers[l];
            let lm = &mut self.m.layers[l];
            let lv = &mut self.v.layers[l];
            update_tensor(&mut lw.norm1, &lg.norm1, &mut lm.norm1, &mut lv.norm1, false);
            update_tensor(&mut lw.wq, &lg.wq, &mut lm.wq, &mut lv.wq, true);
            update_tensor(&mut lw.wk, &lg.wk, &mut lm.wk, &mut lv.wk, true);
            update_tensor(&mut lw.wv, &lg.wv, &mut lm.wv, &mut lv.wv, true);
            update_tensor(&mut lw.wo, &lg.wo, &mut lm.wo, &mut lv.wo, true);
            update_tensor(&mut lw.norm2, &lg.norm2, &mut lm.norm2, &mut lv.norm2, false);
            update_tensor(&mut lw.w_gate, &lg.w_gate, &mut lm.w_gate, &mut lv.w_gate, true);
            update_tensor(&mut lw.w_up, &lg.w_up, &mut lm.w_up, &mut lv.w_up, true);
            update_tensor(&mut lw.w_down, &lg.w_down, &mut lm.w_down, &mut lv.w_down, true);
        }
        update_tensor(
            &mut model.final_norm,
            &grads.final_norm,
            &mut self.m.final_norm,
            &mut self.v.final_norm,
            false,
        );
    }
}

pub fn cosine_lr(step: usize, cfg: &TrainConfig) -> f32 {
    if step < cfg.warmup_steps && cfg.warmup_steps > 0 {
        return cfg.lr * ((step + 1) as f32 / cfg.warmup_steps as f32);
    }
    if step >= cfg.steps {
        return cfg.min_lr;
    }
    let progress = (step - cfg.warmup_steps) as f32
        / (cfg.steps.saturating_sub(cfg.warmup_steps).max(1)) as f32;
    let cos = 0.5 * (1.0 + (std::f32::consts::PI * progress).cos());
    cfg.min_lr + (cfg.lr - cfg.min_lr) * cos
}

/// Tokenize `(prompt, response)` pairs and filter any that do not fit or have no response tokens.
pub fn prepare_samples(
    pairs: &[(String, String)],
    tokenizer: &Tokenizer,
    max_seq_len: usize,
) -> Vec<TokenizedSample> {
    let mut out = Vec::with_capacity(pairs.len());
    for (p, r) in pairs {
        let (mut tokens, response_start) = tokenizer.encode_pair(p, r);
        if tokens.len() > max_seq_len {
            tokens.truncate(max_seq_len);
        }
        if tokens.len() > response_start && tokens.len() >= 2 {
            out.push(TokenizedSample {
                tokens,
                response_start,
            });
        }
    }
    out
}

/// Run the low-memory training loop on CPU using gradient accumulation and a fixed scratchpad.
pub fn train_model(
    model: &mut Transformer,
    samples: &[TokenizedSample],
    tcfg: &TrainConfig,
    verbose: bool,
) -> f32 {
    assert!(!samples.is_empty(), "Dataset cannot be empty");
    let mem = model.cfg.memory_report();
    if verbose {
        eprintln!(
            "[micro-ai] params={} | weights={} | grads={} | adam={} | scratch={} | total_train_ram={}",
            mem.params,
            MemoryReport::format_bytes(mem.weights_f32),
            MemoryReport::format_bytes(mem.grads_f32),
            MemoryReport::format_bytes(mem.adam_state),
            MemoryReport::format_bytes(mem.scratch_bytes),
            MemoryReport::format_bytes(mem.total_train_bytes),
        );
        eprintln!(
            "[micro-ai] Q8 embedded inference footprint (weights + KV cache): {}",
            MemoryReport::format_bytes(mem.q8_inference_bytes),
        );
    }

    let mut scratch = TrainScratch::new(&model.cfg);
    let mut grads = Transformer::zeros_like(&model.cfg);
    let mut opt = AdamW::new(&model.cfg);
    let mut rng = Rng::new(tcfg.seed);

    let mut order: Vec<usize> = (0..samples.len()).collect();
    rng.shuffle(&mut order);
    let mut cursor = 0usize;

    let accum = tcfg.grad_accum.max(1);
    let grad_scale = 1.0 / (accum as f32);
    let mut ema_loss = 0.0f32;
    let start_time = Instant::now();
    let mut total_tokens = 0usize;

    for step in 0..tcfg.steps {
        grads.zero_out();
        let mut step_loss = 0.0f32;

        for _ in 0..accum {
            if cursor >= order.len() {
                rng.shuffle(&mut order);
                cursor = 0;
            }
            let sample = &samples[order[cursor]];
            cursor += 1;

            let (loss, active_toks) = model.forward_backward(
                &sample.tokens,
                sample.response_start,
                &mut scratch,
                &mut grads,
                grad_scale,
            );
            step_loss += loss * grad_scale;
            total_tokens += active_toks;
        }

        // Gradient norm clipping
        if tcfg.grad_clip > 0.0 {
            let norm = grads.grad_l2_norm();
            if norm > tcfg.grad_clip && norm.is_finite() {
                grads.scale_in_place(tcfg.grad_clip / norm);
            }
        }

        let lr = cosine_lr(step, tcfg);
        opt.update(model, &grads, lr, tcfg.weight_decay);

        ema_loss = if step == 0 {
            step_loss
        } else {
            0.9 * ema_loss + 0.1 * step_loss
        };

        if verbose && (step == 0 || (step + 1) % tcfg.log_every == 0 || step + 1 == tcfg.steps) {
            let elapsed = start_time.elapsed().as_secs_f32().max(1e-4);
            let tok_s = total_tokens as f32 / elapsed;
            eprintln!(
                "step {:>4}/{} | loss={:.4} (ema={:.4}) | lr={:.5} | {:.0} target-tok/s",
                step + 1,
                tcfg.steps,
                step_loss,
                ema_loss,
                lr,
                tok_s
            );
        }
    }

    ema_loss
}
