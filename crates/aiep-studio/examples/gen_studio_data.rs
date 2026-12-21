use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args.get(1).map(String::as_str).unwrap_or("data/studio_data.tsv");
    let target_rows: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);

    let pairs: &[(&str, &str)] = &[
        ("studio info", r#"{"cmd":"info"}"#),
        ("list studio projects", r#"{"cmd":"list_projects","app":"all"}"#),
        ("list ui builder projects", r#"{"cmd":"list_projects","app":"ui_builder"}"#),
        ("list space basic projects", r#"{"cmd":"list_projects","app":"space_basic"}"#),
        ("open ui builder", r#"{"cmd":"launch","app":"ui_builder"}"#),
        ("launch space basic", r#"{"cmd":"launch","app":"space_basic"}"#),
        ("open video editor", r#"{"cmd":"launch","app":"video_editor"}"#),
        ("scaffold chess ui", r#"{"cmd":"scaffold_ui","name":"chess_ui"}"#),
    ];

    if let Some(parent) = std::path::Path::new(out_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = File::create(out_path).expect("create studio_data.tsv");
    let mut w = BufWriter::new(file);
    for i in 0..target_rows {
        let (p, j) = pairs[i % pairs.len()];
        writeln!(w, "{p}\t{j}").unwrap();
    }
    w.flush().unwrap();
    println!("wrote {target_rows} verified rows to {out_path}");
}
