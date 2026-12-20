use std::collections::HashMap;
use std::io::{self, Read, Write};

pub const PAD_ID: u16 = 0;
pub const BOS_ID: u16 = 1;
pub const SEP_ID: u16 = 2;
pub const EOS_ID: u16 = 3;
pub const BYTE_OFFSET: u16 = 4;
pub const BASE_VOCAB_SIZE: usize = 260; // 4 special + 256 raw bytes

/// Compact byte-level BPE tokenizer.
/// Never produces <unk>: every byte 0..=255 is in the base vocabulary,
/// and learned merges compress frequent JSON keys, words, and numbers.
#[derive(Clone, Debug)]
pub struct Tokenizer {
    /// Ordered list of BPE merges: (left_token, right_token) -> new_token_id = 260 + index
    pub merges: Vec<(u16, u16)>,
    /// Lookup table: token_id -> raw bytes
    vocab: Vec<Vec<u8>>,
    /// Fast pair -> merged_id lookup for encoding
    merge_map: HashMap<(u16, u16), u16>,
}

impl Tokenizer {
    /// Create a base byte-level tokenizer (vocab = 260, no merges).
    pub fn base() -> Self {
        let mut vocab = Vec::with_capacity(BASE_VOCAB_SIZE);
        vocab.push(Vec::new()); // PAD
        vocab.push(Vec::new()); // BOS
        vocab.push(Vec::new()); // SEP
        vocab.push(Vec::new()); // EOS
        for b in 0u8..=255 {
            vocab.push(vec![b]);
        }
        Self {
            merges: Vec::new(),
            vocab,
            merge_map: HashMap::new(),
        }
    }

    /// Build a tokenizer from a list of BPE merges.
    pub fn from_merges(merges: Vec<(u16, u16)>) -> Self {
        let mut tok = Self::base();
        tok.merges.reserve(merges.len());
        tok.vocab.reserve(merges.len());
        tok.merge_map.reserve(merges.len());
        for (a, b) in merges {
            let new_id = tok.vocab.len() as u16;
            let mut bytes = tok.vocab[a as usize].clone();
            bytes.extend_from_slice(&tok.vocab[b as usize]);
            tok.vocab.push(bytes);
            tok.merges.push((a, b));
            tok.merge_map.insert((a, b), new_id);
        }
        tok
    }

    pub fn vocab_size(&self) -> usize {
        self.vocab.len()
    }

    /// Train byte-level BPE merges on a set of text samples up to `target_vocab_size`.
    /// Uses word/chunk frequency deduplication so training is fast and uses minimal RAM.
    pub fn train(texts: &[&str], target_vocab_size: usize) -> Self {
        let target_vocab_size = target_vocab_size.max(BASE_VOCAB_SIZE);
        let num_merges = target_vocab_size - BASE_VOCAB_SIZE;
        if num_merges == 0 {
            return Self::base();
        }

        // Split texts into small chunks (whitespace + JSON punctuation boundaries) and count unique chunks.
        // This dramatically speeds up BPE training and keeps memory tiny.
        let mut chunk_counts: HashMap<Vec<u8>, usize> = HashMap::new();
        for text in texts {
            let bytes = text.as_bytes();
            let mut start = 0;
            for (i, &b) in bytes.iter().enumerate() {
                if matches!(b, b' ' | b'\n' | b'\t' | b'{' | b'}' | b'[' | b']' | b',') && i > start {
                    *chunk_counts.entry(bytes[start..i].to_vec()).or_insert(0) += 1;
                    start = i;
                }
            }
            if start < bytes.len() {
                *chunk_counts.entry(bytes[start..].to_vec()).or_insert(0) += 1;
            }
        }

        // Represent each unique chunk as token IDs + frequency weight.
        let mut chunks: Vec<(Vec<u16>, usize)> = chunk_counts
            .into_iter()
            .map(|(bs, c)| (bs.into_iter().map(|b| BYTE_OFFSET + b as u16).collect(), c))
            .collect();

        let mut merges = Vec::with_capacity(num_merges);
        let mut pair_counts: HashMap<(u16, u16), usize> = HashMap::new();

        for step in 0..num_merges {
            pair_counts.clear();
            for (seq, count) in &chunks {
                if seq.len() < 2 {
                    continue;
                }
                for w in seq.windows(2) {
                    *pair_counts.entry((w[0], w[1])).or_insert(0) += *count;
                }
            }

            // Pick the highest-frequency pair (tie-break deterministically by pair value).
            let best = pair_counts
                .iter()
                .max_by(|(p1, c1), (p2, c2)| c1.cmp(c2).then_with(|| p2.cmp(p1)));

            let Some((&best_pair, &best_count)) = best else {
                break;
            };
            if best_count < 2 {
                break;
            }

            let new_id = (BASE_VOCAB_SIZE + step) as u16;
            merges.push(best_pair);

            // Apply merge across chunks in-place.
            for (seq, _) in &mut chunks {
                if seq.len() < 2 {
                    continue;
                }
                let mut i = 0;
                let mut write = 0;
                while i < seq.len() {
                    if i + 1 < seq.len() && seq[i] == best_pair.0 && seq[i + 1] == best_pair.1 {
                        seq[write] = new_id;
                        i += 2;
                    } else {
                        seq[write] = seq[i];
                        i += 1;
                    }
                    write += 1;
                }
                seq.truncate(write);
            }
        }

        Self::from_merges(merges)
    }

