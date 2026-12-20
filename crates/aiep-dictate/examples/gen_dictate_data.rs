use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/dictate_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("dictation history", r#"{"cmd":"history","limit":10}"#),
        ("list dictations", r#"{"cmd":"history","limit":10}"#),
        ("dictate: hello comma world full stop", r#"{"cmd":"format","text":"hello comma world full stop","copy":true}"#),
        ("save dictation: meeting notes full stop", r#"{"cmd":"save","text":"meeting notes full stop","open":true}"#),
        ("paste dictation: thanks for your help full stop", r#"{"cmd":"paste","text":"thanks for your help full stop","send_cmd_v":true}"#),
        ("dictate info", r#"{"cmd":"info"}"#),
    ];

    if let Some(parent) = std::path::Path::new(&out_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = File::create(&out_path).expect("create dataset file");
    let mut w = BufWriter::new(file);
    for i in 0..count {
        let (prompt, json) = templates[i % templates.len()];
        writeln!(w, "{prompt}\t{json}").expect("write row");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {out_path}");
}
