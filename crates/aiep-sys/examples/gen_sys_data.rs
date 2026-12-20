use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_sys::SysCommand;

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
    let out_path = args.get(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("data/sys_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2500);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let levels = [0, 10, 15, 20, 25, 30, 40, 50, 60, 70, 75, 80, 90, 100];
    let titles = ["Swarm", "Alert", "Build", "Done", "Reminder", "Timer", "System"];
    let messages = ["Build finished", "Task complete", "Check inbox", "Time is up", "Export ready", "Backup done"];
    let clips = ["hello world", "done", "https://example.com", "ok", "test clip", "notes"];

    let mut rng = Rng(0xA1E9_5750_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let lvl = *rng.pick(&levels);
        let title = *rng.pick(&titles);
        let msg = *rng.pick(&messages);
        let clip = *rng.pick(&clips);

        let (prompt, cmd_json) = match rng.range(0, 8) {
            0 => {
                let p = *rng.pick(&["system info", "sysinfo", "show system info", "computer info", "host info"]);
                (p.to_string(), r#"{"cmd":"info"}"#.to_string())
            }
            1 => {
                let p = *rng.pick(&["get volume", "check volume", "what is the volume", "current volume"]);
                (p.to_string(), r#"{"cmd":"get_volume"}"#.to_string())
            }
            2 => {
                let p = *rng.pick(&["battery", "check battery", "get battery", "battery level", "battery status"]);
                (p.to_string(), r#"{"cmd":"get_battery"}"#.to_string())
            }
            3 => {
                let p = *rng.pick(&["get clipboard", "read clipboard", "paste clipboard", "show clipboard"]);
                (p.to_string(), r#"{"cmd":"get_clipboard"}"#.to_string())
            }
            4 => {
                let p = match rng.range(0, 2) {
                    0 => format!("set volume to {lvl}"),
                    1 => format!("volume {lvl}"),
                    _ => format!("change volume {lvl}%"),
                };
                (p, format!(r#"{{"cmd":"set_volume","level":{lvl}}}"#))
            }
            5 => {
                if rng.range(0, 1) == 0 {
                    let p = *rng.pick(&["mute", "mute audio", "mute volume", "silence sound"]);
                    (p.to_string(), r#"{"cmd":"set_mute","muted":true}"#.to_string())
                } else {
                    let p = *rng.pick(&["unmute", "unmute audio", "unmute volume"]);
                    (p.to_string(), r#"{"cmd":"set_mute","muted":false}"#.to_string())
                }
            }
            6 => {
                let p = match rng.range(0, 1) {
                    0 => format!("set brightness to {lvl}"),
                    _ => format!("brightness {lvl}"),
                };
                (p, format!(r#"{{"cmd":"set_brightness","level":{lvl}}}"#))
            }
            7 => {
                let p = format!("copy to clipboard {clip}");
                (p, format!(r#"{{"cmd":"set_clipboard","text":"{clip}"}}"#))
            }
            _ => {
                let p = match rng.range(0, 1) {
                    0 => format!("notify {title}: {msg}"),
                    _ => format!("send notification {title} - {msg}"),
                };
                (p, format!(r#"{{"cmd":"notify","title":"{title}","message":"{msg}"}}"#))
            }
        };

        let _: SysCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
