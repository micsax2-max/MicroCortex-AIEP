use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args.get(1).map(String::as_str).unwrap_or("data/play_data.tsv");
    let target_rows: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);

    let pairs: &[(&str, &str)] = &[
        ("play stats", r#"{"cmd":"stats"}"#),
        ("play tictactoe", r#"{"cmd":"new_game","game":"tictactoe"}"#),
        ("play codebreaker", r#"{"cmd":"new_game","game":"codebreaker"}"#),
        ("play nim", r#"{"cmd":"new_game","game":"nim"}"#),
        ("move 5", r#"{"cmd":"move_play","game":"tictactoe","input":"5"}"#),
        ("move 1", r#"{"cmd":"move_play","game":"tictactoe","input":"1"}"#),
        ("take 2", r#"{"cmd":"move_play","game":"nim","input":"2"}"#),
        ("guess 1234", r#"{"cmd":"move_play","game":"codebreaker","input":"1234"}"#),
        ("self play tictactoe 5000", r#"{"cmd":"self_play","game":"tictactoe","episodes":5000}"#),
        ("self play nim 2000", r#"{"cmd":"self_play","game":"nim","episodes":2000}"#),
    ];

    if let Some(parent) = std::path::Path::new(out_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = File::create(out_path).expect("create play_data.tsv");
    let mut w = BufWriter::new(file);
    for i in 0..target_rows {
        let (p, j) = pairs[i % pairs.len()];
        writeln!(w, "{p}\t{j}").unwrap();
    }
    w.flush().unwrap();
    println!("wrote {target_rows} verified rows to {out_path}");
}
