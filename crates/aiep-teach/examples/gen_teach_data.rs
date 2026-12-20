use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/teach_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("research Notes", r#"{"cmd":"research","topic":"Notes","use_web":true}"#),
        ("learn about Safari", r#"{"cmd":"research","topic":"Safari","use_web":true}"#),
        ("find facts about Pixelmator Pro", r#"{"cmd":"research","topic":"Pixelmator Pro","use_web":true}"#),
        ("study Music", r#"{"cmd":"research","topic":"Music","use_web":true}"#),
        ("teach notes", r#"{"cmd":"teach_drone","drone":"notes","retrain":true}"#),
        ("teach tv", r#"{"cmd":"teach_drone","drone":"tv","retrain":true}"#),
        ("teach winzip", r#"{"cmd":"teach_drone","drone":"winzip","retrain":true}"#),
        ("teach all drones", r#"{"cmd":"curriculum","limit":3,"retrain":true}"#),
        ("run curriculum", r#"{"cmd":"curriculum","limit":3,"retrain":true}"#),
        ("teach notes that 'jot a memo' means new_note", r#"{"cmd":"add_phrase","drone":"notes","action":"new_note","phrase":"jot a memo","retrain":true}"#),
        ("teacher info", r#"{"cmd":"info"}"#),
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
