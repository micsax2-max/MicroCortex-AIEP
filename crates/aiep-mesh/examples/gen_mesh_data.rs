use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/mesh_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("mesh peers", r#"{"cmd":"peers"}"#),
        ("list peers", r#"{"cmd":"peers"}"#),
        ("mesh ping", r#"{"cmd":"ping"}"#),
        ("ping peers", r#"{"cmd":"ping"}"#),
        ("export drone git", r#"{"cmd":"export_drone","drone":"git"}"#),
        ("export drone notes", r#"{"cmd":"export_drone","drone":"notes"}"#),
        ("adopt bundle ~/Desktop/git.drone.json", r#"{"cmd":"adopt_bundle","path":"~/Desktop/git.drone.json"}"#),
        ("sync git from studio-mac", r#"{"cmd":"sync_from_peer","peer":"studio-mac","drone":"git"}"#),
        ("delegate to studio-mac: dream status", r#"{"cmd":"delegate","peer":"studio-mac","prompt":"dream status"}"#),
        ("mesh fanout dream status", r#"{"cmd":"fanout","prompt":"dream status"}"#),
        ("mesh info", r#"{"cmd":"info"}"#),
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
