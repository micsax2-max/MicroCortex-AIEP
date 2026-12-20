use std::env;
use std::process;
use std::time::Instant;

use micro_ai::conductor_data::generate_conductor_dataset;
use micro_ai::dataset::{generate_pcai_dataset, load_tsv, save_tsv};
use micro_ai::editor_data::generate_editor_dataset;
use micro_ai::midi_extract::extract_midi_dataset;
use micro_ai::model::{MemoryReport, ModelConfig, Transformer};
use micro_ai::quant::{MicroAi, ModelWeights, QuantizedTransformer};
use micro_ai::rng::Rng;
use micro_ai::tokenizer::Tokenizer;
use micro_ai::train::{prepare_samples, train_model, TrainConfig};
use micro_ai::violin_audio_extract::extract_violin_audio_dataset;
use micro_ai::violin_data::generate_violin_dataset;

fn usage() {
    eprintln!(
        r#"micro-ai — Zero-dependency low-memory pure-Rust micro-transformer trainer & inference engine

USAGE:
  micro-ai gen-pcai-data --out <file.tsv> [--count 25000] [--val-out <val.tsv>] [--val-count 300] [--seed 42]
  micro-ai gen-editor-data --out <file.tsv> [--count 15000] [--val-out <val.tsv>] [--val-count 300] [--seed 42]
  micro-ai gen-conductor-data --out <file.tsv> [--count 12000] [--val-out <val.tsv>] [--val-count 300] [--seed 42]
  micro-ai gen-violin-data --out <file.tsv> [--count 15000] [--val-out <val.tsv>] [--val-count 300] [--seed 42]
  micro-ai extract-violin-audio --dir <wav_dir_or_file> --out <train.tsv> [--style <name>] [--max-real 10000] [--blend-synthetic 10000] [--val-out <val.tsv>] [--val-count 300] [--seed 42]
  micro-ai extract-midi-data --dir <midi_dir> --out <train.tsv> [--max-real 10000] [--blend-synthetic 10000] [--val-out <val.tsv>] [--val-count 300] [--seed 42]
  micro-ai train --data <file.tsv> --out <model.mai> [OPTIONS]
  micro-ai quantize --in <model.mai> --out <model_q8.mai>
  micro-ai infer --model <model.mai> --prompt "<text>" [--max-tokens 96] [--temp 0.0]
  micro-ai eval --model <model.mai> --data <val.tsv> [--limit 200]
  micro-ai inspect --model <model.mai>
  micro-ai bench --model <model.mai> [--prompt "add gaussian blur radius 8"] [--runs 20]

TRAIN OPTIONS:
  --preset <nano|micro|mini|10m|small> Model size preset (default: nano)
  --resume <model.mai>               Resume training from an existing F32 .mai checkpoint
  --steps <N>                        Optimizer steps (default: 600)
  --grad-accum <N>                   Gradient accumulation micro-batches (default: 8)
  --lr <F>                           Peak learning rate (default: 0.003)
  --vocab <N>                        Target BPE vocabulary size (default: preset)
  --seed <N>                         Random seed (default: 42)
  --log-every <N>                    Log interval in steps (default: 50)
"#
    );
}

