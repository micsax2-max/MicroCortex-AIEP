use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_fs::FsCommand;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let idx = (self.next_u64() as usize) % items.len();
        &items[idx]
    }
    fn usize_in(&mut self, lo: usize, hi: usize) -> usize {
        lo + ((self.next_u64() as usize) % (hi - lo + 1))
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data/fs_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3000);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create output dir");
        }
    }

    let dirs = [
        "/tmp/demo",
        "/tmp/work",
        "/tmp/shots",
        "/tmp/out",
        "/tmp/docs",
        "/Users/demo/Desktop",
        "/Users/demo/Downloads",
        "/Users/demo/Pictures",
        "/Users/demo/Notes",
        "/var/tmp/cache",
        "./examples",
        "./data",
    ];
    let files = [
        "notes.txt",
        "readme.md",
        "shot.png",
        "photo.jpg",
        "report.pdf",
        "config.json",
        "main.rs",
        "track.wav",
        "clip.mp4",
        "draft.txt",
        "banner.png",
        "log.txt",
    ];
    let exts = ["png", "jpg", "txt", "md", "rs", "json", "pdf", "wav"];
    let queries = ["shot", "screen", "photo", "note", "report", "draft", "log", "test", "banner", "main"];
    let tags = ["important", "todo", "keep", "archive", "draft", "final", "review", "favorite"];
    let subdirs = ["archive", "backup", "edited", "new", "exports", "tmp"];

    let mut rng = Rng::new(0xA1E9_F500_2026);
    let mut writer = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let dir = *rng.pick(&dirs);
        let dir2 = *rng.pick(&dirs);
        let file = *rng.pick(&files);
        let file2 = *rng.pick(&files);
        let full = format!("{dir}/{file}");
        let full2 = format!("{dir2}/{file2}");
        let ext = *rng.pick(&exts);
        let query = *rng.pick(&queries);
        let tag = *rng.pick(&tags);
        let sub = *rng.pick(&subdirs);

        let (prompt, cmd_json) = match rng.usize_in(0, 8) {
            // list
            0 => {
                let p = match rng.usize_in(0, 3) {
                    0 => format!("list files in {dir}"),
                    1 => format!("list {dir}"),
                    2 => format!("show contents of {dir}"),
                    _ => format!("ls {dir}"),
                };
                (p, format!(r#"{{"cmd":"list","path":"{dir}"}}"#))
            }
            // stat
            1 => {
                let p = match rng.usize_in(0, 2) {
                    0 => format!("stat {full}"),
                    1 => format!("file info for {full}"),
                    _ => format!("check size of {full}"),
                };
                (p, format!(r#"{{"cmd":"stat","path":"{full}"}}"#))
            }
            // search (query only or query + ext)
            2 => {
                if rng.usize_in(0, 1) == 0 {
                    let p = match rng.usize_in(0, 2) {
                        0 => format!("search {query} in {dir}"),
                        1 => format!("find {query} in {dir}"),
                        _ => format!("search for {query} files in {dir}"),
                    };
                    (p, format!(r#"{{"cmd":"search","path":"{dir}","query":"{query}"}}"#))
                } else {
                    let p = format!("search {ext} files named {query} in {dir}");
                    (
                        p,
                        format!(r#"{{"cmd":"search","path":"{dir}","query":"{query}","ext":"{ext}"}}"#),
                    )
                }
            }
            // find_recent
            3 => match rng.usize_in(0, 4) {
                0 => (
                    format!("find recent {ext} in {dir}"),
                    format!(r#"{{"cmd":"find_recent","path":"{dir}","ext":"{ext}"}}"#),
                ),
                1 => (
                    format!("newest {ext} in {dir}"),
                    format!(r#"{{"cmd":"find_recent","path":"{dir}","ext":"{ext}"}}"#),
                ),
                2 => (
                    format!("latest {ext} file in {dir}"),
                    format!(r#"{{"cmd":"find_recent","path":"{dir}","ext":"{ext}"}}"#),
                ),
                3 => (
                    format!("most recent file in {dir}"),
                    format!(r#"{{"cmd":"find_recent","path":"{dir}"}}"#),
                ),
                _ => (
                    format!("latest {query} {ext} in {dir}"),
                    format!(r#"{{"cmd":"find_recent","path":"{dir}","ext":"{ext}","query":"{query}"}}"#),
                ),
            },
            // read_text
            4 => {
                let p = match rng.usize_in(0, 2) {
                    0 => format!("read {full}"),
                    1 => format!("show text of {full}"),
                    _ => format!("read file {full}"),
                };
                (p, format!(r#"{{"cmd":"read_text","path":"{full}"}}"#))
            }
            // mkdir
            5 => {
                let target = format!("{dir}/{sub}");
                let p = match rng.usize_in(0, 2) {
                    0 => format!("mkdir {target}"),
                    1 => format!("create folder {target}"),
                    _ => format!("make directory {target}"),
                };
                (p, format!(r#"{{"cmd":"mkdir","path":"{target}"}}"#))
            }
            // copy
            6 => {
                let p = match rng.usize_in(0, 1) {
                    0 => format!("copy {full} to {full2}"),
                    _ => format!("cp {full} {full2}"),
                };
                (p, format!(r#"{{"cmd":"copy","src":"{full}","dst":"{full2}"}}"#))
            }
            // move
            7 => {
                let p = match rng.usize_in(0, 1) {
                    0 => format!("move {full} to {full2}"),
                    _ => format!("mv {full} {full2}"),
                };
                (p, format!(r#"{{"cmd":"move","src":"{full}","dst":"{full2}"}}"#))
            }
            // tag
            _ => {
                let p = match rng.usize_in(0, 1) {
                    0 => format!("tag {full} as {tag}"),
                    _ => format!("add tag {tag} to {full}"),
                };
                (p, format!(r#"{{"cmd":"tag","path":"{full}","tag":"{tag}"}}"#))
            }
        };

        // Guarantee every generated row deserializes cleanly as FsCommand.
        let _: FsCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid generated JSON {cmd_json}: {e}"));

        writeln!(writer, "{prompt}\t{cmd_json}").expect("write row");
    }
    writer.flush().expect("flush tsv");
    println!("wrote {count} verified rows to {}", out_path.display());
}
