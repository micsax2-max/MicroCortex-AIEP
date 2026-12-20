use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .get(1)
        .map(String::as_str)
        .unwrap_or("data/plan_data.tsv");
    let target_rows: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let pairs: &[(&str, &str)] = &[
        ("plan info", r#"{"cmd":"info"}"#),
        ("planner capabilities", r#"{"cmd":"info"}"#),
        (
            "plan: open my file 'sunset' in Pixelmator and remove the background and sharpen",
            r#"{"cmd":"plan","text":"open my file 'sunset' in Pixelmator and remove the background and sharpen"}"#,
        ),
        (
            "split: find report.txt and open it and copy it to Desktop",
            r#"{"cmd":"split","text":"find report.txt and open it and copy it to Desktop"}"#,
        ),
        (
            "break down enable dark mode and set volume to 50",
            r#"{"cmd":"plan","text":"enable dark mode and set volume to 50"}"#,
        ),
        (
            "plan open my photo logo.png in Pixelmator and upscale and export",
            r#"{"cmd":"plan","text":"open my photo logo.png in Pixelmator and upscale and export"}"#,
        ),
        (
            "split task find notes.md and read it aloud and copy it to Desktop",
            r#"{"cmd":"split","text":"find notes.md and read it aloud and copy it to Desktop"}"#,
        ),
        (
            "plan: google ant colonies and lift how ant colonies cooperate into a new document",
            r#"{"cmd":"plan","text":"google ant colonies and lift how ant colonies cooperate into a new document"}"#,
        ),
    ];

    if let Some(parent) = std::path::Path::new(out_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = File::create(out_path).expect("create plan_data.tsv");
    let mut w = BufWriter::new(file);
    let mut count = 0usize;
    let files = ["sunset", "logo.png", "portrait", "report.txt", "notes.md", "invoice.pdf", "banner.jpg", "hero"];
    let actions = ["remove the background", "sharpen", "enhance", "upscale", "denoise", "trim", "export"];

    while count < target_rows {
        let (p, j) = pairs[count % pairs.len()];
        if count < pairs.len() * 4 {
            writeln!(w, "{p}\t{j}").unwrap();
        } else {
            let f = files[count % files.len()];
            let a1 = actions[count % actions.len()];
            let a2 = actions[(count + 1) % actions.len()];
            let prompt = format!("plan: open my file '{f}' in Pixelmator and {a1} and {a2}");
            let json = serde_json::json!({
                "cmd": "plan",
                "text": format!("open my file '{f}' in Pixelmator and {a1} and {a2}")
            })
            .to_string();
            writeln!(w, "{prompt}\t{json}").unwrap();
        }
        count += 1;
    }
    w.flush().unwrap();
    println!("wrote {count} verified rows to {out_path}");
}
