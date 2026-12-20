use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_medic::MedicCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/medic_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let names = ["aurora.png", "notes.txt", "budget.pdf", "shot.png", "report.md", "config.json"];
    let mut rng = Rng(0xA1E9_3ED1_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let name = *rng.pick(&names);
        let (prompt, cmd_json) = match rng.range(0, 2) {
            0 => {
                let p = match rng.range(0, 1) {
                    0 => format!("diagnose missing {name}"),
                    _ => format!("why cant we find {name}"),
                };
                (
                    p,
                    format!(r#"{{"cmd":"diagnose","engine":"find","task":"find {name}","error":"not found"}}"#),
                )
            }
            1 => {
                let p = *rng.pick(&["recall solutions", "show learned solutions", "medic solutions"]);
                (p.to_string(), r#"{"cmd":"recall_solutions","query":""}"#.to_string())
            }
            _ => {
                let p = *rng.pick(&["medic stats", "recovery stats"]);
                (p.to_string(), r#"{"cmd":"stats"}"#.to_string())
            }
        };
        let _: MedicCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
