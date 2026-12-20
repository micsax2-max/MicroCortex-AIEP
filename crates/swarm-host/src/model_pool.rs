use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use micro_ai::MicroAi;

use crate::safety::{check_file_hash, PinStatus};

/// Lazy-loading, LRU-evicting pool of `MicroAi` specialist models with optional SHA-256
/// nestmate verification before loading.
pub struct ModelPool {
    capacity: usize,
    require_pins: bool,
    paths: HashMap<String, PathBuf>,
    pins: HashMap<String, String>,
    loaded: HashMap<String, (Arc<MicroAi>, u64)>,
    tick: u64,
    evictions: u64,
}

impl ModelPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            require_pins: false,
            paths: HashMap::new(),
            pins: HashMap::new(),
            loaded: HashMap::new(),
            tick: 0,
            evictions: 0,
        }
    }

    pub fn with_require_pins(mut self, require_pins: bool) -> Self {
        self.require_pins = require_pins;
        self
    }

    pub fn register(&mut self, key: impl Into<String>, path: PathBuf) {
        self.paths.insert(key.into(), path);
    }

    pub fn register_with_pin(
        &mut self,
        key: impl Into<String>,
        path: PathBuf,
        sha256: Option<String>,
    ) {
        let k = key.into();
        self.paths.insert(k.clone(), path);
        if let Some(h) = sha256 {
            self.pins.insert(k, h);
        }
    }

    pub fn has_registered(&self, key: &str) -> bool {
        self.paths.contains_key(key)
    }

    pub fn is_loaded(&self, key: &str) -> bool {
        self.loaded.contains_key(key)
    }

    pub fn registered_count(&self) -> usize {
        self.paths.len()
    }

    pub fn loaded_count(&self) -> usize {
        self.loaded.len()
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    pub fn path_of(&self, key: &str) -> Option<&Path> {
        self.paths.get(key).map(PathBuf::as_path)
    }

    /// Fetch a model from cache or load it lazily from disk, evicting the LRU entry if full.
    pub fn get_or_load(&mut self, key: &str) -> Result<Option<Arc<MicroAi>>, String> {
        self.tick = self.tick.wrapping_add(1);
        let now = self.tick;

        if let Some((model, last_used)) = self.loaded.get_mut(key) {
            *last_used = now;
            return Ok(Some(Arc::clone(model)));
        }

        let Some(path) = self.paths.get(key).cloned() else {
            return Ok(None);
        };

        // Nestmate identity check (SHA-256) before loading untrusted weights.
        if let Some(expected) = self.pins.get(key) {
            match check_file_hash(&path, expected) {
                PinStatus::Ok => {}
                PinStatus::Tampered { expected, actual } => {
                    return Err(format!(
                        "TAMPERED MODEL '{}' ({}): expected sha256={expected}, got {actual}",
                        key,
                        path.display()
                    ));
                }
                PinStatus::Missing { message } => return Err(message),
                PinStatus::Unpinned => {}
            }
        } else if self.require_pins {
            return Err(format!(
                "UNPINNED MODEL '{}' ({}): safety.require_pins is enabled (run `swarm-host safety pin`)",
                key,
                path.display()
            ));
        }

        let ai = MicroAi::load(&path)
            .map_err(|e| format!("failed to load model '{}' ({}): {e}", key, path.display()))?;
        let arc = Arc::new(ai);

        if self.loaded.len() >= self.capacity {
            if let Some(victim) = self
                .loaded
                .iter()
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(k, _)| k.clone())
            {
                self.loaded.remove(&victim);
                self.evictions += 1;
            }
        }

        self.loaded.insert(key.to_string(), (Arc::clone(&arc), now));
        Ok(Some(arc))
    }

    /// Insert an already-loaded model (useful for tests or embedded bytes).
    #[cfg(test)]
    fn insert_loaded(&mut self, key: &str, model: Arc<MicroAi>) {
        self.tick += 1;
        if self.loaded.len() >= self.capacity && !self.loaded.contains_key(key) {
            if let Some(victim) = self
                .loaded
                .iter()
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(k, _)| k.clone())
            {
                self.loaded.remove(&victim);
                self.evictions += 1;
            }
        }
        self.loaded.insert(key.to_string(), (model, self.tick));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use micro_ai::rng::Rng;
    use micro_ai::{ModelConfig, ModelWeights, Tokenizer, Transformer};

    fn tiny_model() -> Arc<MicroAi> {
        let tok = Tokenizer::train(&["a b", "c d"], 264);
        let cfg = ModelConfig {
            vocab_size: tok.vocab_size(),
            d_model: 8,
            n_layers: 1,
            n_heads: 2,
            d_ff: 12,
            max_seq_len: 16,
        };
        let mut rng = Rng::new(42);
        let tr = Transformer::new(cfg, &mut rng).unwrap();
        Arc::new(MicroAi {
            tokenizer: tok,
            weights: ModelWeights::F32(tr),
        })
    }

    #[test]
    fn evicts_least_recently_used() {
        let mut pool = ModelPool::new(2);
        pool.insert_loaded("a", tiny_model());
        pool.insert_loaded("b", tiny_model());
        // Touch "a" so "b" becomes LRU.
        assert!(pool.get_or_load("a").unwrap().is_some());
        pool.insert_loaded("c", tiny_model());

        assert!(pool.is_loaded("a"));
        assert!(!pool.is_loaded("b"));
        assert!(pool.is_loaded("c"));
        assert_eq!(pool.evictions(), 1);
    }
}
