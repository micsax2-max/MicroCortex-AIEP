use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_spell::SpellCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/spell_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let words = ["AIEP", "pcai", "PhotoCraft", "SoundCraft", "FilmCraft", "SpaceOS", "serde", "tokio", "wasmtime", "microai"];
    let samples = [
        "teh sworm",
        "no reson",
        "simplfy control",
        "like Grammaly",
        "i cant wait",
        "definately posible",
        "recieve the mesage",
        "speling check",
        "seperate files",
        "becuase it works",
    ];

    let mut rng = Rng(0xA1E9_59E1_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let word = *rng.pick(&words);
        let sample = *rng.pick(&samples);

        let (prompt, cmd_json) = match rng.range(0, 3) {
            0 => {
                let p = match rng.range(0, 2) {
                    0 => format!("fix spelling: {sample}"),
                    1 => format!("correct {sample}"),
                    _ => format!("fix text: {sample}"),
                };
                (p, format!(r#"{{"cmd":"fix","text":"{sample}"}}"#))
            }
            1 => {
                let p = match rng.range(0, 1) {
                    0 => format!("check spelling: {sample}"),
                    _ => format!("spellcheck {sample}"),
                };
                (p, format!(r#"{{"cmd":"check","text":"{sample}"}}"#))
            }
            2 => {
                let p = match rng.range(0, 2) {
                    0 => format!("add word {word}"),
                    1 => format!("add {word} to dictionary"),
                    _ => format!("learn word {word}"),
                };
                (p, format!(r#"{{"cmd":"add_word","word":"{word}"}}"#))
            }
            _ => {
                let p = *rng.pick(&["list dictionary", "show dictionary", "custom words", "my dictionary"]);
                (p.to_string(), r#"{"cmd":"list_dict"}"#.to_string())
            }
        };

        let _: SpellCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
