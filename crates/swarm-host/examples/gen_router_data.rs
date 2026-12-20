use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use serde_json::json;
use swarm_host::RouteStep;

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
    let out_path = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data/router_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3500);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let dirs = ["/tmp/shots", "/tmp/demo", "/tmp/docs", "/tmp/work", "/Users/demo/Desktop", "/Users/demo/Downloads"];
    let exts = ["png", "jpg", "txt", "md", "pdf", "rs"];
    let queries = ["shot", "note", "report", "draft", "log", "photo"];
    let radii = [2, 4, 6, 8, 12, 20];
    let levels = [10, 25, 40, 50, 75, 80, 100];
    let apps = ["Calculator", "Notes", "Safari", "Terminal", "Finder", "Music"];
    let procs = ["safari", "finder", "notes", "terminal", "python", "cargo", "node"];
    let typos = ["teh sworm", "no reson", "simplfy control", "like Grammaly", "i cant wait", "definately posible"];
    let words = ["AIEP", "pcai", "SpaceOS", "PhotoCraft", "serde", "tokio"];
    let colors = ["blue", "navy", "green", "purple", "red", "gold"];

    let mut rng = Rng(0xA1E9_2007_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let dir = *rng.pick(&dirs);
        let ext = *rng.pick(&exts);
        let q = *rng.pick(&queries);
        let r = *rng.pick(&radii);
        let lvl = *rng.pick(&levels);
        let app = *rng.pick(&apps);
        let proc_name = *rng.pick(&procs);
        let typo = *rng.pick(&typos);
        let word = *rng.pick(&words);
        let c1 = *rng.pick(&colors);
        let c2 = *rng.pick(&colors);

        let (prompt, steps) = match rng.range(0, 7) {
            // fs single-step
            0 => {
                let t = match rng.range(0, 4) {
                    0 => format!("list files in {dir}"),
                    1 => format!("newest {ext} in {dir}"),
                    2 => format!("find recent {ext} in {dir}"),
                    3 => format!("search {q} in {dir}"),
                    _ => format!("create folder {dir}/new"),
                };
                (t.clone(), json!([{"target":"fs","task":t}]))
            }
            // pcai single-step
            1 => {
                let t = match rng.range(0, 3) {
                    0 => format!("add gaussian blur radius {r}"),
                    1 => format!("add vignette strength 0.4"),
                    2 => format!("vertical gradient from {c1} to {c2}"),
                    _ => format!("paint canvas {c1}"),
                };
                (t.clone(), json!([{"target":"pcai","task":t}]))
            }
            // sys single-step
            2 => {
                let t = match rng.range(0, 4) {
                    0 => "show system info".to_string(),
                    1 => "check battery".to_string(),
                    2 => format!("set volume to {lvl}"),
                    3 => "mute audio".to_string(),
                    _ => "get clipboard".to_string(),
                };
                (t.clone(), json!([{"target":"sys","task":t}]))
            }
            // proc single-step
            3 => {
                let t = match rng.range(0, 3) {
                    0 => "list processes".to_string(),
                    1 => format!("is {proc_name} running"),
                    2 => format!("launch {app}"),
                    _ => format!("stop {proc_name}"),
                };
                (t.clone(), json!([{"target":"proc","task":t}]))
            }
            // spell single-step
            4 => {
                let t = match rng.range(0, 3) {
                    0 => format!("fix spelling: {typo}"),
                    1 => format!("check spelling: {typo}"),
                    2 => format!("add {word} to dictionary"),
                    _ => "list dictionary".to_string(),
                };
                (t.clone(), json!([{"target":"spell","task":t}]))
            }
            // 2-step chain: fs + sys
            5 => {
                let p = format!("list files in {dir} and show system info");
                (
                    p,
                    json!([
                        {"target":"fs","task":format!("list files in {dir}")},
                        {"target":"sys","task":"show system info"}
                    ]),
                )
            }
            // 2-step chain: sys + spell (fix clipboard)
            6 => {
                let p = *rng.pick(&[
                    "fix clipboard spelling",
                    "proofread clipboard",
                    "check clipboard and fix spelling",
                    "spellcheck my clipboard",
                ]);
                (
                    p.to_string(),
                    json!([
                        {"target":"sys","task":"get clipboard","save_as":"clip"},
                        {"target":"spell","task":"fix spelling: {{clip.content}}"}
                    ]),
                )
            }
            // 2-step chain: fs + pcai
            _ => {
                let p = format!("find recent {ext} in {dir} and add gaussian blur radius {r}");
                (
                    p,
                    json!([
                        {"target":"fs","task":format!("find recent {ext} in {dir}"),"save_as":"file"},
                        {"target":"pcai","task":format!("add gaussian blur radius {r}")}
                    ]),
                )
            }
        };

        let encoded = steps.to_string();
        let _: Vec<RouteStep> = serde_json::from_str(&encoded)
            .unwrap_or_else(|e| panic!("invalid RouteStep JSON {encoded}: {e}"));
        writeln!(w, "{prompt}\t{encoded}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified router rows to {}", out_path.display());
}
