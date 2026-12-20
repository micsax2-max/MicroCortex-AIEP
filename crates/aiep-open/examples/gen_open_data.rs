use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_open::OpenCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/open_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let paths = [
        "/tmp/out/edited_shot.png",
        "/tmp/shots/latest_shot.png",
        "/tmp/docs/notes.txt",
        "/tmp/demo/report.pdf",
        "~/Desktop/shot.png",
        "~/Downloads/photo.jpg",
        "~/Documents/readme.md",
    ];
    let apps = ["Preview", "TextEdit", "Safari", "Notes", "Finder", "QuickTime Player"];

    let mut rng = Rng(0xA1E9_09E4_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let path = *rng.pick(&paths);
        let app = *rng.pick(&apps);

        let (prompt, cmd_json) = match rng.range(0, 3) {
            0 => {
                let p = match rng.range(0, 1) {
                    0 => format!("open {path}"),
                    _ => format!("open file {path}"),
                };
                (p, format!(r#"{{"cmd":"open","path":"{path}"}}"#))
            }
            1 => {
                let p = format!("open {path} with {app}");
                (p, format!(r#"{{"cmd":"open","path":"{path}","app":"{app}"}}"#))
            }
            2 => {
                let p = match rng.range(0, 1) {
                    0 => format!("reveal {path} in finder"),
                    _ => format!("show {path} in finder"),
                };
                (p, format!(r#"{{"cmd":"reveal","path":"{path}"}}"#))
            }
            _ => {
                let p = *rng.pick(&["opener info", "open status"]);
                (p.to_string(), r#"{"cmd":"info"}"#.to_string())
            }
        };

        let _: OpenCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
