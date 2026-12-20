use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread;

use micro_ai::MicroAi;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuorumReport {
    pub total_voters: usize,
    pub agreeing: usize,
    pub required: usize,
    pub reached: bool,
}

pub struct QuorumOutcome {
    pub winning_json: Option<String>,
    pub raw_outputs: Vec<String>,
    pub report: QuorumReport,
}

/// Run all `voters` in parallel on `prompt`, canonicalize valid JSON outputs, and require
/// at least `min_agree` (default strict majority `n / 2 + 1`) to agree on the exact same JSON.
pub fn vote_parallel(
    voters: &[Arc<MicroAi>],
    prompt: &str,
    max_tokens: usize,
    temperature: f32,
    min_agree: Option<usize>,
) -> QuorumOutcome {
    let total = voters.len();
    let required = min_agree
        .unwrap_or_else(|| (total / 2) + 1)
        .clamp(1, total.max(1));

    let raw_outputs: Vec<String> = thread::scope(|s| {
        let handles: Vec<_> = voters
            .iter()
            .map(|m| {
                let m = Arc::clone(m);
                s.spawn(move || m.complete(prompt, max_tokens, temperature))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });

    tally_outputs(&raw_outputs, required)
}

/// Pure tally helper (separated for deterministic unit testing).
pub fn tally_outputs(raw_outputs: &[String], required: usize) -> QuorumOutcome {
    let total = raw_outputs.len();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();

    for raw in raw_outputs {
        if let Ok(val) = serde_json::from_str::<Value>(raw.trim()) {
            // `serde_json::to_string` on `Value` uses `BTreeMap` keys by default -> canonical key order.
            if let Ok(canon) = serde_json::to_string(&val) {
                *counts.entry(canon).or_insert(0) += 1;
            }
        }
    }

    let best = counts.into_iter().max_by_key(|(_, c)| *c);
    let (winning_json, agreeing) = match best {
        Some((canon, c)) if c >= required => (Some(canon), c),
        Some((_, c)) => (None, c),
        None => (None, 0),
    };

    QuorumOutcome {
        winning_json,
        raw_outputs: raw_outputs.to_vec(),
        report: QuorumReport {
            total_voters: total,
            agreeing,
            required,
            reached: agreeing >= required && total > 0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_keys_and_detects_majority_or_split() {
        // Different key order -> still agrees (2/3 majority).
        let outs = vec![
            r#"{"cmd":"filter","radius":8}"#.to_string(),
            r#"{"radius":8,"cmd":"filter"}"#.to_string(),
            r#"{"cmd":"filter","radius":4}"#.to_string(),
        ];
        let res = tally_outputs(&outs, 2);
        assert!(res.report.reached);
        assert_eq!(res.report.agreeing, 2);
        assert_eq!(res.winning_json.as_deref(), Some(r#"{"cmd":"filter","radius":8}"#));

        // 3-way split -> no quorum.
        let split = vec![
            r#"{"cmd":"a"}"#.to_string(),
            r#"{"cmd":"b"}"#.to_string(),
            r#"{"cmd":"c"}"#.to_string(),
        ];
        let res2 = tally_outputs(&split, 2);
        assert!(!res2.report.reached);
        assert!(res2.winning_json.is_none());
    }
}
