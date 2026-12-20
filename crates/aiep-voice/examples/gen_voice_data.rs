use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/voice_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("voice status", r#"{"cmd":"status"}"#),
        ("list voices", r#"{"cmd":"voices"}"#),
        ("available voices", r#"{"cmd":"voices"}"#),
        ("stop speaking", r#"{"cmd":"stop"}"#),
        ("be quiet", r#"{"cmd":"stop"}"#),
        ("say hello from the colony", r#"{"cmd":"speak","text":"hello from the colony"}"#),
        ("speak good morning", r#"{"cmd":"speak","text":"good morning"}"#),
        ("set wake word to hey colony", r#"{"cmd":"configure","wake_word":"hey colony"}"#),
        ("set wake word to hey swarm", r#"{"cmd":"configure","wake_word":"hey swarm"}"#),
        ("change voice to Daniel", r#"{"cmd":"configure","voice":"Daniel"}"#),
        ("change voice to Samantha", r#"{"cmd":"configure","voice":"Samantha"}"#),
        ("voice info", r#"{"cmd":"info"}"#),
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
