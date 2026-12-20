use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/coach_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("coach status", r#"{"cmd":"status"}"#),
        ("start autonomous drone coaching", r#"{"cmd":"start","interval_secs":300,"batch":2,"auto_promote":true}"#),
        ("activate autonomous coaching", r#"{"cmd":"start","interval_secs":300,"batch":2,"auto_promote":true}"#),
        ("coach start", r#"{"cmd":"start","interval_secs":300,"batch":2,"auto_promote":true}"#),
        ("coach stop", r#"{"cmd":"stop"}"#),
        ("stop autonomous coaching", r#"{"cmd":"stop"}"#),
        ("coach git", r#"{"cmd":"coach_drone","drone":"git","retrain":true,"auto_promote":true}"#),
        ("coach notes", r#"{"cmd":"coach_drone","drone":"notes","retrain":true,"auto_promote":true}"#),
        ("coach ffmpeg", r#"{"cmd":"coach_drone","drone":"ffmpeg","retrain":true,"auto_promote":true}"#),
        ("coach all drones", r#"{"cmd":"coach_batch","limit":0,"retrain":true,"auto_promote":true}"#),
        ("eval git", r#"{"cmd":"eval_drone","drone":"git"}"#),
        ("evaluate notes", r#"{"cmd":"eval_drone","drone":"notes"}"#),
        ("coach info", r#"{"cmd":"info"}"#),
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