fn get_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        usage();
        process::exit(1);
    }

    match args[1].as_str() {
        "extract-midi-data" => {
            let dir = get_arg(&args, "--dir").unwrap_or_else(|| {
                eprintln!("Error: --dir <midi_dir> is required");
                process::exit(1);
            });
            let out = get_arg(&args, "--out").unwrap_or_else(|| "conductor_hybrid_train.tsv".into());
            let max_real: usize = get_arg(&args, "--max-real")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10000);
            let blend_synth: usize = get_arg(&args, "--blend-synthetic")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10000);
            let seed: u64 = get_arg(&args, "--seed")
                .and_then(|s| s.parse().ok())
                .unwrap_or(42);

            let t0 = Instant::now();
            let (mut real_pairs, stats) =
                extract_midi_dataset(std::path::Path::new(&dir), max_real, seed);
            println!(
                "Scanned {} MIDI files ({} parsed) -> extracted {} real performance excerpts in {:.2}s",
                stats.files_scanned,
                stats.files_parsed,
                stats.excerpts_extracted,
                t0.elapsed().as_secs_f64()
            );

            let val_count: usize = get_arg(&args, "--val-count")
                .and_then(|s| s.parse().ok())
                .unwrap_or(300);
            let real_val_n = (val_count / 2).min(real_pairs.len() / 5);
            let mut val_pairs: Vec<(String, String)> =
                real_pairs.split_off(real_pairs.len().saturating_sub(real_val_n));

            let mut all_train = real_pairs;
            if blend_synth > 0 {
                let synth_train = generate_conductor_dataset(blend_synth, seed.wrapping_add(1337));
                all_train.extend(synth_train);
                let synth_val = generate_conductor_dataset(
                    val_count.saturating_sub(val_pairs.len()),
                    seed.wrapping_add(0x9E37_79B9),
                );
                val_pairs.extend(synth_val);
            }

            // Deterministic shuffle of combined training pairs
            let mut rng = Rng::new(seed.wrapping_add(7));
            for i in (1..all_train.len()).rev() {
                let j = rng.gen_range(i + 1);
                all_train.swap(i, j);
            }

            save_tsv(&out, &all_train).expect("failed to write hybrid conductor dataset");
            println!(
                "Saved {} blended real+synthetic training pairs to {}",
                all_train.len(),
                out
            );

            if let Some(val_out) = get_arg(&args, "--val-out") {
                save_tsv(&val_out, &val_pairs).expect("failed to write hybrid validation dataset");
                println!(
                    "Saved {} held-out hybrid validation pairs ({} real + {} synthetic) to {}",
                    val_pairs.len(),
                    real_val_n,
                    val_pairs.len().saturating_sub(real_val_n),
                    val_out
                );
            }
        }

        "extract-violin-audio" => {
            let dir = get_arg(&args, "--dir").unwrap_or_else(|| {
                eprintln!("Error: --dir <wav_dir_or_file> is required");
                process::exit(1);
            });
            let out = get_arg(&args, "--out").unwrap_or_else(|| "violin_live_train.tsv".into());
            let style = get_arg(&args, "--style");
            let max_real: usize = get_arg(&args, "--max-real")
                .and_then(|s| s.parse().ok())
                .unwrap_or(10000);
            let blend_synth: usize = get_arg(&args, "--blend-synthetic")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let seed: u64 = get_arg(&args, "--seed")
                .and_then(|s| s.parse().ok())
                .unwrap_or(42);

            let t0 = Instant::now();
            let (mut real_pairs, stats) = extract_violin_audio_dataset(
                std::path::Path::new(&dir),
                style.as_deref(),
                max_real,
                seed,
            );
            println!(
                "Scanned {} WAV files ({} parsed) -> extracted {} live violin notes across {} phrases in {:.2}s",
                stats.files_scanned,
                stats.files_parsed,
                stats.notes_extracted,
                stats.phrases_extracted,
                t0.elapsed().as_secs_f64()
            );

            let val_count: usize = get_arg(&args, "--val-count")
                .and_then(|s| s.parse().ok())
                .unwrap_or(300);
            let real_val_n = (val_count / 2).min(real_pairs.len() / 5);
            let mut val_pairs: Vec<(String, String)> =
                real_pairs.split_off(real_pairs.len().saturating_sub(real_val_n));

            let mut all_train = real_pairs;
            if blend_synth > 0 {
                let synth_train = generate_violin_dataset(blend_synth, seed.wrapping_add(1337));
                all_train.extend(synth_train);
                let synth_val = generate_violin_dataset(
                    val_count.saturating_sub(val_pairs.len()),
                    seed.wrapping_add(0x9E37_79B9),
                );
                val_pairs.extend(synth_val);
            }

            let mut rng = Rng::new(seed.wrapping_add(7));
            for i in (1..all_train.len()).rev() {
                let j = rng.gen_range(i + 1);
                all_train.swap(i, j);
            }

            save_tsv(&out, &all_train).expect("failed to write live violin dataset");
            println!("Saved {} training pairs to {}", all_train.len(), out);

            if let Some(val_out) = get_arg(&args, "--val-out") {
                save_tsv(&val_out, &val_pairs).expect("failed to write live violin val dataset");
                println!(
                    "Saved {} validation pairs ({} live + {} synthetic) to {}",
                    val_pairs.len(),
                    real_val_n,
                    val_pairs.len().saturating_sub(real_val_n),
                    val_out
                );
            }
        }

        "gen-editor-data" => {
            let out = get_arg(&args, "--out").unwrap_or_else(|| "editor_train.tsv".into());
            let count: usize = get_arg(&args, "--count")
                .and_then(|s| s.parse().ok())
                .unwrap_or(15000);
            let seed: u64 = get_arg(&args, "--seed")
                .and_then(|s| s.parse().ok())
                .unwrap_or(42);
            let pairs = generate_editor_dataset(count, seed);
            save_tsv(&out, &pairs).expect("failed to write editor dataset");
            println!(
                "Generated {} Space Editor prompt->AIEP JSON pairs in {}",
                pairs.len(),
                out
            );
            if let Some(val_out) = get_arg(&args, "--val-out") {
                let val_count: usize = get_arg(&args, "--val-count")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(300);
                let val_pairs =
                    generate_editor_dataset(val_count, seed.wrapping_add(0x9E37_79B9));
                save_tsv(&val_out, &val_pairs).expect("failed to write editor val dataset");
                println!(
                    "Generated {} held-out editor validation pairs in {}",
                    val_pairs.len(),
                    val_out
                );
            }
        }

        "gen-violin-data" => {
            let out = get_arg(&args, "--out").unwrap_or_else(|| "violin_train.tsv".into());
            let count: usize = get_arg(&args, "--count")
                .and_then(|s| s.parse().ok())
                .unwrap_or(15000);
            let seed: u64 = get_arg(&args, "--seed")
                .and_then(|s| s.parse().ok())
                .unwrap_or(42);
            let pairs = generate_violin_dataset(count, seed);
            save_tsv(&out, &pairs).expect("failed to write violin dataset");
            println!(
                "Generated {} Technical Violinist prompt->JSON pairs in {}",
                pairs.len(),
                out
            );
            if let Some(val_out) = get_arg(&args, "--val-out") {
                let val_count: usize = get_arg(&args, "--val-count")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(300);
                let val_pairs = generate_violin_dataset(val_count, seed.wrapping_add(0x9E37_79B9));
                save_tsv(&val_out, &val_pairs).expect("failed to write violin val dataset");
                println!(
                    "Generated {} held-out validation pairs in {}",
                    val_pairs.len(),
                    val_out
                );
            }
        }

        "gen-conductor-data" => {
            let out = get_arg(&args, "--out").unwrap_or_else(|| "conductor_train.tsv".into());
            let count: usize = get_arg(&args, "--count")
                .and_then(|s| s.parse().ok())
                .unwrap_or(12000);
            let seed: u64 = get_arg(&args, "--seed")
                .and_then(|s| s.parse().ok())
                .unwrap_or(42);
            let pairs = generate_conductor_dataset(count, seed);
            save_tsv(&out, &pairs).expect("failed to write conductor dataset");
            println!(
                "Generated {} SoundStages AI Conductor prompt->JSON pairs in {}",
                pairs.len(),
                out
            );

            if let Some(val_out) = get_arg(&args, "--val-out") {
                let val_count: usize = get_arg(&args, "--val-count")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(300);
                let val_pairs =
                    generate_conductor_dataset(val_count, seed.wrapping_add(0x9E37_79B9));
                save_tsv(&val_out, &val_pairs).expect("failed to write conductor validation set");
                println!(
                    "Generated {} held-out conductor validation pairs in {}",
                    val_pairs.len(),
                    val_out
                );
            }
        }

        "gen-pcai-data" => {
            let out = get_arg(&args, "--out").unwrap_or_else(|| "pcai_data.tsv".into());
            let count: usize = get_arg(&args, "--count")
                .and_then(|s| s.parse().ok())
                .unwrap_or(2000);
            let seed: u64 = get_arg(&args, "--seed")
                .and_then(|s| s.parse().ok())
                .unwrap_or(42);
            let pairs = generate_pcai_dataset(count, seed);
            save_tsv(&out, &pairs).expect("failed to write dataset");
            println!("Generated {} PhotoCraft AI V2 prompt->JSON pairs in {}", pairs.len(), out);

            if let Some(val_out) = get_arg(&args, "--val-out") {
                let val_count: usize = get_arg(&args, "--val-count")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(300);
                let val_pairs = generate_pcai_dataset(val_count, seed.wrapping_add(0x9E37_79B9));
                save_tsv(&val_out, &val_pairs).expect("failed to write validation dataset");
                println!(
                    "Generated {} held-out validation pairs in {}",
                    val_pairs.len(),
                    val_out
                );
            }
        }

        "train" => {
            let data_path = get_arg(&args, "--data").unwrap_or_else(|| {
                eprintln!("Error: --data <file.tsv> is required");
                process::exit(1);
            });
            let out_path = get_arg(&args, "--out").unwrap_or_else(|| "model.mai".into());
            let resume_path = get_arg(&args, "--resume");
            let mut tcfg = TrainConfig::default();
            if let Some(v) = get_arg(&args, "--steps").and_then(|s| s.parse().ok()) {
                tcfg.steps = v;
            }
            if let Some(v) = get_arg(&args, "--grad-accum").and_then(|s| s.parse().ok()) {
                tcfg.grad_accum = v;
            }
            if let Some(v) = get_arg(&args, "--lr").and_then(|s| s.parse().ok()) {
                tcfg.lr = v;
                tcfg.min_lr = v * 0.1;
            }
            if let Some(v) = get_arg(&args, "--seed").and_then(|s| s.parse().ok()) {
                tcfg.seed = v;
            }
            if let Some(v) = get_arg(&args, "--log-every").and_then(|s| s.parse().ok()) {
                tcfg.log_every = v;
            }
            tcfg.warmup_steps = if resume_path.is_some() {
                (tcfg.steps / 25).clamp(5, 25)
            } else {
                (tcfg.steps / 12).clamp(5, 100)
            };

            let pairs = load_tsv(&data_path).unwrap_or_else(|e| {
                eprintln!("Failed to load dataset {}: {}", data_path, e);
                process::exit(1);
            });
            eprintln!("[micro-ai] Loaded {} prompt->response pairs from {}", pairs.len(), data_path);

            let (tokenizer, mut model) = if let Some(ref rpath) = resume_path {
                let loaded = MicroAi::load(rpath).unwrap_or_else(|e| {
                    eprintln!("Failed to load resume checkpoint {}: {}", rpath, e);
                    process::exit(1);
                });
                let m = match loaded.weights {
                    ModelWeights::F32(m) => m,
                    ModelWeights::Q8(_) => {
                        eprintln!("Error: cannot resume training from a quantized Q8 checkpoint ({}). Pass the F32 .mai file.", rpath);
                        process::exit(1);
                    }
                };
                eprintln!(
                    "[micro-ai] Resuming from {} ({} params, vocab={})",
                    rpath,
                    m.cfg.param_count(),
                    loaded.tokenizer.vocab_size()
                );
                (loaded.tokenizer, m)
            } else {
                let preset = get_arg(&args, "--preset").unwrap_or_else(|| "nano".into());
                let mut cfg = ModelConfig::preset(&preset).unwrap_or_else(|e| {
                    eprintln!("Error: {}", e);
                    process::exit(1);
                });
                if let Some(v) = get_arg(&args, "--vocab").and_then(|s| s.parse().ok()) {
                    cfg.vocab_size = v;
                }
                let t0 = Instant::now();
                let texts: Vec<&str> = pairs
                    .iter()
                    .flat_map(|(p, r)| [p.as_str(), r.as_str()])
                    .collect();
                let tokenizer = Tokenizer::train(&texts, cfg.vocab_size);
                cfg.vocab_size = tokenizer.vocab_size();
                eprintln!(
                    "[micro-ai] Trained BPE tokenizer (vocab={}) in {:.2}s",
                    cfg.vocab_size,
                    t0.elapsed().as_secs_f32()
                );
                let mut rng = Rng::new(tcfg.seed);
                let model = Transformer::new(cfg, &mut rng).expect("invalid model config");
                (tokenizer, model)
            };

            let samples = prepare_samples(&pairs, &tokenizer, model.cfg.max_seq_len);
            let avg_len: f32 =
                samples.iter().map(|s| s.tokens.len()).sum::<usize>() as f32 / samples.len().max(1) as f32;
            eprintln!(
                "[micro-ai] Prepared {} sequences (avg {:.1} tokens, max_seq_len={})",
                samples.len(),
                avg_len,
                model.cfg.max_seq_len
            );

            let final_loss = train_model(&mut model, &samples, &tcfg, true);

            let bundle = MicroAi {
                tokenizer,
                weights: ModelWeights::F32(model),
            };
            bundle.save(&out_path).expect("failed to save model");
            eprintln!(
                "[micro-ai] Saved trained model to {} (final ema loss={:.4})",
                out_path, final_loss
            );
        }

        "quantize" => {
            let in_path = get_arg(&args, "--in").unwrap_or_else(|| {
                eprintln!("Error: --in <model.mai> is required");
                process::exit(1);
            });
            let out_path = get_arg(&args, "--out").unwrap_or_else(|| "model_q8.mai".into());
            let ai = MicroAi::load(&in_path).expect("failed to load model");
            let q8 = match ai.weights {
                ModelWeights::F32(ref m) => QuantizedTransformer::from_f32(m),
                ModelWeights::Q8(m) => m,
            };
            let q8_bytes = q8.weight_bytes();
            let bundle = MicroAi {
                tokenizer: ai.tokenizer,
                weights: ModelWeights::Q8(q8),
            };
            bundle.save(&out_path).expect("failed to save quantized model");
            println!(
                "Quantized {} -> {} (Q8 weight RAM: {})",
                in_path,
                out_path,
                MemoryReport::format_bytes(q8_bytes)
            );
        }

        "infer" => {
            let model_path = get_arg(&args, "--model").unwrap_or_else(|| {
                eprintln!("Error: --model <model.mai> is required");
                process::exit(1);
            });
            let prompt = get_arg(&args, "--prompt").unwrap_or_else(|| {
                eprintln!("Error: --prompt \"...\" is required");
                process::exit(1);
            });
            let max_tokens: usize = get_arg(&args, "--max-tokens")
                .and_then(|s| s.parse().ok())
                .unwrap_or(96);
            let temp: f32 = get_arg(&args, "--temp")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.0);

            let ai = MicroAi::load(&model_path).expect("failed to load model");
            let t0 = Instant::now();
            let out = ai.complete(&prompt, max_tokens, temp);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("{}", out);
            eprintln!("[micro-ai] generated in {:.2} ms ({})", ms, if ai.is_quantized() { "Q8" } else { "F32" });
        }

        "eval" => {
            let model_path = get_arg(&args, "--model").unwrap_or_else(|| {
                eprintln!("Error: --model <model.mai> is required");
                process::exit(1);
            });
            let data_path = get_arg(&args, "--data").unwrap_or_else(|| {
                eprintln!("Error: --data <val.tsv> is required");
                process::exit(1);
            });
            let limit: usize = get_arg(&args, "--limit")
                .and_then(|s| s.parse().ok())
                .unwrap_or(200);

            let ai = MicroAi::load(&model_path).expect("failed to load model");
            let pairs = load_tsv(&data_path).expect("failed to load validation dataset");
            let total = pairs.len().min(limit);
            let mut exact = 0usize;
            let mut valid_structure = 0usize;
            let mut shown_misses = 0usize;
            let t0 = Instant::now();

            for (prompt, expected) in pairs.iter().take(total) {
                let got = ai.complete(prompt, 128, 0.0);
                if got == *expected {
                    exact += 1;
                    valid_structure += 1;
                } else {
                    if got.starts_with('{') && got.ends_with('}') {
                        valid_structure += 1;
                    }
                    if shown_misses < 8 {
                        eprintln!("MISS: \"{}\"", prompt);
                        eprintln!("  expected: {}", expected);
                        eprintln!("  got:      {}", got);
                        shown_misses += 1;
                    }
                }
            }
            let elapsed = t0.elapsed().as_secs_f64();
            println!(
                "Eval ({}, {} samples, {:.1} ms/sample): exact={}/{} ({:.1}%), brace-valid={}/{} ({:.1}%)",
                if ai.is_quantized() { "Q8" } else { "F32" },
                total,
                (elapsed * 1000.0) / (total.max(1) as f64),
                exact,
                total,
                100.0 * exact as f64 / total.max(1) as f64,
                valid_structure,
                total,
                100.0 * valid_structure as f64 / total.max(1) as f64,
            );
        }

        "inspect" => {
            let model_path = get_arg(&args, "--model").unwrap_or_else(|| {
                eprintln!("Error: --model <model.mai> is required");
                process::exit(1);
            });
            let ai = MicroAi::load(&model_path).expect("failed to load model");
            let cfg = ai.config();
            let mem = cfg.memory_report();
            println!("Model: {}", model_path);
            println!("Format: {}", if ai.is_quantized() { "Q8 (int8 per-row)" } else { "F32" });
            println!(
                "Arch: d_model={}, n_layers={}, n_heads={}, d_ff={}, vocab={}, max_seq_len={}",
                cfg.d_model, cfg.n_layers, cfg.n_heads, cfg.d_ff, cfg.vocab_size, cfg.max_seq_len
            );
            println!("Parameters: {}", mem.params);
            println!(
                "Train RAM budget (F32 + AdamW + scratch): {}",
                MemoryReport::format_bytes(mem.total_train_bytes)
            );
            println!(
                "Embedded Q8 Inference RAM (weights + KV cache): {}",
                MemoryReport::format_bytes(mem.q8_inference_bytes)
            );
        }

        "bench" => {
            let model_path = get_arg(&args, "--model").unwrap_or_else(|| {
                eprintln!("Error: --model <model.mai> is required");
                process::exit(1);
            });
            let prompt = get_arg(&args, "--prompt")
                .unwrap_or_else(|| "add gaussian blur radius 8".into());
            let runs: usize = get_arg(&args, "--runs")
                .and_then(|s| s.parse().ok())
                .unwrap_or(20);

            let ai = MicroAi::load(&model_path).expect("failed to load model");
            let t0 = Instant::now();
            let mut last = String::new();
            for _ in 0..runs {
                last = ai.complete(&prompt, 64, 0.0);
            }
            let avg_ms = (t0.elapsed().as_secs_f64() * 1000.0) / (runs as f64);
            println!("Prompt: {}", prompt);
            println!("Output: {}", last);
            println!(
                "Average latency over {} runs: {:.2} ms ({})",
                runs,
                avg_ms,
                if ai.is_quantized() { "Q8" } else { "F32" }
            );
        }

        _ => {
            usage();
            process::exit(1);
        }
    }
}
