use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_find::FindCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/find_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(4000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let queries = [
        "aurora", "swarm", "router", "invoice", "budget", "photo", "shot", "notes", "readme",
        "config", "report", "draft", "backup", "piano", "violin", "cargo", "main", "design",
    ];
    let exts = ["png", "jpg", "pdf", "md", "txt", "rs", "json", "mai", "mp4", "wav", "zip"];
    let kinds = [
        ("images", "image"),
        ("photos", "image"),
        ("videos", "video"),
        ("audio", "audio"),
        ("docs", "doc"),
        ("code", "code"),
        ("models", "model"),
        ("archives", "archive"),
    ];
    let dirs = ["Desktop", "Downloads", "Documents", "Pictures", "scratch"];
    let sizes = [1, 5, 10, 25, 50, 100];

    let mut rng = Rng(0xA1E9_F1AD_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let q = *rng.pick(&queries);
        let ext = *rng.pick(&exts);
        let (k_word, k_val) = *rng.pick(&kinds);
        let dir = *rng.pick(&dirs);
        let mb = *rng.pick(&sizes);

        let (prompt, cmd_json) = match rng.range(0, 9) {
            // Simple name search
            0 => {
                let p = match rng.range(0, 2) {
                    0 => format!("find {q}"),
                    1 => format!("find files named {q}"),
                    _ => format!("locate {q}"),
                };
                (p, format!(r#"{{"cmd":"find","query":"{q}"}}"#))
            }
            // Name + ext
            1 => {
                let p = match rng.range(0, 1) {
                    0 => format!("find {ext} files named {q}"),
                    _ => format!("find {q} {ext}"),
                };
                (p, format!(r#"{{"cmd":"find","query":"{q}","ext":"{ext}"}}"#))
            }
            // Kind in dir
            2 => {
                let p = match rng.range(0, 1) {
                    0 => format!("find {k_word} in {dir}"),
                    _ => format!("show {k_word} in {dir}"),
                };
                (p, format!(r#"{{"cmd":"find","kind":"{k_val}","dir":"{dir}"}}"#))
            }
            // Recent by time window
            3 => {
                let (tw, days) = *rng.pick(&[("today", 1), ("this week", 7), ("this month", 30)]);
                let p = format!("recent {k_word} from {tw}");
                (p, format!(r#"{{"cmd":"recent","kind":"{k_val}","within_days":{days}}}"#))
            }
            // Recent ext in dir
            4 => {
                let p = format!("recent {ext} files in {dir}");
                (p, format!(r#"{{"cmd":"recent","ext":"{ext}","dir":"{dir}"}}"#))
            }
            // Largest files
            5 => {
                let p = match rng.range(0, 2) {
                    0 => format!("largest {k_word}"),
                    1 => format!("biggest {k_word}"),
                    _ => format!("largest {k_word} in {dir}"),
                };
                if p.contains(" in ") {
                    (p, format!(r#"{{"cmd":"largest","kind":"{k_val}","dir":"{dir}"}}"#))
                } else {
                    (p, format!(r#"{{"cmd":"largest","kind":"{k_val}"}}"#))
                }
            }
            // Files over X MB
            6 => {
                let p = format!("find {k_word} over {mb}mb");
                (p, format!(r#"{{"cmd":"find","kind":"{k_val}","min_mb":{mb},"sort":"largest"}}"#))
            }
            // Name in dir
            7 => {
                let p = format!("find {q} in {dir}");
                (p, format!(r#"{{"cmd":"find","query":"{q}","dir":"{dir}"}}"#))
            }
            // Index refresh
            8 => {
                let p = *rng.pick(&["reindex files", "refresh file index", "index my files", "update file index"]);
                (p.to_string(), r#"{"cmd":"index"}"#.to_string())
            }
            // Index stats
            _ => {
                let p = *rng.pick(&["file index stats", "how many files indexed", "find stats"]);
                (p.to_string(), r#"{"cmd":"stats"}"#.to_string())
            }
        };

        let _: FindCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
