use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/dream_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("dream status", r#"{"cmd":"status"}"#),
        ("colony nurse status", r#"{"cmd":"status"}"#),
        ("review failed logs", r#"{"cmd":"review_failed","limit":20}"#),
        ("replay failed logs", r#"{"cmd":"review_failed","limit":20}"#),
        ("dream now", r#"{"cmd":"dream","min_idle_secs":0,"promote_probation":true,"tighten_models":false}"#),
        ("run a dream cycle", r#"{"cmd":"dream","min_idle_secs":0,"promote_probation":true,"tighten_models":false}"#),
        ("deep dream and tighten models", r#"{"cmd":"dream","min_idle_secs":0,"promote_probation":true,"tighten_models":true}"#),
        ("dream when idle", r#"{"cmd":"dream","min_idle_secs":120,"promote_probation":true,"tighten_models":true}"#),
        ("promote all probation drones", r#"{"cmd":"promote","all":true,"dry_run":false}"#),
        ("promote drone notes", r#"{"cmd":"promote","drone":"notes","all":false,"dry_run":false}"#),
        ("tighten notes", r#"{"cmd":"tighten","drone":"notes","steps":500}"#),
        ("tighten tv", r#"{"cmd":"tighten","drone":"tv","steps":500}"#),
    ];

    if let Some(parent) = std::path::Path::new(&out_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = File::create(&out_path).expect("create dataset file");
    let mut w = BufWriter::new(file);

    for i in 0..count {
        let (prompt, json) = templates[i % templates.len()];
        let parsed: serde_json::Value = serde_json::from_str(json).expect("valid json");
        assert!(parsed.get("cmd").is_some());
        writeln!(w, "{prompt}\t{json}").expect("write row");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {out_path}");
}
