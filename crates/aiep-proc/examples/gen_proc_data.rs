use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_proc::ProcCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/proc_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let names = ["safari", "finder", "notes", "terminal", "music", "python", "cargo", "node", "chrome", "code"];
    let apps = ["Calculator", "Notes", "Safari", "Terminal", "Finder", "Music", "TextEdit", "Preview"];
    let pids = [120, 456, 789, 1024, 2048, 4321, 9001, 12345];

    let mut rng = Rng(0xA1E9_920C_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let name = *rng.pick(&names);
        let app = *rng.pick(&apps);
        let pid = *rng.pick(&pids);

        let (prompt, cmd_json) = match rng.range(0, 5) {
            0 => {
                let p = *rng.pick(&["list processes", "running processes", "show processes", "ps"]);
                (p.to_string(), r#"{"cmd":"list"}"#.to_string())
            }
            1 => {
                let p = match rng.range(0, 1) {
                    0 => format!("find process {name}"),
                    _ => format!("list {name} processes"),
                };
                (p, format!(r#"{{"cmd":"list","query":"{name}"}}"#))
            }
            2 => {
                if rng.range(0, 1) == 0 {
                    let p = match rng.range(0, 1) {
                        0 => format!("is {name} running"),
                        _ => format!("status of {name}"),
                    };
                    (p, format!(r#"{{"cmd":"status","name":"{name}"}}"#))
                } else {
                    (format!("status of pid {pid}"), format!(r#"{{"cmd":"status","pid":{pid}}}"#))
                }
            }
            3 => {
                let p = match rng.range(0, 2) {
                    0 => format!("launch {app}"),
                    1 => format!("open {app}"),
                    _ => format!("start {app}"),
                };
                (p, format!(r#"{{"cmd":"launch","app":"{app}"}}"#))
            }
            4 => {
                if rng.range(0, 1) == 0 {
                    (format!("stop {name}"), format!(r#"{{"cmd":"stop","name":"{name}","force":false}}"#))
                } else {
                    (format!("stop pid {pid}"), format!(r#"{{"cmd":"stop","pid":{pid},"force":false}}"#))
                }
            }
            _ => {
                if rng.range(0, 1) == 0 {
                    (format!("force kill {name}"), format!(r#"{{"cmd":"stop","name":"{name}","force":true}}"#))
                } else {
                    (format!("kill pid {pid}"), format!(r#"{{"cmd":"stop","pid":{pid},"force":true}}"#))
                }
            }
        };

        let _: ProcCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
