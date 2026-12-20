use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_web::WebCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/web_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let topics = [
        "rust tutorials",
        "ant colonies",
        "weather london",
        "macos shortcuts",
        "micro transformers",
        "guitar chords",
        "coffee recipes",
        "space news",
    ];
    let sites = ["https://google.com", "https://github.com", "https://wikipedia.org", "https://rust-lang.org"];

    let mut rng = Rng(0xA1E9_7EB0_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let topic = *rng.pick(&topics);
        let site = *rng.pick(&sites);

        let (prompt, cmd_json) = match rng.range(0, 4) {
            0 => {
                let p = match rng.range(0, 2) {
                    0 => format!("google {topic}"),
                    1 => format!("search google for {topic}"),
                    _ => format!("search the internet for {topic}"),
                };
                (p, format!(r#"{{"cmd":"search","query":"{topic}","engine":"google","open":true}}"#))
            }
            1 => (
                format!("google {topic} feeling lucky"),
                format!(r#"{{"cmd":"search","query":"{topic}","engine":"google","lucky":true,"open":true}}"#),
            ),
            2 => (
                format!("search youtube for {topic}"),
                format!(r#"{{"cmd":"search","query":"{topic}","engine":"youtube","open":true}}"#),
            ),
            3 => (
                format!("search wikipedia for {topic}"),
                format!(r#"{{"cmd":"search","query":"{topic}","engine":"wikipedia","open":true}}"#),
            ),
            _ => (format!("open {site}"), format!(r#"{{"cmd":"open_url","url":"{site}"}}"#)),
        };

        let _: WebCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
