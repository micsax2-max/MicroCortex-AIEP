use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use micro_ai::MicroAi;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::EngineSpec;
use crate::model_pool::ModelPool;
use crate::registry::RegistryTree;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteStep {
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_as: Option<String>,
    /// Optional sub-steps executed concurrently in a parallel fan-out group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parallel: Vec<RouteStep>,
}

pub trait Router: Send + Sync {
    fn route(&self, prompt: &str, engines: &[EngineSpec]) -> Result<Vec<RouteStep>, String>;
}

/// Deterministic keyword + explicit `@engine` router.
pub struct RuleRouter {
    pub fallback_engine: Option<String>,
}

impl RuleRouter {
    pub fn new(fallback_engine: Option<String>) -> Self {
        Self { fallback_engine }
    }
}

/// Parse an explicit `@engine <task>` override prefix if present.
pub fn parse_explicit_target(prompt: &str) -> Option<(String, String)> {
    let trimmed = prompt.trim();
    let rest = trimmed.strip_prefix('@')?;
    let mut parts = rest.splitn(2, char::is_whitespace);
    let target = parts.next()?.trim();
    let task = parts.next().unwrap_or("").trim();
    if target.is_empty() || task.is_empty() {
        return None;
    }
    Some((target.to_string(), task.to_string()))
}

