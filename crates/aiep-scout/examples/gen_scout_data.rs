use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/scout_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("scout scan", r#"{"cmd":"scan","include_integrated":false}"#),
        ("scout for new apps", r#"{"cmd":"scan","include_integrated":false}"#),
        ("what apps are not integrated yet", r#"{"cmd":"scan","include_integrated":false}"#),
        ("scout scan all apps", r#"{"cmd":"scan","include_integrated":true}"#),
        ("scout this machine", r#"{"cmd":"forage","limit":3,"train":true}"#),
        ("scout and integrate new apps", r#"{"cmd":"forage","limit":3,"train":true}"#),
        ("scout and hatch 2 drones", r#"{"cmd":"forage","limit":2,"train":true}"#),
        ("scout and hatch 5 apps", r#"{"cmd":"forage","limit":5,"train":true}"#),
        ("scout and integrate all apps", r#"{"cmd":"forage","limit":0,"train":true}"#),
        ("forage for apps", r#"{"cmd":"forage","limit":3,"train":true}"#),
        ("test drone notes", r#"{"cmd":"test_drone","name":"notes"}"#),
        ("test drone safari", r#"{"cmd":"test_drone","name":"safari"}"#),
        ("test drone music", r#"{"cmd":"test_drone","name":"music"}"#),
        ("scout info", r#"{"cmd":"info"}"#),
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
