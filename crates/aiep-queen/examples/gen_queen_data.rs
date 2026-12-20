use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/queen_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("discover scriptable apps", r#"{"cmd":"discover_apps"}"#),
        ("what apps can you hatch", r#"{"cmd":"discover_apps"}"#),
        ("which apps can the queen control", r#"{"cmd":"discover_apps"}"#),
        ("list hatched drones", r#"{"cmd":"list_drones"}"#),
        ("list drones", r#"{"cmd":"list_drones"}"#),
        ("show my drones", r#"{"cmd":"list_drones"}"#),
        ("inspect Notes", r#"{"cmd":"inspect_app","app":"Notes"}"#),
        ("inspect Safari", r#"{"cmd":"inspect_app","app":"Safari"}"#),
        ("inspect Keynote", r#"{"cmd":"inspect_app","app":"Keynote"}"#),
        ("inspect Music", r#"{"cmd":"inspect_app","app":"Music"}"#),
        ("hatch an ai for Notes", r#"{"cmd":"hatch","app":"Notes","train":true}"#),
        ("spawn a drone for Notes", r#"{"cmd":"hatch","app":"Notes","train":true}"#),
        ("hatch an ai for Safari", r#"{"cmd":"hatch","app":"Safari","train":true}"#),
        ("spawn an ai for Music", r#"{"cmd":"hatch","app":"Music","train":true}"#),
        ("hatch a specialist for Keynote", r#"{"cmd":"hatch","app":"Keynote","train":true}"#),
        ("create an ai for TextEdit", r#"{"cmd":"hatch","app":"TextEdit","train":true}"#),
        ("retire drone notes", r#"{"cmd":"retire","name":"notes"}"#),
        ("retire drone safari", r#"{"cmd":"retire","name":"safari"}"#),
        ("queen info", r#"{"cmd":"info"}"#),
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
