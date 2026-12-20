use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/intent_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(12_000);
    let registry_dir = args
        .get(3)
        .cloned()
        .unwrap_or_else(|| "registry".to_string());

    let mut pairs: Vec<(String, String)> = Vec::new();

    // Helper to add a natural-language intent -> RouteStep JSON
    let mut add = |prompt: &str, target: &str, task: &str| {
        let step = json!({ "target": target, "task": task }).to_string();
        pairs.push((prompt.to_string(), step));
    };

    // 1. Everyday Natural Intents -> Core Specialists
    let core_intents: &[(&[&str], &str, &str)] = &[
        // Notes drone (everyday phrasing!)
        (&["open a new note", "create a new note", "make a new note", "start a new note", "write a note", "take a note", "jot down a note", "add a note"],
         "notes/notes", r#"{"cmd":"run","action":"new_note"}"#),
        (&["show my notes", "list my notes", "what notes do i have", "open my recent notes", "check my notes"],
         "notes/notes", r#"{"cmd":"run","action":"list_notes"}"#),
        (&["open notes", "launch notes", "switch to notes", "bring up notes"],
         "notes/notes", r#"{"cmd":"run","action":"activate"}"#),

        // Settings & System
        (&["enable dark mode", "turn on dark mode", "switch to dark mode", "dark mode on", "make the screen dark"],
         "settings", r#"{"cmd":"nl","text":"enable dark mode"}"#),
        (&["disable dark mode", "turn off dark mode", "switch to light mode", "light mode on"],
         "settings", r#"{"cmd":"nl","text":"disable dark mode"}"#),
        (&["mute the sound", "mute volume", "turn off sound", "silence audio"],
         "sys", r#"{"cmd":"set_mute","muted":true}"#),
        (&["unmute the sound", "unmute volume", "turn sound back on"],
         "sys", r#"{"cmd":"set_mute","muted":false}"#),
        (&["set volume to 50", "turn volume to half", "volume 50 percent"],
         "sys", r#"{"cmd":"set_volume","level":50}"#),
        (&["check battery", "how much battery is left", "battery level", "battery status"],
         "sys", r#"{"cmd":"get_battery"}"#),
        (&["show system info", "computer specs", "system status", "how is my mac doing"],
         "sys", r#"{"cmd":"info"}"#),

        // Windows & Processes
        (&["list open windows", "what windows are open", "show open windows", "which windows are visible"],
         "wm", r#"{"cmd":"list"}"#),
        (&["what window is active", "current window", "front window"],
         "wm", r#"{"cmd":"active"}"#),
        (&["list running processes", "what apps are running", "show running processes", "check processes"],
         "proc", r#"{"cmd":"list"}"#),

        // Files & Search
        (&["list files on desktop", "show my desktop files", "what is on my desktop"],
         "fs", r#"{"cmd":"list","path":"~/Desktop"}"#),
        (&["list files in downloads", "show my downloads", "what did i download"],
         "fs", r#"{"cmd":"list","path":"~/Downloads"}"#),
        (&["find recent files", "what files did i work on recently", "newest files"],
         "fs", r#"{"cmd":"find_recent","path":"~/Desktop"}"#),

        // Pixelmator Pro
        (&["remove background", "take the background off", "cut out the background", "remove background in pixelmator", "cutout subject"],
         "pixelmator", r#"{"cmd":"ml_action","action":"remove_background"}"#),
        (&["upscale image", "make this image higher resolution", "super resolution", "upscale photo in pixelmator"],
         "pixelmator", r#"{"cmd":"ml_action","action":"super_resolution"}"#),
        (&["enhance photo", "auto enhance image", "improve photo colors", "enhance in pixelmator"],
         "pixelmator", r#"{"cmd":"ml_action","action":"enhance"}"#),
        (&["denoise photo", "remove grain from image", "clean up image noise"],
         "pixelmator", r#"{"cmd":"ml_action","action":"denoise","intensity":0.5}"#),
        (&["select subject", "select the main object in pixelmator"],
         "pixelmator", r#"{"cmd":"ml_action","action":"select_subject"}"#),
        (&["export image as png", "save pixelmator image as png"],
         "pixelmator", r#"{"cmd":"export","format":"PNG"}"#),
        (&["export image for web", "export as webp"],
         "pixelmator", r#"{"cmd":"export","format":"WebP","for_web":true}"#),
        (&["pixelmator status", "what is open in pixelmator"],
         "pixelmator", r#"{"cmd":"status"}"#),

        // Music drone
        (&["play music", "pause music", "toggle music playback", "resume music"],
         "music/music", r#"{"cmd":"run","action":"play_pause"}"#),
        (&["next song", "skip this track", "play the next song"],
         "music/music", r#"{"cmd":"run","action":"next_track"}"#),
        (&["what song is playing", "now playing", "current track"],
         "music/music", r#"{"cmd":"run","action":"now_playing"}"#),

        // Safari drone
        (&["what webpage is open", "current safari tab", "current url in safari"],
         "safari/safari", r#"{"cmd":"run","action":"current_url"}"#),
        (&["open safari", "launch safari", "switch to safari"],
         "safari/safari", r#"{"cmd":"run","action":"activate"}"#),

        // Git CLI drone
        (&["check git status", "git status", "what changed in git", "repo status"],
         "git/git", r#"{"cmd":"run","action":"status"}"#),
        (&["which branch am i on", "list git branches", "show branches"],
         "git/git", r#"{"cmd":"run","action":"branch"}"#),
        (&["show recent commits", "git log", "commit history"],
         "git/git", r#"{"cmd":"run","action":"log"}"#),
        (&["show git diff", "what files changed", "git changes"],
         "git/git", r#"{"cmd":"run","action":"diff"}"#),

        // Brew CLI drone
        (&["list installed brew packages", "brew list", "what homebrew packages do i have"],
         "brew/brew", r#"{"cmd":"run","action":"list"}"#),
        (&["check outdated brew packages", "brew outdated", "what needs updating in brew"],
         "brew/brew", r#"{"cmd":"run","action":"outdated"}"#),

        // Voice / Speech
        (&["read what i copied", "read my clipboard", "read clipboard aloud", "speak clipboard"],
         "voice", r#"{"cmd":"read_clipboard"}"#),
        (&["stop speaking", "be quiet", "stop talking", "silence voice"],
         "voice", r#"{"cmd":"stop"}"#),
        (&["list available voices", "what voices do you have", "show voices"],
         "voice", r#"{"cmd":"voices"}"#),
        (&["voice status", "check voice settings"],
         "voice", r#"{"cmd":"status"}"#),

        // Colony Management (Queen, Scout, Dream, Coach, Teach, Guard, Hive, Mesh)
        (&["discover scriptable apps", "what apps can you hatch", "find apps for drones"],
         "queen", r#"{"cmd":"discover_apps"}"#),
        (&["list my drones", "show hatched drones", "what drones do i have"],
         "queen", r#"{"cmd":"list_drones"}"#),
        (&["scout for new apps", "scout scan", "check unintegrated apps"],
         "scout", r#"{"cmd":"scan","include_integrated":false}"#),
        (&["scout cli tools", "find dev tools", "scan command line tools"],
         "scout", r#"{"cmd":"scan_cli","include_integrated":false}"#),
        (&["dream status", "colony nurse status", "check probation drones"],
         "dream", r#"{"cmd":"status"}"#),
        (&["dream now", "promote proven drones", "run a dream cycle"],
         "dream", r#"{"cmd":"dream","min_idle_secs":0,"promote_probation":true,"tighten_models":false}"#),
        (&["coach status", "check drone exam scores", "how are my drones scoring"],
         "coach", r#"{"cmd":"status"}"#),
        (&["start autonomous coaching", "activate drone coach", "coach drones automatically"],
         "coach", r#"{"cmd":"start","interval_secs":300,"batch":2,"auto_promote":true}"#),
        (&["stop autonomous coaching", "pause drone coach"],
         "coach", r#"{"cmd":"stop"}"#),
        (&["audit startup items", "scan for malware", "check launch agents", "security audit"],
         "guard", r#"{"cmd":"audit_persistence"}"#),
        (&["brain stats", "how many neurons do i have", "hive status", "pinhead brain stats"],
         "hive", r#"{"cmd":"brain_stats"}"#),
        (&["benchmark hive", "test brain speed", "benchmark hnsw"],
         "hive", r#"{"cmd":"benchmark","queries":50,"top_k":5}"#),
        (&["show synapses", "show brain wiring", "strongest neural pathways"],
         "hive", r#"{"cmd":"synapses","limit":20}"#),
        (&["mesh peers", "list network peers", "show connected machines"],
         "mesh", r#"{"cmd":"peers"}"#),
        (&["ping peers", "check other machines on network"],
         "mesh", r#"{"cmd":"ping"}"#),
    ];

    let polite_prefixes = ["", "please ", "can you ", "could you ", "hey swarm "];
    for (phrases, target, task) in core_intents {
        for p in *phrases {
            for pre in polite_prefixes {
                add(&format!("{pre}{p}"), target, task);
            }
        }
    }

    // 2. Auto-harvest every hatched drone in `registry/*/dna.json`!
    let reg_path = Path::new(&registry_dir);
    if let Ok(entries) = fs::read_dir(reg_path) {
        for ent in entries.flatten() {
            let dir = ent.path();
            let dna_path = dir.join("dna.json");
            if !dir.is_dir() || !dna_path.is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&dna_path) else {
                continue;
            };
            let Ok(dna) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let slug = dna.get("name").and_then(Value::as_str).unwrap_or("");
            let app = dna.get("app").and_then(Value::as_str).unwrap_or(slug);
            if slug.is_empty() {
                continue;
            }
            let target = format!("{slug}/{slug}");
            if let Some(actions) = dna.get("actions").and_then(Value::as_array) {
                for act in actions {
                    let aname = act.get("name").and_then(Value::as_str).unwrap_or("");
                    if aname.is_empty() {
                        continue;
                    }
                    let task = json!({ "cmd": "run", "action": aname }).to_string();
                    add(&format!("{} {}", app.to_ascii_lowercase(), aname.replace('_', " ")), &target, &task);
                    if let Some(phrases) = act.get("phrases").and_then(Value::as_array) {
                        for ph in phrases.iter().filter_map(Value::as_str).take(4) {
                            let pl = ph.to_ascii_lowercase();
                            if pl.contains(&app.to_ascii_lowercase()) || pl.contains(slug) {
                                add(&pl, &target, &task);
                            } else {
                                add(&format!("{pl} in {}", app.to_ascii_lowercase()), &target, &task);
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(parent) = Path::new(&out_path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let file = File::create(&out_path).expect("create intent dataset");
    let mut w = BufWriter::new(file);
    let unique = pairs.len();
    for i in 0..count {
        let (p, t) = &pairs[i % unique];
        writeln!(w, "{p}\t{t}").expect("write row");
    }
    w.flush().expect("flush");
    println!("wrote {count} intent rows ({unique} unique phrasings across core + registry drones) to {out_path}");
}
