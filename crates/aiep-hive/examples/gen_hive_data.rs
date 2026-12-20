use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/hive_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("brain stats", r#"{"cmd":"brain_stats"}"#),
        ("hive status", r#"{"cmd":"brain_stats"}"#),
        ("show synapses", r#"{"cmd":"synapses","limit":20}"#),
        ("reindex hive", r#"{"cmd":"reindex"}"#),
        ("sleep prune synapses", r#"{"cmd":"sleep_prune","decay":0.95,"min_weight":0.08}"#),
        ("wire find to open", r#"{"cmd":"wire","from":"find","to":"open","delta":0.35}"#),
        ("hive think how to remove background from a photo", r#"{"cmd":"think","goal":"how to remove background from a photo","top_k":5,"waves":2,"reinforce":true}"#),
        ("think about syncing drones to another mac", r#"{"cmd":"think","goal":"syncing drones to another mac","top_k":5,"waves":2,"reinforce":true}"#),
        ("hive info", r#"{"cmd":"info"}"#),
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