/// Recognize natural-language `"find <X> and open/reveal/copy/paste/move ..."` prompts and emit
/// a lossless 2-step `find -> open/fs` Blackboard chain when the target engines are enabled.
pub fn parse_find_and_open_chain(prompt: &str, engines: &[EngineSpec]) -> Option<Vec<RouteStep>> {
    let has_find = engines.iter().any(|e| e.enabled && e.name == "find");
    if !has_find {
        return None;
    }
    let has_open = engines.iter().any(|e| e.enabled && e.name == "open");
    let has_fs = engines.iter().any(|e| e.enabled && e.name == "fs");
    let has_web = engines.iter().any(|e| e.enabled && e.name == "web");
    let has_clip = engines.iter().any(|e| e.enabled && e.name == "clip");
    let has_ask = engines.iter().any(|e| e.enabled && e.name == "ask");
    let has_pixelmator = engines.iter().any(|e| e.enabled && e.name == "pixelmator");
    let has_queen = engines.iter().any(|e| e.enabled && e.name == "queen");
    let has_scout = engines.iter().any(|e| e.enabled && e.name == "scout");
    let has_dream = engines.iter().any(|e| e.enabled && e.name == "dream");
    let has_teach = engines.iter().any(|e| e.enabled && e.name == "teach");
    let has_voice = engines.iter().any(|e| e.enabled && e.name == "voice");
    let has_coach = engines.iter().any(|e| e.enabled && e.name == "coach");
    let has_mesh = engines.iter().any(|e| e.enabled && e.name == "mesh");
    let has_hive = engines.iter().any(|e| e.enabled && e.name == "hive");
    let has_spell = engines.iter().any(|e| e.enabled && e.name == "spell");
    let has_dictate = engines.iter().any(|e| e.enabled && e.name == "dictate");
    let has_plan = engines.iter().any(|e| e.enabled && e.name == "plan");
    let has_screen = engines.iter().any(|e| e.enabled && e.name == "screen");
    let has_play = engines.iter().any(|e| e.enabled && e.name == "play");
    let has_studio = engines.iter().any(|e| e.enabled && e.name == "studio");

    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();

    // 000000l. Custom Rust Creative Studio Bridge ("open ui builder", "open space basic", "open video editor", "scaffold chess ui", "list studio projects")
    if has_studio && !lower.starts_with("ask ") {
        let is_studio = lower == "studio info"
            || lower == "list studio apps"
            || lower == "list studio projects"
            || lower == "list ui builder projects"
            || lower == "list space basic projects"
            || lower.contains("ui builder")
            || lower.contains("ui_builder")
            || lower.contains("egui_studio")
            || lower.contains("space basic")
            || lower.contains("space_basic")
            || lower.contains("video editor")
            || lower.contains("simple-video-editor")
            || lower.starts_with("scaffold ")
            || lower.starts_with("create ui project ");
        if is_studio {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "studio".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000k. Crow's Playground & Self-Play RL Gym ("play tictactoe", "self play ...", "move 5", "guess 1234", "take 2")
    if has_play && !lower.starts_with("ask ") {
        let is_play = lower == "play stats"
            || lower == "game stats"
            || lower == "play info"
            || lower == "new game"
            || lower.starts_with("new game ")
            || lower.starts_with("play tictactoe")
            || lower.starts_with("play tic tac toe")
            || lower.starts_with("play noughts")
            || lower.starts_with("play codebreaker")
            || lower.starts_with("play mastermind")
            || lower.starts_with("play nim")
            || lower.starts_with("play blackjack")
            || lower.starts_with("play cards")
            || lower.starts_with("play scrabble")
            || lower.starts_with("play chess")
            || lower == "open chess"
            || lower.starts_with("chess move ")
            || lower.starts_with("self play")
            || lower.starts_with("self-play")
            || lower.starts_with("train game")
            || lower.starts_with("guess ")
            || (lower.starts_with("move ") && trimmed.len() <= 8 && trimmed.chars().any(|c| ('1'..='9').contains(&c)))
            || (lower.starts_with("take ") && trimmed.len() <= 8 && trimmed.chars().any(|c| ('1'..='3').contains(&c)));
        if is_play {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "play".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000j. Screen & Vision OCR Specialist ("read my screen", "read this window", "copy screen text", "take a screenshot", "ocr <path>")
    if has_screen && !lower.starts_with("ask ") {
        let is_screen = lower == "screen info"
            || lower.starts_with("ocr ")
            || lower.starts_with("read my screen")
            || lower.starts_with("read the screen")
            || lower.starts_with("read screen")
            || lower.starts_with("see my screen")
            || lower.starts_with("look at my screen")
            || lower.starts_with("what is on my screen")
            || lower.starts_with("what's on my screen")
            || lower.starts_with("whats on my screen")
            || lower.starts_with("read active window")
            || lower.starts_with("read this window")
            || lower.starts_with("read the window")
            || lower.starts_with("what is in this window")
            || lower.starts_with("what's in this window")
            || lower.starts_with("copy screen text")
            || lower.starts_with("copy text from screen")
            || lower.starts_with("copy text from my screen")
            || lower.starts_with("copy text on screen")
            || lower.starts_with("copy window text")
            || lower.starts_with("take a screenshot")
            || lower.starts_with("take screenshot")
            || lower.starts_with("capture screen")
            || lower.starts_with("screenshot")
            || lower.starts_with("proofread scans")
            || lower.starts_with("proofread scanned")
            || lower.starts_with("batch ocr")
            || lower.starts_with("ocr folder");
        if is_screen {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "screen".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000i. Task-Splitter / Planner preview ("plan: ...", "split: ...", "split task ...", "break down ...")
    if has_plan && !lower.starts_with("ask ") {
        let is_plan = lower.starts_with("plan:")
            || lower.starts_with("plan ")
            || lower.starts_with("split:")
            || lower.starts_with("split task")
            || lower.starts_with("break down ")
            || lower == "plan info";
        if is_plan {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "plan".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000h. Dictation Specialist ("dictate: ...", "save dictation ...", "paste dictation ...", "dictation history")
    if has_dictate && !lower.starts_with("ask ") {
        let is_dictate = lower.starts_with("dictate")
            || lower.starts_with("save dictation")
            || lower.starts_with("paste dictation")
            || lower.starts_with("format dictation")
            || lower == "start dictation"
            || lower == "take dictation"
            || lower == "dictation history"
            || lower == "list dictations";
        if is_dictate {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "dictate".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000g. Lossless Spell Checker ("check spelling: ...", "fix spelling: ...", "spell check ...", "proofread ...")
    if has_spell && !lower.starts_with("ask ") {
        let is_spell = lower.starts_with("check spelling")
            || lower.starts_with("fix spelling")
            || lower.starts_with("spell check")
            || lower.starts_with("spellcheck")
            || lower.starts_with("proofread");
        if is_spell {
            let fix_json = serde_json::json!({ "cmd": "fix", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "spell".to_string(),
                task: fix_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000f. Pinhead Brain / Hive Mind ("hive ...", "think ...", "brain stats", "show synapses", "wire ... to ...", "sleep prune")
    if has_hive && !lower.starts_with("ask ") {
        let is_hive = lower.starts_with("hive ")
            || lower == "hive"
            || lower.starts_with("think ")
            || lower.starts_with("think about ")
            || lower.starts_with("grow cortex")
            || lower.starts_with("grow neurons")
            || lower.starts_with("benchmark hive")
            || lower == "brain stats"
            || lower == "show synapses"
            || lower == "synapses"
            || lower == "hive habits"
            || lower == "learned habits"
            || lower == "learned workflows"
            || lower.starts_with("what follows ")
            || lower.starts_with("ingest folder ")
            || lower.starts_with("learn folder ")
            || lower.starts_with("study topic ")
            || lower.starts_with("hive study ")
            || lower.starts_with("what do you know about ")
            || lower.starts_with("hive recall ")
            || lower.starts_with("recall ")
            || lower == "knowledge stats"
            || lower.starts_with("sleep prune")
            || (lower.starts_with("wire ") && lower.contains(" to "));
        if is_hive {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "hive".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000e. Cross-Machine Colony Sync & LAN Mesh ("mesh ...", "export drone ...", "adopt bundle ...", "sync ... from ...", "delegate to ...")
    if has_mesh && !lower.starts_with("ask ") {
        let is_mesh = lower.starts_with("mesh ")
            || lower == "mesh"
            || lower == "list peers"
            || lower == "ping peers"
            || lower.starts_with("add peer ")
            || lower.starts_with("export drone ")
            || lower.starts_with("adopt bundle ")
            || (lower.starts_with("sync ") && lower.contains(" from "))
            || lower.starts_with("delegate to ");
        if is_mesh {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "mesh".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000d. Autonomous Drone Coach ("coach ...", "start autonomous ...", "stop autonomous ...", "eval ...")
    if has_coach && !lower.starts_with("ask ") {
        let is_coach = lower.starts_with("coach ")
            || lower == "coach"
            || lower.starts_with("eval ")
            || lower.starts_with("evaluate ")
            || lower.contains("autonomous drone")
            || lower.contains("autonomous coaching")
            || lower.contains("start coaching")
            || lower.contains("stop coaching");
        if is_coach {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "coach".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000c. Voice / Ear Specialist ("say ...", "speak ...", "list voices", "set wake word ...", "voice status")
    if has_voice && !lower.starts_with("ask ") {
        let is_voice = lower.starts_with("say ")
            || lower.starts_with("say aloud ")
            || lower.starts_with("speak ")
            || lower.starts_with("read aloud ")
            || lower.starts_with("read document ")
            || lower.starts_with("read file ")
            || lower.starts_with("read clipboard")
            || lower.starts_with("read my clipboard")
            || lower.starts_with("read what i copied")
            || lower.starts_with("announce ")
            || lower.starts_with("voice ")
            || lower == "list voices"
            || lower == "available voices"
            || lower == "stop speaking"
            || lower.contains("wake word");
        if is_voice {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "voice".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000a. Colony Nurse / Dreamer ("dream ...", "promote ...", "tighten ...", "review failed logs")
    if has_dream && !lower.starts_with("ask ") {
        let is_dream = lower.starts_with("dream ")
            || lower == "dream"
            || lower.starts_with("deep dream")
            || lower.starts_with("colony nurse")
            || lower.starts_with("promote ")
            || lower.starts_with("tighten ")
            || lower.contains("review failed logs")
            || lower.contains("replay failed logs");
        if is_dream {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "dream".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000b. Colony Teacher / Scholar ("teach ...", "research ...", "learn about ...", "find facts about ...")
    if has_teach && !lower.starts_with("ask ") {
        let is_teach = lower.starts_with("teach ")
            || lower.starts_with("research ")
            || lower.starts_with("learn about ")
            || lower.starts_with("find facts about ")
            || lower.starts_with("study ")
            || lower.contains("run curriculum");
        if is_teach {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "teach".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000000. Scout Ant ("scout ...", "forage ...", "test drone ...")
    if has_scout && !lower.starts_with("ask ") {
        let is_scout = lower.starts_with("scout ")
            || lower == "scout"
            || lower.starts_with("forage ")
            || lower == "forage"
            || lower.starts_with("test drone ")
            || lower.contains("integrate new apps")
            || lower.contains("integrate all apps")
            || lower.contains("unintegrated apps");
        if is_scout {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "scout".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 00000. Queen Ant ("hatch an ai for ...", "spawn a drone for ...", "list drones", "discover scriptable apps")
    if has_queen && !lower.starts_with("ask ") {
        let is_queen = lower.starts_with("hatch ")
            || lower.starts_with("spawn ")
            || lower.starts_with("create an ai for ")
            || lower.starts_with("create a drone for ")
            || lower.starts_with("create a specialist for ")
            || lower.starts_with("make an ai for ")
            || lower.starts_with("build an ai for ")
            || lower.starts_with("retire drone ")
            || lower.starts_with("queen ")
            || lower == "list drones"
            || lower == "list hatched drones"
            || lower.contains("discover scriptable apps")
            || lower.contains("what apps can you hatch")
            || lower.contains("which apps can you hatch");
        if is_queen {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "queen".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 0000. Pixelmator Pro specialist ("... pixelmator ...", "remove background", "super resolution")
    if has_pixelmator && !lower.starts_with("ask ") {
        let is_pixelmator = lower.contains("pixelmator")
            || lower.starts_with("remove background")
            || lower.starts_with("remove the background")
            || lower.starts_with("super resolution")
            || lower.starts_with("select subject");
        if is_pixelmator {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "pixelmator".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 000. Messenger AI ("ask gemini ...", "ask chatgpt ...", "ask claude ...", "ask perplexity ...", "ask ollama ...", "ask ...")
    if has_ask {
        let is_ask = lower.starts_with("ask gemini ")
            || lower.starts_with("ask chatgpt ")
            || lower.starts_with("ask claude ")
            || lower.starts_with("ask perplexity ")
            || lower.starts_with("ask ollama ")
            || lower.starts_with("ask openai ")
            || lower.starts_with("ask ai ")
            || lower.starts_with("ask a bigger ai ")
            || lower.starts_with("ask bigger ai ")
            || lower.starts_with("ask ");
        if is_ask {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "ask".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 00. Web-to-document clipping ("lift ... into a new/open document", "clip this page ...")
    if has_clip {
        let is_clip = lower.starts_with("lift ")
            || lower.starts_with("clip ")
            || lower.starts_with("grab text ")
            || lower.starts_with("save this page ")
            || (lower.contains("web page") && lower.contains("document"));
        if is_clip {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "clip".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 0a. Web search / URL open -> route directly to `web` preserving arbitrary queries verbatim.
    if has_web {
        let is_web = lower.starts_with("google ")
            || lower.starts_with("search google ")
            || lower.starts_with("search the internet ")
            || lower.starts_with("search the web ")
            || lower.starts_with("search online ")
            || lower.starts_with("web search ")
            || lower.starts_with("look up ")
            || lower.starts_with("search youtube ")
            || lower.starts_with("search wikipedia ")
            || lower.starts_with("search github ")
            || lower.starts_with("search duckduckgo ")
            || lower.contains(" on google")
            || lower.contains(" using google")
            || lower.starts_with("open http://")
            || lower.starts_with("open https://");
        if is_web {
            let nl_json = serde_json::json!({ "cmd": "nl", "text": trimmed }).to_string();
            return Some(vec![RouteStep {
                target: "web".to_string(),
                task: nl_json,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
    }

    // 0. Shorthand "open file <name>" / "reveal file <name>" (when no explicit `/` path is given)
    //    -> automatically find the file first, then open/reveal it!
    if has_open && !trimmed.contains('/') && !lower.contains("http://") && !lower.contains("https://") {
        let shorthand: &[(&str, &str)] = &[
            ("open the file called ", "open"),
            ("open a file called ", "open"),
            ("open file called ", "open"),
            ("open the file ", "open"),
            ("open a file ", "open"),
            ("open file ", "open"),
            ("reveal the file ", "reveal"),
            ("reveal file ", "reveal"),
            ("show the file ", "reveal"),
            ("show file ", "reveal"),
        ];
        for (prefix, cmd) in shorthand {
            if lower.starts_with(prefix) {
                let mut rest = trimmed[prefix.len()..].trim().to_string();
                let mut app: Option<String> = None;
                if *cmd == "open" {
                    let rest_low = rest.to_ascii_lowercase();
                    if let Some(idx) = rest_low.rfind(" with ") {
                        let a = rest[idx + 6..].trim().trim_matches('"').to_string();
                        if !a.is_empty() {
                            app = Some(a);
                            rest = rest[..idx].trim().to_string();
                        }
                    }
                }
                if !rest.is_empty() {
                    let open_task = match app {
                        Some(a) => {
                            let aj = serde_json::to_string(&a).unwrap_or_else(|_| format!("\"{a}\""));
                            format!(r#"{{"cmd":"open","path":{{{{found.top_path|json}}}},"app":{aj}}}"#)
                        }
                        None => format!(r#"{{"cmd":"{cmd}","path":{{{{found.top_path|json}}}}}}"#),
                    };
                    return Some(vec![
                        RouteStep {
                            target: "find".to_string(),
                            task: format!("find {rest}"),
                            save_as: Some("found".to_string()),
                            parallel: Vec::new(),
                        },
                        RouteStep {
                            target: "open".to_string(),
                            task: open_task,
                            save_as: None,
                            parallel: Vec::new(),
                        },
                    ]);
                }
            }
        }
    }

    if !(lower.starts_with("find ") || lower.starts_with("locate ") || lower.starts_with("search ")) {
        return None;
    }

    // 1. Copy / paste / move to a destination directory:
    //    "find <X> and copy it to <DIR>", "find <X> and paste it into <DIR>", "find <X> and move it to <DIR>"
    if has_fs {
        let transfer_patterns: &[(&str, &str)] = &[
            (" and copy it to ", "copy"),
            (" and copy it into ", "copy"),
            (" and paste it into ", "copy"),
            (" and paste it to ", "copy"),
            (" and copy to ", "copy"),
            (" and move it to ", "move"),
            (" and move it into ", "move"),
            (" and move to ", "move"),
        ];
        for (pat, cmd) in transfer_patterns {
            if let Some(idx) = lower.rfind(pat) {
                let find_task = trimmed[..idx].trim();
                let raw_dst = trimmed[idx + pat.len()..].trim().trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | '?' | '!'));
                let dst = normalize_dir_shortcut(raw_dst);
                if !find_task.is_empty() && !dst.is_empty() {
                    let dst_json = serde_json::to_string(&dst).unwrap_or_else(|_| format!("\"{dst}\""));
                    return Some(vec![
                        RouteStep {
                            target: "find".to_string(),
                            task: find_task.to_string(),
                            save_as: Some("found".to_string()),
                            parallel: Vec::new(),
                        },
                        RouteStep {
                            target: "fs".to_string(),
                            task: format!(r#"{{"cmd":"{cmd}","src":{{{{found.top_path|json}}}},"dst":{dst_json}}}"#),
                            save_as: None,
                            parallel: Vec::new(),
                        },
                    ]);
                }
            }
        }

        // Stage copy onto file clipboard: "find <X> and copy it"
        for pat in [" and copy it", " then copy it", " and copy"] {
            if lower.ends_with(pat) {
                let find_task = trimmed[..trimmed.len() - pat.len()].trim();
                if !find_task.is_empty() {
                    return Some(vec![
                        RouteStep {
                            target: "find".to_string(),
                            task: find_task.to_string(),
                            save_as: Some("found".to_string()),
                            parallel: Vec::new(),
                        },
                        RouteStep {
                            target: "fs".to_string(),
                            task: r#"{"cmd":"stage_copy","path":{{found.top_path|json}}}"#.to_string(),
                            save_as: None,
                            parallel: Vec::new(),
                        },
                    ]);
                }
            }
        }
    }

    // 2. Open / reveal in Finder:
    if has_open {
        let open_patterns: &[(&str, &str)] = &[
            (" and reveal it", "reveal"),
            (" and reveal", "reveal"),
            (" and show in finder", "reveal"),
            (" and show it in finder", "reveal"),
            (" then reveal it", "reveal"),
            (" and open it", "open"),
            (" and open", "open"),
            (" then open it", "open"),
            (" then open", "open"),
        ];

        for (pat, cmd) in open_patterns {
            if let Some(idx) = lower.rfind(pat) {
                let find_task = trimmed[..idx].trim();
                if !find_task.is_empty() {
                    return Some(vec![
                        RouteStep {
                            target: "find".to_string(),
                            task: find_task.to_string(),
                            save_as: Some("found".to_string()),
                            parallel: Vec::new(),
                        },
                        RouteStep {
                            target: "open".to_string(),
                            task: format!(r#"{{"cmd":"{cmd}","path":{{{{found.top_path|json}}}}}}"#),
                            save_as: None,
                            parallel: Vec::new(),
                        },
                    ]);
                }
            }
        }
    }
    None
}

fn normalize_dir_shortcut(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "desktop" => "~/Desktop".to_string(),
        "downloads" => "~/Downloads".to_string(),
        "documents" => "~/Documents".to_string(),
        "pictures" => "~/Pictures".to_string(),
        _ => raw.to_string(),
    }
}

/// Score enabled engines against a prompt, prioritizing exact multi-word keyword matches
/// and whole-word matches so every core engine and hatched drone routes accurately.
fn score_best_engine<'a>(prompt: &str, engines: &'a [EngineSpec]) -> Option<(&'a EngineSpec, usize)> {
    let lower = prompt.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '/')
        .filter(|t| !t.is_empty())
        .collect();
    let mut best: Option<(&EngineSpec, usize)> = None;

    for eng in engines.iter().filter(|e| e.enabled) {
        let mut score = 0usize;
        let is_drone = eng.name.contains('/');
        let name_low = eng.name.to_ascii_lowercase();
        let dom_low = eng.domain.to_ascii_lowercase();

        let mentions_drone_app = tokens.iter().any(|&t| t == dom_low)
            || (dom_low.len() >= 4 && lower.contains(&dom_low));

        // Hatched drones (e.g. `calendar/calendar`) should only win if their app/tool name
        // is actually mentioned, or if their unique phrase matches (so generic phrases like
        // "open windows" don't hijack core `wm`!).
        if is_drone && !mentions_drone_app {
            continue;
        }

        if tokens.iter().any(|&t| t == name_low) {
            score += 8;
        } else if name_low.len() >= 4 && lower.contains(&name_low) {
            score += 4;
        }
        if dom_low != name_low && tokens.iter().any(|&t| t == dom_low) {
            score += 6;
        }

        for kw in &eng.keywords {
            let kw_low = kw.trim().to_ascii_lowercase();
            if kw_low.is_empty() {
                continue;
            }
            if kw_low.contains(' ') {
                if lower.contains(&kw_low) {
                    // Multi-word phrase match (e.g. "dark mode", "git status", "open windows")
                    score += 6 + kw_low.len().min(12);
                }
            } else if tokens.iter().any(|&t| t == kw_low) {
                score += 4;
            } else if kw_low.len() >= 5 && lower.contains(&kw_low) {
                score += 2;
            }
        }

        if score > 0 && best.map_or(true, |(_, bs)| score > bs) {
            best = Some((eng, score));
        }
    }
    best
}

fn make_direct_step(eng: &EngineSpec, trimmed: &str) -> RouteStep {
    let task = match eng.nl_fallback_cmd.as_deref() {
        Some(nl_cmd) if !trimmed.starts_with('{') => {
            serde_json::json!({ "cmd": nl_cmd, "text": trimmed }).to_string()
        }
        _ => trimmed.to_string(),
    };
    RouteStep {
        target: eng.name.clone(),
        task,
        save_as: None,
        parallel: Vec::new(),
    }
}

fn decompose_into_steps<F>(
    prompt: &str,
    engines: &[EngineSpec],
    mut route_single: F,
) -> Option<Vec<RouteStep>>
where
    F: FnMut(&str) -> Result<Vec<RouteStep>, String>,
{
    let planned = aiep_plan::decompose_prompt(prompt)?;
    let mut out = Vec::with_capacity(planned.len());
    for ps in planned {
        if let Some(ref target) = ps.target {
            if engines.iter().any(|e| e.enabled && e.name == *target) {
                out.push(RouteStep {
                    target: target.clone(),
                    task: ps.task,
                    save_as: ps.save_as,
                    parallel: Vec::new(),
                });
                continue;
            }
        }
        if let Ok(sub_steps) = route_single(&ps.task) {
            out.extend(sub_steps);
        }
    }
    if out.len() >= 2 {
        Some(out)
    } else {
        None
    }
}

impl RuleRouter {
    fn route_single(&self, trimmed: &str, engines: &[EngineSpec]) -> Result<Vec<RouteStep>, String> {
        if let Some(chain) = parse_find_and_open_chain(trimmed, engines) {
            return Ok(chain);
        }

        if let Some((eng, _)) = score_best_engine(trimmed, engines) {
            return Ok(vec![make_direct_step(eng, trimmed)]);
        }

        let target = self
            .fallback_engine
            .clone()
            .ok_or_else(|| "no enabled engine matched prompt and no fallback_engine is set".to_string())?;

        Ok(vec![RouteStep {
            target,
            task: trimmed.to_string(),
            save_as: None,
            parallel: Vec::new(),
        }])
    }
}

impl Router for RuleRouter {
    fn route(&self, prompt: &str, engines: &[EngineSpec]) -> Result<Vec<RouteStep>, String> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return Err("empty prompt".to_string());
        }

        if let Some((target, task)) = parse_explicit_target(trimmed) {
            return Ok(vec![RouteStep {
                target,
                task,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }

        if let Some(steps) = decompose_into_steps(trimmed, engines, |sub| self.route_single(sub, engines)) {
            return Ok(steps);
        }

        self.route_single(trimmed, engines)
    }
}

/// Learned router backed by a `.mai` micro-AI model that emits either a single `RouteStep`
/// JSON object or a JSON array of `RouteStep`s. Always honors explicit `@engine` overrides
/// and keyword-matched specialists so stale router weights never hallucinate unrelated commands.
pub struct MicroAiRouter {
    model: Arc<MicroAi>,
    max_tokens: usize,
    fallback: RuleRouter,
}

impl MicroAiRouter {
    pub fn new(model: Arc<MicroAi>, max_tokens: usize, fallback_engine: Option<String>) -> Self {
        Self {
            model,
            max_tokens,
            fallback: RuleRouter::new(fallback_engine),
        }
    }
}

impl MicroAiRouter {
    fn route_single(&self, trimmed: &str, engines: &[EngineSpec]) -> Result<Vec<RouteStep>, String> {
        if let Some(chain) = parse_find_and_open_chain(trimmed, engines) {
            return Ok(chain);
        }

        // Run the 5.5M Intent Translator (`intent_mini_q8.mai`) first so natural everyday
        // English like "Open a new note" or "Take the background off" maps cleanly to the
        // right specialist & action. Only accept outputs whose target(s) are real enabled engines.
        let lower = trimmed.to_ascii_lowercase();
        let raw = self.model.complete(&lower, self.max_tokens, 0.0);
        let raw_trimmed = raw.trim();

        let all_valid = |steps: &[RouteStep]| -> bool {
            !steps.is_empty()
                && steps
                    .iter()
                    .all(|s| engines.iter().any(|e| e.enabled && e.name == s.target))
        };

        let normalize_step = |mut step: RouteStep| -> RouteStep {
            if let Some(eng) = engines.iter().find(|e| e.enabled && e.name == step.target) {
                // If the target specialist has a lossless `nl` parser, pass the user's exact
                // wording when the predicted JSON would otherwise alter polarity or action slots
                // (e.g. "Turn on dark mode" -> never flipped to "disable dark mode").
                if let Some(nl_cmd) = eng.nl_fallback_cmd.as_deref() {
                    if step.task.contains("\"cmd\":\"nl\"")
                        || (eng.name.contains('/') && !step.task.contains("new_note") && !step.task.contains("now_playing"))
                        || (eng.name.contains('/') && step.target.starts_with("git/") && !step.task.contains("status") && lower.contains("status"))
                    {
                        step.task = serde_json::json!({ "cmd": nl_cmd, "text": trimmed }).to_string();
                    }
                }
            }
            step
        };

        if let Ok(steps) = serde_json::from_str::<Vec<RouteStep>>(raw_trimmed) {
            if all_valid(&steps) {
                return Ok(steps.into_iter().map(normalize_step).collect());
            }
        }
        if let Ok(step) = serde_json::from_str::<RouteStep>(raw_trimmed) {
            if all_valid(std::slice::from_ref(&step)) {
                return Ok(vec![normalize_step(step)]);
            }
        }

        self.fallback.route_single(trimmed, engines).map_err(|fb_err| {
            format!("router micro-ai returned invalid JSON ({raw_trimmed:?}) and fallback failed: {fb_err}")
        })
    }
}

impl Router for MicroAiRouter {
    fn route(&self, prompt: &str, engines: &[EngineSpec]) -> Result<Vec<RouteStep>, String> {
        let trimmed = prompt.trim();
        if let Some((target, task)) = parse_explicit_target(trimmed) {
            return Ok(vec![RouteStep {
                target,
                task,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }

        if let Some(steps) = decompose_into_steps(trimmed, engines, |sub| self.route_single(sub, engines)) {
            return Ok(steps);
        }

        self.route_single(trimmed, engines)
    }
}

/// 3-level hierarchical router (`L1 domain -> L2 group -> L3 specialist`) backed by lazy-loaded
/// per-branch `router.mai` models, falling back seamlessly to keyword scoring at any branch that
/// does not have a trained `router.mai` yet. Always honors `@domain/group/agent` overrides.
pub struct HierarchicalRouter {
    pool: Mutex<ModelPool>,
    max_tokens: usize,
    has_l1: bool,
    domain_routers: BTreeMap<String, String>,
    group_routers: BTreeMap<String, String>,
    fallback: RuleRouter,
}

impl HierarchicalRouter {
    pub fn from_tree(tree: &RegistryTree, max_tokens: usize, fallback_engine: Option<String>) -> Self {
        let mut pool = ModelPool::new(16);
        let has_l1 = if let Some(p) = &tree.l1_router {
            pool.register("__router:l1", p.clone());
            true
        } else {
            false
        };
        let mut domain_routers = BTreeMap::new();
        for (domain, path) in &tree.domain_routers {
            let key = format!("__router:d:{domain}");
            pool.register(key.clone(), path.clone());
            domain_routers.insert(domain.clone(), key);
        }
        let mut group_routers = BTreeMap::new();
        for (dg, path) in &tree.group_routers {
            let key = format!("__router:g:{dg}");
            pool.register(key.clone(), path.clone());
            group_routers.insert(dg.clone(), key);
        }
        Self {
            pool: Mutex::new(pool),
            max_tokens: max_tokens.min(64).max(16),
            has_l1,
            domain_routers,
            group_routers,
            fallback: RuleRouter::new(fallback_engine),
        }
    }

    fn query_label(&self, key: &str, prompt: &str) -> Option<String> {
        let mut pool = self.pool.lock().ok()?;
        let model = pool.get_or_load(key).ok()??;
        let raw = model.complete(prompt, self.max_tokens, 0.0);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            for field in ["target", "label", "domain", "group", "specialist", "name"] {
                if let Some(s) = val.get(field).and_then(Value::as_str) {
                    return Some(s.trim().to_string());
                }
            }
        }
        // Plain label output (strip surrounding quotes if any).
        Some(trimmed.trim_matches('"').trim().to_string())
    }
}

fn score_text(lower_prompt: &str, eng: &EngineSpec) -> usize {
    let mut score = 0usize;
    if lower_prompt.contains(&eng.name.to_lowercase()) {
        score += 4;
    }
    if lower_prompt.contains(&eng.domain.to_lowercase()) {
        score += 1;
    }
    for kw in &eng.keywords {
        if !kw.is_empty() && lower_prompt.contains(&kw.to_lowercase()) {
            score += 2;
        }
    }
    score
}

impl Router for HierarchicalRouter {
    fn route(&self, prompt: &str, engines: &[EngineSpec]) -> Result<Vec<RouteStep>, String> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return Err("empty prompt".to_string());
        }
        if let Some((target, task)) = parse_explicit_target(trimmed) {
            return Ok(vec![RouteStep {
                target,
                task,
                save_as: None,
                parallel: Vec::new(),
            }]);
        }
        if let Some(chain) = parse_find_and_open_chain(trimmed, engines) {
            return Ok(chain);
        }

        let enabled: Vec<&EngineSpec> = engines.iter().filter(|e| e.enabled).collect();
        if enabled.is_empty() {
            return Err("no enabled engines".to_string());
        }
        let lower = trimmed.to_lowercase();

        // L1: Pick domain.
        let mut domain_scores: BTreeMap<&str, usize> = BTreeMap::new();
        for eng in &enabled {
            let s = score_text(&lower, eng);
            *domain_scores.entry(eng.domain.as_str()).or_insert(0) += s;
        }
        let chosen_domain = if self.has_l1 {
            self.query_label("__router:l1", trimmed)
                .filter(|d| domain_scores.contains_key(d.as_str()))
        } else {
            None
        }
        .or_else(|| {
            domain_scores
                .iter()
                .filter(|(_, s)| **s > 0)
                .max_by_key(|(_, s)| *s)
                .map(|(d, _)| (*d).to_string())
        });

        let Some(domain) = chosen_domain else {
            return self.fallback.route(trimmed, engines);
        };

        let in_domain: Vec<&EngineSpec> = enabled
            .into_iter()
            .filter(|e| e.domain == domain || e.name.starts_with(&format!("{domain}/")))
            .collect();
        if in_domain.len() == 1 {
            return Ok(vec![RouteStep {
                target: in_domain[0].name.clone(),
                task: trimmed.to_string(),
                save_as: None,
                parallel: Vec::new(),
            }]);
        }

        // L2: Partition into optional groups (`domain/group/name`).
        let mut groups: BTreeMap<String, Vec<&EngineSpec>> = BTreeMap::new();
        for eng in &in_domain {
            let parts: Vec<&str> = eng.name.split('/').collect();
            let group_key = if parts.len() >= 3 {
                parts[1].to_string()
            } else {
                String::new()
            };
            groups.entry(group_key).or_default().push(*eng);
        }

        let has_named_groups = groups.keys().any(|k| !k.is_empty());
        let chosen_group = if has_named_groups {
            let from_model = self
                .domain_routers
                .get(&domain)
                .and_then(|k| self.query_label(k, trimmed))
                .filter(|g| groups.contains_key(g));
            from_model.or_else(|| {
                groups
                    .iter()
                    .filter(|(g, _)| !g.is_empty())
                    .map(|(g, list)| {
                        let mut s: usize = list.iter().map(|e| score_text(&lower, e)).sum();
                        if lower.contains(&g.to_lowercase()) {
                            s += 3;
                        }
                        (g.clone(), s)
                    })
                    .filter(|(_, s)| *s > 0)
                    .max_by_key(|(_, s)| *s)
                    .map(|(g, _)| g)
            })
        } else {
            None
        };

        let candidates = match &chosen_group {
            Some(g) => groups.get(g).cloned().unwrap_or(in_domain),
            None => in_domain,
        };

        // L3: Pick specialist inside chosen branch.
        let l3_key = match &chosen_group {
            Some(g) => self.group_routers.get(&format!("{domain}/{g}")),
            None => self.domain_routers.get(&domain),
        };
        let from_l3 = l3_key.and_then(|k| self.query_label(k, trimmed)).and_then(|label| {
            candidates
                .iter()
                .find(|e| e.name == label || e.name.ends_with(&format!("/{label}")))
                .map(|e| e.name.clone())
        });

        let target = from_l3
            .or_else(|| {
                candidates
                    .iter()
                    .map(|e| (e.name.as_str(), score_text(&lower, e)))
                    .max_by_key(|(_, s)| *s)
                    .map(|(n, _)| n.to_string())
            })
            .ok_or_else(|| format!("no specialist matched inside domain '{domain}'"))?;

        Ok(vec![RouteStep {
            target,
            task: trimmed.to_string(),
            save_as: None,
            parallel: Vec::new(),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PolicySpec;
    use std::path::PathBuf;

    fn sample_engines() -> Vec<EngineSpec> {
        vec![
            EngineSpec {
                name: "minimal".into(),
                domain: "test".into(),
                description: String::new(),
                command: PathBuf::from("minimal"),
                args: vec!["pipe".into()],
                model: None,
                max_tokens: 64,
                temperature: 0.0,
                keywords: vec!["ping".into()],
                policy: PolicySpec::default(),
                log_tsv: None,
                enabled: true,
                escalation: Default::default(),
                quorum: Default::default(),
                model_sha256: None,
                binary_sha256: None,
                maturity: Default::default(),
                nl_fallback_cmd: None,
            },
            EngineSpec {
                name: "pcai".into(),
                domain: "image".into(),
                description: String::new(),
                command: PathBuf::from("pcai"),
                args: vec!["pipe".into()],
                model: None,
                max_tokens: 128,
                temperature: 0.0,
                keywords: vec!["blur".into(), "gradient".into()],
                policy: PolicySpec::default(),
                log_tsv: None,
                enabled: true,
                escalation: Default::default(),
                quorum: Default::default(),
                model_sha256: None,
                binary_sha256: None,
                maturity: Default::default(),
                nl_fallback_cmd: None,
            },
        ]
    }

    #[test]
    fn routes_explicit_and_keyword() {
        let router = RuleRouter::new(Some("minimal".into()));
        let engines = sample_engines();

        let r1 = router.route("@pcai {\"cmd\":\"ping\"}", &engines).unwrap();
        assert_eq!(r1[0].target, "pcai");
        assert_eq!(r1[0].task, "{\"cmd\":\"ping\"}");

        let r2 = router.route("add gaussian blur radius 8", &engines).unwrap();
        assert_eq!(r2[0].target, "pcai");

        let r3 = router.route("something unknown", &engines).unwrap();
        assert_eq!(r3[0].target, "minimal");

        let r4 = router.route("@image/filters/blur blur 4", &engines).unwrap();
        assert_eq!(r4[0].target, "image/filters/blur");
        assert_eq!(r4[0].task, "blur 4");
    }

    #[test]
    fn hierarchical_routes_three_levels() {
        let mut engines = sample_engines();
        engines.push(EngineSpec {
            name: "image/filters/blur".into(),
            domain: "image".into(),
            description: String::new(),
            command: PathBuf::from("pcai"),
            args: vec!["pipe".into()],
            model: None,
            max_tokens: 64,
            temperature: 0.0,
            keywords: vec!["gaussian".into(), "blur".into()],
            policy: PolicySpec::default(),
            log_tsv: None,
            enabled: true,
            escalation: Default::default(),
            quorum: Default::default(),
            model_sha256: None,
            binary_sha256: None,
            maturity: Default::default(),
            nl_fallback_cmd: None,
        });
        engines.push(EngineSpec {
            name: "image/color/contrast".into(),
            domain: "image".into(),
            description: String::new(),
            command: PathBuf::from("pcai"),
            args: vec!["pipe".into()],
            model: None,
            max_tokens: 64,
            temperature: 0.0,
            keywords: vec!["contrast".into(), "brightness".into()],
            policy: PolicySpec::default(),
            log_tsv: None,
            enabled: true,
            escalation: Default::default(),
            quorum: Default::default(),
            model_sha256: None,
            binary_sha256: None,
            maturity: Default::default(),
            nl_fallback_cmd: None,
        });
        let router = HierarchicalRouter::from_tree(&RegistryTree::default(), 32, Some("minimal".into()));
        let r = router.route("adjust brightness please", &engines).unwrap();
        assert_eq!(r[0].target, "image/color/contrast");
    }
}
