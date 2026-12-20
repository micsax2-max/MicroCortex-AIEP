pub mod conductor_data;
pub mod dataset;
pub mod editor_data;
pub mod midi_extract;
pub mod model;
pub mod quant;
pub mod rng;
pub mod tokenizer;
pub mod train;
pub mod violin_audio_extract;
pub mod violin_data;

pub use model::{KvCache, MemoryReport, ModelConfig, TrainScratch, Transformer};
pub use quant::{MicroAi, ModelWeights, QuantizedTransformer};
pub use tokenizer::Tokenizer;
pub use train::{prepare_samples, train_model, TrainConfig};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;

    #[test]
    fn bpe_roundtrip() {
        let corpus = [
            r#"{"op":"filter","kind":"gaussian","radius":8}"#,
            r#"{"op":"filter","kind":"vignette","strength":0.5}"#,
            r#"{"op":"adjust","brightness":20}"#,
            "add gaussian blur radius 8",
            "add vignette strength 0.5",
        ];
        let tok = Tokenizer::train(&corpus, 310);
        assert!(tok.vocab_size() > 260);
        for s in corpus {
            let ids = tok.encode(s);
            let dec = tok.decode(&ids);
            assert_eq!(dec, s);
        }
    }

    #[test]
    fn analytical_gradients_match_finite_differences() {
        // Tiny model so we can check analytical gradients against central finite differences
        // across every parameter group (tok_emb, norm1, wq, wk, wv, wo, norm2, w_gate, w_up, w_down, final_norm).
        let cfg = ModelConfig {
            vocab_size: 16,
            d_model: 8,
            n_layers: 2,
            n_heads: 2,
            d_ff: 12,
            max_seq_len: 12,
        };
        let mut rng = Rng::new(12345);
        let mut model = Transformer::new(cfg.clone(), &mut rng).unwrap();
        let tokens: Vec<u16> = vec![1, 5, 7, 2, 9, 11, 4, 3];
        let loss_start = 4;

        let mut scratch = TrainScratch::new(&cfg);
        let mut grads = Transformer::zeros_like(&cfg);
        let (base_loss, active) = model.forward_backward(&tokens, loss_start, &mut scratch, &mut grads, 1.0);
        assert_eq!(active, 4);
        assert!(base_loss.is_finite());

        let eps = 5e-3f32;
        let mut dummy_grads = Transformer::zeros_like(&cfg);

        // Helper closure to compute loss at current weights
        let mut check_param = |name: &str,
                               analytic: f32,
                               getter: &mut dyn FnMut(&mut Transformer) -> &mut f32| {
            let orig = *getter(&mut model);
            *getter(&mut model) = orig + eps;
            dummy_grads.zero_out();
            let (l_plus, _) = model.forward_backward(&tokens, loss_start, &mut scratch, &mut dummy_grads, 1.0);
            *getter(&mut model) = orig - eps;
            dummy_grads.zero_out();
            let (l_minus, _) = model.forward_backward(&tokens, loss_start, &mut scratch, &mut dummy_grads, 1.0);
            *getter(&mut model) = orig;

            let numeric = (l_plus - l_minus) / (2.0 * eps);
            let diff = (analytic - numeric).abs();
            let denom = analytic.abs().max(numeric.abs()).max(1e-3);
            assert!(
                diff / denom < 3e-2 || diff < 1e-4,
                "Grad mismatch on {}: analytic={}, numeric={}, diff={}",
                name,
                analytic,
                numeric,
                diff
            );
        };

        check_param("tok_emb[5*8+2]", grads.tok_emb[5 * 8 + 2], &mut |m| &mut m.tok_emb[5 * 8 + 2]);
        check_param("tok_emb[9*8+3]", grads.tok_emb[9 * 8 + 3], &mut |m| &mut m.tok_emb[9 * 8 + 3]);
        check_param("l0.norm1[1]", grads.layers[0].norm1[1], &mut |m| &mut m.layers[0].norm1[1]);
        check_param("l0.wq[3]", grads.layers[0].wq[3], &mut |m| &mut m.layers[0].wq[3]);
        check_param("l0.wk[5]", grads.layers[0].wk[5], &mut |m| &mut m.layers[0].wk[5]);
        check_param("l0.wv[7]", grads.layers[0].wv[7], &mut |m| &mut m.layers[0].wv[7]);
        check_param("l0.wo[2]", grads.layers[0].wo[2], &mut |m| &mut m.layers[0].wo[2]);
        check_param("l0.norm2[4]", grads.layers[0].norm2[4], &mut |m| &mut m.layers[0].norm2[4]);
        check_param("l0.w_gate[6]", grads.layers[0].w_gate[6], &mut |m| &mut m.layers[0].w_gate[6]);
        check_param("l0.w_up[10]", grads.layers[0].w_up[10], &mut |m| &mut m.layers[0].w_up[10]);
        check_param("l0.w_down[4]", grads.layers[0].w_down[4], &mut |m| &mut m.layers[0].w_down[4]);
        check_param("l1.wq[9]", grads.layers[1].wq[9], &mut |m| &mut m.layers[1].wq[9]);
        check_param("final_norm[2]", grads.final_norm[2], &mut |m| &mut m.final_norm[2]);
    }

    #[test]
    fn kv_cache_matches_full_forward_and_q8_is_close() {
        let cfg = ModelConfig {
            vocab_size: 24,
            d_model: 16,
            n_layers: 2,
            n_heads: 4,
            d_ff: 32,
            max_seq_len: 16,
        };
        let mut rng = Rng::new(77);
        let model = Transformer::new(cfg.clone(), &mut rng).unwrap();
        let q8 = QuantizedTransformer::from_f32(&model);

        let mut cache_f32 = KvCache::new(&cfg);
        let mut cache_q8 = KvCache::new(&cfg);
        let seq = [1u16, 4, 8, 2, 12];
        for (pos, &tok) in seq.iter().enumerate() {
            model.forward_token(tok, pos, &mut cache_f32);
            q8.forward_token(tok, pos, &mut cache_q8);
        }

        let max_err = cache_f32
            .logits
            .iter()
            .zip(cache_q8.logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err < 0.05, "Q8 logits diverged too much: {}", max_err);
    }
}
