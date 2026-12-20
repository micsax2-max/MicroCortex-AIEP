use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_wm::WmCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/wm_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let apps = ["Safari", "Terminal", "Notes", "Finder", "Code", "Music", "Calculator", "Preview"];
    let regions = ["left", "right", "top", "bottom", "full", "center"];

    let mut rng = Rng(0xA1E9_776D_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let app = *rng.pick(&apps);
        let region = *rng.pick(&regions);
        let ws = rng.range(1, 6);

        let (prompt, cmd_json) = match rng.range(0, 5) {
            0 => {
                let p = *rng.pick(&["list windows", "show windows", "open windows"]);
                (p.to_string(), r#"{"cmd":"list"}"#.to_string())
            }
            1 => {
                let p = *rng.pick(&["active window", "current window", "which app is focused"]);
                (p.to_string(), r#"{"cmd":"active"}"#.to_string())
            }
            2 => {
                let p = match rng.range(0, 1) {
                    0 => format!("focus {app}"),
                    _ => format!("switch to {app}"),
                };
                (p, format!(r#"{{"cmd":"focus","app":"{app}"}}"#))
            }
            3 => {
                let p = match rng.range(0, 2) {
                    0 => format!("tile {app} {region}"),
                    1 => format!("snap {app} to {region}"),
                    _ => format!("move {app} to {region} half"),
                };
                (p, format!(r#"{{"cmd":"tile","app":"{app}","region":"{region}"}}"#))
            }
            4 => (format!("minimize {app}"), format!(r#"{{"cmd":"minimize","app":"{app}"}}"#)),
            _ => (format!("workspace {ws}"), format!(r#"{{"cmd":"workspace","index":{ws}}}"#)),
        };

        let _: WmCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
