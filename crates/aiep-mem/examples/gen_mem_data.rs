use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_mem::MemCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/mem_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let keys = [
        "pref.blur",
        "pref.theme",
        "pref.volume",
        "last.shot",
        "last.edit",
        "project.active",
        "user.name",
        "note.todo",
        "recipe.blur",
    ];
    let vals = ["6", "8", "dark", "light", "50", "aiep-swarm", "Anne", "done"];
    let queries = ["blur", "theme", "volume", "shot", "edit", "project", "todo", "recipe", "pref"];

    let mut rng = Rng(0xA1E9_3E30_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let key = *rng.pick(&keys);
        let val = *rng.pick(&vals);
        let q = *rng.pick(&queries);

        let (prompt, cmd_json) = match rng.range(0, 6) {
            0 => {
                let p = match rng.range(0, 2) {
                    0 => format!("remember {key} is {val}"),
                    1 => format!("save memory {key} = {val}"),
                    _ => format!("drop breadcrumb {key} {val}"),
                };
                (p, format!(r#"{{"cmd":"drop","key":"{key}","value":"{val}"}}"#))
            }
            1 => {
                let p = match rng.range(0, 1) {
                    0 => format!("get memory {key}"),
                    _ => format!("what is {key}"),
                };
                (p, format!(r#"{{"cmd":"get","key":"{key}"}}"#))
            }
            2 => {
                let p = match rng.range(0, 2) {
                    0 => format!("recall {q}"),
                    1 => format!("search memory for {q}"),
                    _ => format!("remember anything about {q}"),
                };
                (p, format!(r#"{{"cmd":"recall","query":"{q}"}}"#))
            }
            3 => (format!("show trail for {key}"), format!(r#"{{"cmd":"trail","key":"{key}"}}"#)),
            4 => (format!("pin memory {key}"), format!(r#"{{"cmd":"pin","key":"{key}","pinned":true}}"#)),
            5 => (format!("forget {key}"), format!(r#"{{"cmd":"forget","key":"{key}"}}"#)),
            _ => {
                if rng.range(0, 1) == 0 {
                    ("memory stats".to_string(), r#"{"cmd":"stats"}"#.to_string())
                } else {
                    ("prune memory".to_string(), r#"{"cmd":"prune"}"#.to_string())
                }
            }
        };

        let _: MemCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