    /// Encode UTF-8 text into token IDs (without special tokens).
    pub fn encode(&self, text: &str) -> Vec<u16> {
        let mut tokens: Vec<u16> = text
            .as_bytes()
            .iter()
            .map(|&b| BYTE_OFFSET + b as u16)
            .collect();

        if self.merges.is_empty() || tokens.len() < 2 {
            return tokens;
        }

        // Iteratively merge the lowest-rank (earliest learned) pair present.
        loop {
            let mut best_rank = u16::MAX;
            let mut best_pos = usize::MAX;
            for i in 0..tokens.len().saturating_sub(1) {
                if let Some(&merged_id) = self.merge_map.get(&(tokens[i], tokens[i + 1])) {
                    if merged_id < best_rank {
                        best_rank = merged_id;
                        best_pos = i;
                    }
                }
            }
            if best_pos == usize::MAX {
                break;
            }
            let a = tokens[best_pos];
            let b = tokens[best_pos + 1];
            let mut i = 0;
            let mut write = 0;
            while i < tokens.len() {
                if i + 1 < tokens.len() && tokens[i] == a && tokens[i + 1] == b {
                    tokens[write] = best_rank;
                    i += 2;
                } else {
                    tokens[write] = tokens[i];
                    i += 1;
                }
                write += 1;
            }
            tokens.truncate(write);
        }

        tokens
    }

    /// Encode a (prompt, response) training example as:
    /// `[BOS] + prompt_tokens + [SEP] + response_tokens + [EOS]`
    /// Returns `(tokens, response_start_index)` where loss is computed for targets at `>= response_start_index`.
    pub fn encode_pair(&self, prompt: &str, response: &str) -> (Vec<u16>, usize) {
        let p = self.encode(prompt);
        let r = self.encode(response);
        let mut out = Vec::with_capacity(p.len() + r.len() + 3);
        out.push(BOS_ID);
        out.extend_from_slice(&p);
        out.push(SEP_ID);
        let response_start = out.len();
        out.extend_from_slice(&r);
        out.push(EOS_ID);
        (out, response_start)
    }

    /// Encode a prompt for inference: `[BOS] + prompt_tokens + [SEP]`.
    pub fn encode_prompt(&self, prompt: &str) -> Vec<u16> {
        let p = self.encode(prompt);
        let mut out = Vec::with_capacity(p.len() + 2);
        out.push(BOS_ID);
        out.extend_from_slice(&p);
        out.push(SEP_ID);
        out
    }

    /// Decode token IDs back to UTF-8 text (skipping special tokens).
    pub fn decode(&self, tokens: &[u16]) -> String {
        let mut bytes = Vec::new();
        for &id in tokens {
            if id < BYTE_OFFSET {
                continue;
            }
            if let Some(tok_bytes) = self.vocab.get(id as usize) {
                bytes.extend_from_slice(tok_bytes);
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn write_to<W: Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_all(&(self.merges.len() as u32).to_le_bytes())?;
        for &(a, b) in &self.merges {
            w.write_all(&a.to_le_bytes())?;
            w.write_all(&b.to_le_bytes())?;
        }
        Ok(())
    }

    pub fn read_from<R: Read>(r: &mut R) -> io::Result<Self> {
        let mut buf4 = [0u8; 4];
        r.read_exact(&mut buf4)?;
        let n = u32::from_le_bytes(buf4) as usize;
        let mut merges = Vec::with_capacity(n);
        let mut buf2 = [0u8; 2];
        for _ in 0..n {
            r.read_exact(&mut buf2)?;
            let a = u16::from_le_bytes(buf2);
            r.read_exact(&mut buf2)?;
            let b = u16::from_le_bytes(buf2);
            merges.push((a, b));
        }
        Ok(Self::from_merges(merges))
    }
}
