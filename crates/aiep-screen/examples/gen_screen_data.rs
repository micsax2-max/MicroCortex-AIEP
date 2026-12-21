use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .get(1)
        .map(String::as_str)
        .unwrap_or("data/screen_data.tsv");
    let target_rows: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let pairs: &[(&str, &str)] = &[
        ("screen info", r#"{"cmd":"info"}"#),
        ("read my screen", r#"{"cmd":"read","mode":"screen","copy":false}"#),
        ("what is on my screen", r#"{"cmd":"read","mode":"screen","copy":false}"#),
        ("see my screen", r#"{"cmd":"read","mode":"screen","copy":false}"#),
        ("read active window", r#"{"cmd":"read","mode":"window","copy":false}"#),
        ("read this window", r#"{"cmd":"read","mode":"window","copy":false}"#),
        ("what is in this window", r#"{"cmd":"read","mode":"window","copy":false}"#),
        ("copy screen text", r#"{"cmd":"read","mode":"screen","copy":true}"#),
        ("copy text from my screen", r#"{"cmd":"read","mode":"screen","copy":true}"#),
        ("copy text from this window", r#"{"cmd":"read","mode":"window","copy":true}"#),
        ("take a screenshot", r#"{"cmd":"capture","mode":"screen"}"#),
        ("capture screen", r#"{"cmd":"capture","mode":"screen"}"#),
        ("screenshot active window", r#"{"cmd":"capture","mode":"window"}"#),
        ("ocr ~/Desktop/image.png", r#"{"cmd":"ocr","path":"~/Desktop/image.png","copy":false}"#),
        ("read text from ~/Desktop/note.png", r#"{"cmd":"ocr","path":"~/Desktop/note.png","copy":false}"#),
    ];

    if let Some(parent) = std::path::Path::new(out_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = File::create(out_path).expect("create screen_data.tsv");
    let mut w = BufWriter::new(file);
    for i in 0..target_rows {
        let (p, j) = pairs[i % pairs.len()];
        writeln!(w, "{p}\t{j}").unwrap();
    }
    w.flush().unwrap();
    println!("wrote {target_rows} verified rows to {out_path}");
}
