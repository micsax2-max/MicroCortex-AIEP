use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_guard::GuardCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/guard_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let dirs = ["~/Downloads", "~/Desktop", "~/Documents", "/tmp/inbox", "/tmp/demo"];
    let files = [
        "/tmp/inbox/install.sh",
        "/tmp/demo/script.sh",
        "~/Downloads/setup.command",
        "~/Downloads/invoice.pdf.sh",
        "~/Desktop/notes.txt",
    ];

    let mut rng = Rng(0xA1E9_60A2_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let dir = *rng.pick(&dirs);
        let file = *rng.pick(&files);

        let (prompt, cmd_json) = match rng.range(0, 3) {
            0 => {
                let p = match rng.range(0, 2) {
                    0 => format!("scan {dir}"),
                    1 => format!("scan folder {dir}"),
                    _ => format!("check {dir} for threats"),
                };
                (p, format!(r#"{{"cmd":"scan_dir","path":"{dir}"}}"#))
            }
            1 => {
                let p = match rng.range(0, 1) {
                    0 => format!("scan file {file}"),
                    _ => format!("check {file}"),
                };
                (p, format!(r#"{{"cmd":"scan_file","path":"{file}"}}"#))
            }
            2 => {
                let p = *rng.pick(&[
                    "audit persistence",
                    "check startup items",
                    "audit launch agents",
                    "scan startup items",
                ]);
                (p.to_string(), r#"{"cmd":"audit_persistence"}"#.to_string())
            }
            _ => {
                let p = format!("quarantine {file}");
                (p, format!(r#"{{"cmd":"quarantine","path":"{file}"}}"#))
            }
        };

        let _: GuardCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
