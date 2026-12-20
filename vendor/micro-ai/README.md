# `micro-ai` — Zero-Dependency Low-Memory Rust Trainer & Inference Engine

A pure-Rust (zero external dependencies) micro-transformer trainer, byte-level BPE tokenizer, and Int8 (`Q8`) KV-cached inference engine built for **small, low-memory computers** and **inbuilt AIEP app integration**.

## Architecture
- **Decoder-only Transformer**: RMSNorm, RoPE (Rotary Positional Embeddings), Causal Multi-Head Self-Attention, SwiGLU MLP, and weight-tied embeddings/LM head.
- **Low-Memory Training**: Pre-allocated reusable `TrainScratch` (zero heap allocations per step), fused per-token cross-entropy backward (no `[T, V]` logit matrix allocation), target-only loss masking (trains strictly on the AIEP JSON response after `<sep>`), gradient accumulation, and AdamW with cosine LR schedule.
- **Embedded Inference**: Per-row symmetric Int8 (`Q8`) quantization + KV-cache in a single self-contained `.mai` binary file (config + BPE tokenizer + weights).

## Presets & RAM Footprints

| Preset | Params | Train RAM (F32 + AdamW + scratch) | Embedded Q8 Inference RAM (weights + KV) |
|---|---:|---:|---:|
| `nano` | ~140K | ~5 MB | ~336 KB |
| `micro` | ~1.0M | ~25 MB | ~1.5 MB |
| `mini` | ~5.1M | ~95 MB | ~6.5 MB |
| `small` | ~14.5M | ~240 MB | ~17 MB |

## Quick Start

```bash
# Build & test (100% offline, zero crates)
RUSTC_WRAPPER="" cargo test --release
RUSTC_WRAPPER="" cargo build --release

# 1. Generate synthetic PhotoCraft AI (pcai) prompt -> AIEP JSON dataset
micro-ai gen-pcai-data --out pcai_data.tsv --count 2500

# 2. Train a nano model (~5 MB RAM, ~8 seconds on CPU)
micro-ai train --data pcai_data.tsv --preset nano --steps 1000 --grad-accum 8 --lr 0.004 --out pcai_nano.mai

# 3. Quantize to Int8 (Q8) for inbuilt app embedding (~146 KB file)
micro-ai quantize --in pcai_nano.mai --out pcai_nano_q8.mai

# 4. Run sub-millisecond inference
micro-ai infer --model pcai_nano_q8.mai --prompt "add gaussian blur radius 8"
```

## Embedding Directly in Any Rust AIEP App

Add `micro-ai = { path = "../ai_train/micro-ai" }` to your `Cargo.toml`:

```rust
use micro_ai::MicroAi;

let ai = MicroAi::load("pcai_nano_q8.mai")?;
let aiep_json = ai.complete("vertical gradient from navy to gold", 96, 0.0);
```

## Training on Your Own App's AIEP Commands

Create a tab-separated file (`prompt<TAB>aiep_json`, one example per line) and run:

```bash
micro-ai train --data my_app.tsv --preset micro --steps 1500 --out my_app.mai
```
