use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use aiep_settings::SettingsCommand;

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
        .unwrap_or_else(|| PathBuf::from("data/settings_data.tsv"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3500);

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).expect("create dir");
        }
    }

    let levels = [0, 10, 20, 25, 30, 40, 50, 60, 70, 75, 80, 90, 100];
    let dock_sizes = [24, 32, 40, 48, 56, 64, 80, 96];
    let positions = ["left", "bottom", "right"];

    let mut rng = Rng(0xA1E9_5E77_2026);
    let mut w = BufWriter::new(File::create(&out_path).expect("create tsv"));

    for _ in 0..count {
        let lvl = *rng.pick(&levels);
        let dsz = *rng.pick(&dock_sizes);
        let pos = *rng.pick(&positions);

        let (prompt, cmd_json) = match rng.range(0, 13) {
            0 => {
                if rng.range(0, 1) == 0 {
                    let p = *rng.pick(&["turn on dark mode", "enable dark mode", "switch to dark mode", "dark mode on"]);
                    (p.to_string(), r#"{"cmd":"set","key":"appearance.dark_mode","value":true}"#.to_string())
                } else {
                    let p = *rng.pick(&["turn off dark mode", "disable dark mode", "switch to light mode", "light mode on"]);
                    (p.to_string(), r#"{"cmd":"set","key":"appearance.dark_mode","value":false}"#.to_string())
                }
            }
            1 => {
                let p = *rng.pick(&["toggle dark mode", "flip dark mode"]);
                (p.to_string(), r#"{"cmd":"toggle","key":"appearance.dark_mode"}"#.to_string())
            }
            2 => {
                let p = *rng.pick(&["is dark mode on", "check dark mode", "get dark mode"]);
                (p.to_string(), r#"{"cmd":"get","key":"appearance.dark_mode"}"#.to_string())
            }
            3 => {
                let p = format!("set audio volume to {lvl}");
                (p, format!(r#"{{"cmd":"set","key":"audio.volume","value":{lvl}}}"#))
            }
            4 => {
                let p = format!("set display brightness to {lvl}");
                (p, format!(r#"{{"cmd":"set","key":"display.brightness","value":{lvl}}}"#))
            }
            5 => {
                if rng.range(0, 1) == 0 {
                    let p = *rng.pick(&["turn on wifi", "enable wifi", "wifi on"]);
                    (p.to_string(), r#"{"cmd":"set","key":"network.wifi","value":true}"#.to_string())
                } else {
                    let p = *rng.pick(&["turn off wifi", "disable wifi", "wifi off"]);
                    (p.to_string(), r#"{"cmd":"set","key":"network.wifi","value":false}"#.to_string())
                }
            }
            6 => {
                if rng.range(0, 1) == 0 {
                    let p = *rng.pick(&["turn on bluetooth", "enable bluetooth", "bluetooth on"]);
                    (p.to_string(), r#"{"cmd":"set","key":"network.bluetooth","value":true}"#.to_string())
                } else {
                    let p = *rng.pick(&["turn off bluetooth", "disable bluetooth", "bluetooth off"]);
                    (p.to_string(), r#"{"cmd":"set","key":"network.bluetooth","value":false}"#.to_string())
                }
            }
            7 => {
                if rng.range(0, 1) == 0 {
                    let p = *rng.pick(&["autohide dock", "hide the dock", "enable dock autohide"]);
                    (p.to_string(), r#"{"cmd":"set","key":"dock.autohide","value":true}"#.to_string())
                } else {
                    let p = *rng.pick(&["always show dock", "disable dock autohide", "show the dock"]);
                    (p.to_string(), r#"{"cmd":"set","key":"dock.autohide","value":false}"#.to_string())
                }
            }
            8 => {
                if rng.range(0, 1) == 0 {
                    (format!("set dock size to {dsz}"), format!(r#"{{"cmd":"set","key":"dock.size","value":{dsz}}}"#))
                } else {
                    (format!("move dock to {pos}"), format!(r#"{{"cmd":"set","key":"dock.position","value":"{pos}"}}"#))
                }
            }
            9 => {
                if rng.range(0, 1) == 0 {
                    let p = *rng.pick(&["show hidden files", "enable hidden files"]);
                    (p.to_string(), r#"{"cmd":"set","key":"finder.show_hidden","value":true}"#.to_string())
                } else {
                    let p = *rng.pick(&["hide hidden files", "disable hidden files"]);
                    (p.to_string(), r#"{"cmd":"set","key":"finder.show_hidden","value":false}"#.to_string())
                }
            }
            10 => {
                if rng.range(0, 1) == 0 {
                    let p = *rng.pick(&["show file extensions", "enable file extensions"]);
                    (p.to_string(), r#"{"cmd":"set","key":"finder.show_extensions","value":true}"#.to_string())
                } else {
                    let p = *rng.pick(&["hide file extensions", "disable file extensions"]);
                    (p.to_string(), r#"{"cmd":"set","key":"finder.show_extensions","value":false}"#.to_string())
                }
            }
            11 => {
                if rng.range(0, 1) == 0 {
                    let p = *rng.pick(&["enable low power mode", "turn on low power mode"]);
                    (p.to_string(), r#"{"cmd":"set","key":"power.low_power_mode","value":true}"#.to_string())
                } else {
                    let p = *rng.pick(&["disable low power mode", "turn off low power mode"]);
                    (p.to_string(), r#"{"cmd":"set","key":"power.low_power_mode","value":false}"#.to_string())
                }
            }
            12 => {
                let p = *rng.pick(&["get timezone", "what is the timezone", "check timezone"]);
                (p.to_string(), r#"{"cmd":"get","key":"system.timezone"}"#.to_string())
            }
            _ => {
                let p = *rng.pick(&["list settings", "show settings", "available settings", "list setting keys"]);
                (p.to_string(), r#"{"cmd":"list_keys"}"#.to_string())
            }
        };

        let _: SettingsCommand = serde_json::from_str(&cmd_json)
            .unwrap_or_else(|e| panic!("invalid JSON {cmd_json}: {e}"));
        writeln!(w, "{prompt}\t{cmd_json}").expect("write");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {}", out_path.display());
}
