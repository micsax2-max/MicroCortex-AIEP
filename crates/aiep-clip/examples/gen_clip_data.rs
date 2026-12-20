use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_clip::ClipCommand;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() as usize) % items.len()]
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + ((self.next() as usize) % (hi - lo + 1))
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/clip_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let topics = ["ant colonies", "stigmergy", "rust language", "solar system", "quantum computing"];
    let urls = ["https://en.wikipedia.org/wiki/Ant", "https://rust-lang.org"];

    let mut rng = Rng(0xA1E9_C119_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let topic = *rng.pick(&topics);
        let url = *rng.pick(&urls);

        let (prompt, cmd_json) = match rng.range(0, 3) {
            0 => (
                format!("lift {topic} into a new document"),
                format!(r#"{{"cmd":"lift_to_doc","query":"{topic}","mode":"new"}}"#),
            ),
            1 => (
                format!("lift {topic} into open document"),
                format!(r#"{{"cmd":"lift_to_doc","query":"{topic}","mode":"open"}}"#),
            ),
            2 => {
                let p = *rng.pick(&["lift this page into a new document", "clip browser page into new doc"]);
                (p.to_string(), r#"{"cmd":"lift_to_doc","from_browser":true,"mode":"new"}"#.to_string())
            }
            _ => (
                format!("clip {url} into a new document"),
                format!(r#"{{"cmd":"lift_to_doc","url":"{url}","mode":"new"}}"#),
            ),
        };

        let _: ClipCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
