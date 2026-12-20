//! Synthetic prompt -> AIEP JSON dataset generator for **Space Editor** (egui IDE).
//!
//! Produces two complementary classes of targets:
//! 1. **Direct editor / SML commands** (`set_theme`, `new_page`, `insert_navbar`,
//!    `insert_banner`, `insert_panel`, `insert_gallery`, `insert_video`,
//!    `insert_component`, `snap_all_rows`, `editor`, `batch`) matching
//!    `space_editor`'s `AI_THEME_PRESETS`, `IDE_CMD:` protocol, and `palette.rs`.
//! 2. **Escalation routes to the larger model** (`{"op":"route","target":"large","task":"..."}`)
//!    for Rust coding, borrow-checker fixes, refactoring, explanations, full SML
//!    page authoring, web code, and general dev questions.

use crate::rng::Rng;

#[inline]
fn pick<'a>(rng: &mut Rng, items: &'a [&'a str]) -> &'a str {
    items[rng.gen_range(items.len())]
}

fn maybe_polite(rng: &mut Rng, prompt: String) -> String {
    match rng.gen_range(10) {
        0 => format!("please {}", prompt),
        1 => format!("can you {}", prompt),
        2 => format!("could you {}", prompt),
        3 => format!("hey {}", prompt),
        4 => format!("{}, please", prompt),
        _ => prompt,
    }
}

fn sanitize(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

const THEMES: &[(&str, &[&str])] = &[
    (
        "cosmic_dark",
        &[
            "cosmic dark",
            "cosmic",
            "deep navy and cyan",
            "dark cyan",
            "space dark",
            "neon cyan dark",
            "cosmic_dark",
        ],
    ),
    (
        "amber_studio",
        &[
            "amber studio",
            "amber conservatory",
            "obsidian and gold",
            "gold dark",
            "warm dark",
            "amber_studio",
        ],
    ),
    (
        "parchment_light",
        &[
            "parchment light",
            "parchment",
            "warm parchment",
            "light editorial",
            "light mode",
            "broadside light",
            "parchment_light",
        ],
    ),
    (
        "emerald_forest",
        &[
            "emerald forest",
            "emerald observatory",
            "emerald",
            "botanical mint",
            "dark green",
            "forest dark",
            "emerald_forest",
        ],
    ),
    (
        "royal_violet",
        &[
            "royal violet",
            "royal lyric violet",
            "violet",
            "amethyst",
            "lavender dark",
            "purple dark",
            "royal_violet",
        ],
    ),
];

const FONTS: &[&str] = &[
    "system-ui",
    "helvetica",
    "georgia",
    "palatino",
    "trebuchet",
    "verdana",
    "impact",
    "consolas",
    "courier",
];

const SITE_TITLES: &[&str] = &[
    "Starlight Studio",
    "Nebula Records",
    "Lunar Journal",
    "Apex Robotics",
    "Cosmic Gallery",
    "Harbor Coffee",
    "Violin Workshop",
    "Orbit News",
    "Rust Notes",
    "Deep Space Lab",
    "Solaris Archive",
    "My Portfolio",
    "Nova Design",
    "Aurora Cinema",
    "Atlas Docs",
    "Indigo Craft",
];

const AUTHORS: &[&str] = &[
    "Anne",
    "Alex",
    "Maya",
    "Liam",
    "Jordan",
    "Sam",
    "Elena",
    "Creator",
    "Space Team",
    "Studio Crew",
];

const SECTION_TITLES: &[&str] = &[
    "About",
    "Overview",
    "Story",
    "Features",
    "Mission",
    "Gallery",
    "Schedule",
    "Contact",
    "Highlights",
    "Updates",
    "Releases",
    "Notes",
    "Bio",
    "Pricing",
];

const SUBTITLES: &[&str] = &[
    "Explore the cosmos",
    "Crafted with precision",
    "New season live",
    "Built for speed",
    "Stories from orbit",
    "Fresh studio work",
    "Independent research",
    "Welcome aboard",
];

const BRANDS: &[&str] = &[
    "STARLIGHT",
    "NEBULA",
    "SOLARIS",
    "APEX",
    "ORBIT",
    "AURORA",
    "ATLAS",
    "NOVA",
    "SPACEIDE",
    "COSMOS",
];

const LINK_PRESETS: &[(&str, &str)] = &[
    ("Home, About, Gallery", "Home|#top,About|#about,Gallery|#gallery"),
    ("Overview, Story, Contact", "Overview|#overview,Story|#story,Contact|#contact"),
    ("Home, Features, Pricing", "Home|#top,Features|#features,Pricing|#pricing"),
    ("Welcome, Updates, Links", "Welcome|#welcome,Updates|#updates,Links|#links"),
    ("Home, Docs, Blog", "Home|#top,Docs|#docs,Blog|#blog"),
];

const RATIOS: &[&str] = &["4-3", "3-4", "16-9", "16-8", "1-1"];
const INTERVALS: &[&str] = &["2s", "3s", "4s", "5s", "6s", "8s"];
const VIDEO_FILES: &[&str] = &[
    "media/demo.mp4",
    "media/intro.mp4",
    "media/trailer.mp4",
    "media/galaxy.mp4",
    "media/showcase.webm",
    "media/tour.mp4",
];

/// Exact component IDs from `space_editor/src/palette.rs`.
const COMPONENTS: &[(&str, &[&str])] = &[
    ("sml_panel", &["studio panel", "sml panel", "framed card panel"]),
    ("sml_grid", &["12-column grid", "sml grid", "two column grid", "responsive grid"]),
    ("sml_video", &["video stage", "gpu video stage", "sml video block"]),
    ("sml_deck", &["deck", "sml deck", "card deck"]),
    ("sml_gallery", &["sml gallery block", "gallery component", "photo gallery widget"]),
    ("sml_portals", &["portals", "portal links", "sml portals"]),
    ("sml_guestbook", &["guestbook", "sml guestbook", "visitor guestbook"]),
    ("sml_card", &["sml card", "content card", "card block"]),
    ("sml_sticker", &["sticker", "badge sticker", "sml sticker"]),
    ("sml_rollover_button", &["rollover button", "hover button", "sml button"]),
    ("sml_compare", &["image compare", "before after slider", "sml compare"]),
    ("sml_form", &["sml form", "contact form", "input form"]),
    ("sml_navbar", &["sml navbar block", "navigation bar component"]),
    ("sml_slideshow_banner", &["slideshow banner block", "sml banner component"]),
    ("sml_image_map", &["image map", "interactive image map", "hotspot map"]),
    ("scm_studio_nav", &["studio nav", "scm nav", "studio navigation"]),
    ("scm_studio_switch", &["studio switch", "toggle switch", "scm switch"]),
    ("scm_heading_3d", &["3d heading", "heading 3d", "scm heading"]),
    ("scm_moment_clock", &["moment clock", "live clock", "scm clock"]),
    ("scm_space_universe", &["space universe", "starfield widget", "scm universe"]),
    ("sml_sql_table", &["sql table", "data table", "sml table"]),
    ("sml_registry", &["registry", "sml registry", "registry block"]),
    ("sml_email", &["email block", "newsletter signup", "sml email"]),
    ("sml_download", &["download button", "download card", "sml download"]),
    ("sml_canvas", &["sml canvas", "drawing canvas", "canvas block"]),
    ("html_hero", &["html hero", "html hero section"]),
    ("html_section", &["html section", "html content section"]),
    ("html_video", &["html video", "html video tag"]),
    ("html_form", &["html form", "html contact form"]),
    ("css_glass", &["css glass", "glassmorphism css", "dark glass css"]),
    ("css_grid12", &["css grid12", "css 12 column grid", "css grid"]),
    ("js_component", &["js component", "javascript component"]),
    ("js_fetch", &["js fetch", "javascript fetch snippet", "fetch helper"]),
    ("php_endpoint", &["php endpoint", "php api endpoint"]),
    ("php_class", &["php class", "php class template"]),
];

const EDITOR_ACTIONS: &[(&str, &[&str])] = &[
    ("save", &["save", "save file", "save the current file", "save document", "write file"]),
    ("format", &["format", "format code", "format document", "auto format", "pretty print"]),
    ("toggle_preview", &["toggle preview", "show preview", "hide preview", "open live preview"]),
    ("toggle_palette", &["toggle palette", "show component palette", "open palette", "hide palette"]),
    ("toggle_console", &["toggle console", "open console", "show console", "hide console", "open terminal"]),
    ("toggle_wrap", &["toggle word wrap", "enable word wrap", "disable word wrap", "wrap lines"]),
    ("find", &["find in file", "open search", "open find", "search this file"]),
    ("undo", &["undo", "undo last edit", "revert last change"]),
    ("redo", &["redo", "redo last edit", "redo change"]),
    ("new_file", &["new file", "create blank file", "open empty tab"]),
    ("open_file", &["open file", "browse for a file", "load file"]),
    ("run_check", &["run cargo check", "check for errors", "run syntax check", "validate code"]),
    ("zoom_in", &["zoom in", "increase font size", "make editor text bigger"]),
    ("zoom_out", &["zoom out", "decrease font size", "make editor text smaller"]),
    ("clear_console", &["clear console", "clear terminal output", "wipe console logs"]),
];

fn gen_theme(rng: &mut Rng) -> (String, String) {
    let (preset_id, aliases) = THEMES[rng.gen_range(THEMES.len())];
    let alias = pick(rng, aliases);
    let verb = pick(rng, &["switch to", "set theme to", "use", "apply", "change theme to", "enable"]);
    let with_fonts = rng.gen_range(4) == 0;
    if with_fonts {
        let hf = pick(rng, FONTS);
        let bf = pick(rng, FONTS);
        let prompt = format!("{} {} theme with {} headings and {} body", verb, alias, hf, bf);
        let resp = format!(
            r#"{{"op":"set_theme","preset":"{}","heading_font":"{}","body_font":"{}"}}"#,
            preset_id, hf, bf
        );
        (prompt, resp)
    } else {
        let suffix = if rng.gen_range(3) == 0 { "" } else { " theme" };
        let prompt = format!("{} {}{}", verb, alias, suffix);
        let resp = format!(r#"{{"op":"set_theme","preset":"{}"}}"#, preset_id);
        (prompt, resp)
    }
}

fn gen_new_page(rng: &mut Rng) -> (String, String) {
    let title = pick(rng, SITE_TITLES);
    let author = pick(rng, AUTHORS);
    let hide_top = rng.gen_range(2) == 0;
    let verb = pick(rng, &["create a new page", "new page", "start a new site", "make a new page"]);
    let prompt = match (hide_top, rng.gen_range(2)) {
        (true, 0) => format!("{} titled {} by {} without top banner", verb, title, author),
        (true, _) => format!("{} called {} author {} hide top menu", verb, title, author),
        (false, 0) => format!("{} titled {} by {}", verb, title, author),
        (false, _) => format!("{} called {} author {}", verb, title, author),
    };
    let resp = format!(
        r#"{{"op":"new_page","title":"{}","author":"{}","hide_top_menu":{}}}"#,
        title, author, hide_top
    );
    (prompt, resp)
}

fn gen_navbar(rng: &mut Rng) -> (String, String) {
    let brand = pick(rng, BRANDS);
    let (link_phrase, link_val) = LINK_PRESETS[rng.gen_range(LINK_PRESETS.len())];
    let verb = pick(rng, &["add navbar", "insert navbar", "add a top navbar", "insert navigation bar"]);
    let prompt = format!("{} for {} with links {}", verb, brand, link_phrase);
    let resp = format!(
        r#"{{"op":"insert_navbar","brand":"{}","links":"{}"}}"#,
        brand, link_val
    );
    (prompt, resp)
}

fn gen_banner(rng: &mut Rng) -> (String, String) {
    let title = pick(rng, BRANDS);
    let sub = pick(rng, SUBTITLES);
    let interval = pick(rng, INTERVALS);
    let verb = pick(rng, &["add slideshow banner", "insert banner", "add a hero banner", "insert slideshow"]);
    let prompt = format!("{} {} subtitle {} interval {}", verb, title, sub, interval);
    let resp = format!(
        r#"{{"op":"insert_banner","title":"{}","subtitle":"{}","interval":"{}"}}"#,
        title, sub, interval
    );
    (prompt, resp)
}

fn gen_panel(rng: &mut Rng) -> (String, String) {
    let title = pick(rng, SECTION_TITLES);
    let spans = [4usize, 6, 8, 12];
    let span = spans[rng.gen_range(spans.len())];
    let snap = rng.gen_range(2) == 0;
    let verb = pick(rng, &["insert panel", "add a panel", "create panel", "add section panel"]);
    let prompt = match (span, snap, rng.gen_range(2)) {
        (12, true, 0) => format!("{} {} full width snap vertical", verb, title),
        (6, true, 0) => format!("{} {} half width snap height", verb, title),
        (_, true, _) => format!("{} {} span {} with snap vertical", verb, title, span),
        (_, false, _) => format!("{} {} span {}", verb, title, span),
    };
    let resp = format!(
        r#"{{"op":"insert_panel","title":"{}","span":{},"snap_vertical":{}}}"#,
        title, span, snap
    );
    (prompt, resp)
}

fn gen_gallery(rng: &mut Rng) -> (String, String) {
    let title = pick(rng, &["Photo Gallery", "Gallery", "Showcase", "Snapshots", "Archive", "Portfolio"]);
    let cols = [2usize, 3, 4][rng.gen_range(3)];
    let ratio = pick(rng, RATIOS);
    let verb = pick(rng, &["add gallery", "insert gallery", "add a photo gallery", "create gallery"]);
    let prompt = match rng.gen_range(2) {
        0 => format!("{} {} {} columns ratio {}", verb, title, cols, ratio),
        _ => format!("{} named {} with {} cols and {} aspect ratio", verb, title, cols, ratio),
    };
    let resp = format!(
        r#"{{"op":"insert_gallery","title":"{}","columns":{},"ratio":"{}"}}"#,
        title, cols, ratio
    );
    (prompt, resp)
}

fn gen_video(rng: &mut Rng) -> (String, String) {
    let title = pick(rng, &["Feature Video", "Demo", "Trailer", "Intro Video", "Showcase"]);
    let src = pick(rng, VIDEO_FILES);
    let span = [6usize, 8, 12][rng.gen_range(3)];
    let verb = pick(rng, &["insert video", "add video", "embed video", "add a video"]);
    let prompt = format!("{} {} from {} span {}", verb, title, src, span);
    let resp = format!(
        r#"{{"op":"insert_video","title":"{}","src":"{}","span":{}}}"#,
        title, src, span
    );
    (prompt, resp)
}

fn gen_component(rng: &mut Rng) -> (String, String) {
    let (id, aliases) = COMPONENTS[rng.gen_range(COMPONENTS.len())];
    let alias = pick(rng, aliases);
    let verb = pick(rng, &["insert", "add", "add a", "drop in a", "insert a", "put in a"]);
    let tail = pick(rng, &["", " at cursor", " here", " from palette"]);
    let prompt = format!("{} {}{}", verb, alias, tail);
    let resp = format!(r#"{{"op":"insert_component","id":"{}"}}"#, id);
    (prompt, resp)
}

fn gen_snap_rows(rng: &mut Rng) -> (String, String) {
    let prompt = pick(
        rng,
        &[
            "snap all rows",
            "align all row heights",
            "match panel heights across rows",
            "magnetically snap all rows",
            "even out panel row heights",
            "snap rows vertically",
            "sync all row heights",
        ],
    )
    .to_string();
    (prompt, r#"{"op":"snap_all_rows"}"#.to_string())
}

fn gen_editor_action(rng: &mut Rng) -> (String, String) {
    let (action, aliases) = EDITOR_ACTIONS[rng.gen_range(EDITOR_ACTIONS.len())];
    let prompt = pick(rng, aliases).to_string();
    let resp = format!(r#"{{"op":"editor","action":"{}"}}"#, action);
    (prompt, resp)
}

fn gen_batch(rng: &mut Rng) -> (String, String) {
    let (p1, r1) = match rng.gen_range(4) {
        0 => gen_theme(rng),
        1 => gen_editor_action(rng),
        2 => gen_panel(rng),
        _ => gen_component(rng),
    };
    let (p2, r2) = match rng.gen_range(4) {
        0 => gen_gallery(rng),
        1 => gen_snap_rows(rng),
        2 => gen_editor_action(rng),
        _ => gen_component(rng),
    };
    let joiner = pick(rng, &[" and ", " then ", ", then ", " and also "]);
    let prompt = format!("{}{}{}", p1, joiner, p2);
    let resp = format!(r#"{{"op":"batch","steps":[{},{}]}}"#, r1, r2);
    (prompt, resp)
}

fn gen_route_large(rng: &mut Rng) -> (String, String) {
    let (task, prompt) = match rng.gen_range(7) {
        0 => {
            let templates = [
                "write a rust struct for {} with serde",
                "implement {} in rust",
                "how do i write {} in rust using crossbeam",
                "build a fast rust function to {}",
                "write an egui widget for {}",
                "implement a trait for {} in rust",
                "write an async rust task that {}",
                "create a zero-dependency rust {} helper",
                "write a generic rust iterator for {}",
                "add error handling with Result for {} in rust",
            ];
            let topics = [
                "a file watcher",
                "an LRU cache",
                "parsing command line flags",
                "a ring buffer",
                "tokenizing JSON",
                "a thread pool",
                "reading a CSV stream",
                "a color picker",
                "a fuzzy finder",
                "a background worker",
                "an undo stack",
                "a diff algorithm",
                "a TCP echo server",
                "a binary search tree",
                "syntax highlighting",
                "a config loader",
                "a tree-sitter query",
                "a markdown parser",
            ];
            let t = pick(rng, &templates);
            let x = pick(rng, &topics);
            ("rust_code", t.replacen("{}", x, 1))
        }
        1 => {
            let templates = [
                "fix this rust borrow checker error: {}",
                "why does rustc say {}",
                "help me fix {} in rust",
                "my rust code fails to compile with {}",
                "how do i resolve lifetime error {}",
                "fix cargo check error {}",
                "debug this rust panic: {}",
            ];
            let errs = [
                "use of moved value E0382",
                "cannot borrow as mutable because it is also borrowed as immutable E0502",
                "borrowed value does not live long enough E0597",
                "future cannot be sent between threads safely",
                "cannot move out of self which is behind a mutable reference",
                "the trait Send is not implemented for Rc",
                "mismatched types expected String found &str",
                "temporary value dropped while borrowed",
                "recursive type has infinite size",
                "index out of bounds in slice",
                "cannot return reference to local variable",
                "missing lifetime specifier E0106",
                "multiple applicable items in scope",
                "cannot borrow captured variable as mutable in Fn closure",
            ];
            let t = pick(rng, &templates);
            let e = pick(rng, &errs);
            ("rust_fix", t.replacen("{}", e, 1))
        }
        2 => {
            let prompts = [
                "refactor this function to avoid unnecessary clones",
                "split this large module into smaller clean files",
                "optimize this loop to stop allocating inside each iteration",
                "clean up this nested match expression",
                "refactor this error handling to use a custom enum",
                "make this parser cleaner and easier to read",
                "replace these unwrap calls with proper propagation",
                "deduplicate the rendering logic across these two panels",
                "optimize the string builder in this hot path",
                "refactor this state machine to use typestate",
                "simplify this closure chain",
                "extract this repeated validation logic into a helper",
            ];
            ("refactor", pick(rng, &prompts).to_string())
        }
        3 => {
            let prompts = [
                "explain what this lifetime annotation does",
                "what is the difference between Arc and Rc in rust",
                "explain how this macro expands",
                "walk me through how egui immediate mode layout works",
                "why is Pin needed for self-referential futures",
                "explain this regex pattern step by step",
                "compare mpsc channels and crossbeam channels",
                "what does dyn Trait vs impl Trait mean here",
                "explain why this function is slow",
                "how does tree-sitter incremental parsing work",
                "what does Box::leak actually do",
                "explain borrow splitting on struct fields",
            ];
            ("explain", pick(rng, &prompts).to_string())
        }
        4 => {
            let templates = [
                "design a complete multi-section sml website for {}",
                "write a full .space landing page for {}",
                "generate an entire website with copy and layout for {}",
                "build a custom dark-glass sml homepage for {}",
                "create a full interactive .space portfolio site for {}",
            ];
            let topics = [
                "an indie sci-fi film studio",
                "a violin maker and conservatory",
                "a neighborhood espresso bar",
                "a rust open-source operating system",
                "a photography exhibition",
                "an astronomy club",
                "a retro synth music label",
                "a botanical garden",
                "a robotics startup",
                "a local bookstore",
            ];
            let t = pick(rng, &templates);
            let x = pick(rng, &topics);
            ("sml_page", t.replacen("{}", x, 1))
        }
        5 => {
            let prompts = [
                "write a responsive css animation for a glowing button",
                "build a javascript debounce utility function",
                "write a php script to validate and save a contact form",
                "create an accessible html modal dialog with keyboard support",
                "write a css grid layout that collapses cleanly on mobile",
                "build a js async fetch wrapper with retries and timeout",
                "write a parameterized sql query in php pdo",
                "fix this flexbox alignment bug in my navbar",
                "write a javascript intersection observer for lazy images",
                "create a php json api endpoint with cors headers",
            ];
            ("web_code", pick(rng, &prompts).to_string())
        }
        _ => {
            let prompts = [
                "write unit tests for the tokenizer module",
                "draft a clear git commit message for these changes",
                "write a README section explaining how to build and run",
                "suggest a good architecture for a plugin system",
                "write a regex that matches semantic version strings",
                "add doc comments to all public functions in this file",
                "how should I structure this Cargo workspace",
                "write a benchmark comparing these two sorting approaches",
                "summarize what changed in this diff",
                "review this code for edge cases and security issues",
            ];
            ("general_chat", pick(rng, &prompts).to_string())
        }
    };
    let resp = format!(r#"{{"op":"route","target":"large","task":"{}"}}"#, task);
    (prompt, resp)
}

/// Generate `count` deterministic `(prompt, aiep_json)` pairs for Space Editor.
pub fn generate_editor_dataset(count: usize, seed: u64) -> Vec<(String, String)> {
    let mut rng = Rng::new(seed);
    let mut out = Vec::with_capacity(count);

    for _ in 0..count {
        // Weighted mix: ~32% route-to-large, ~68% direct editor/SML commands & batches
        let r = rng.gen_range(100);
        let (raw_prompt, raw_resp) = match r {
            0..=10 => gen_theme(&mut rng),
            11..=17 => gen_new_page(&mut rng),
            18..=22 => gen_navbar(&mut rng),
            23..=27 => gen_banner(&mut rng),
            28..=34 => gen_panel(&mut rng),
            35..=40 => gen_gallery(&mut rng),
            41..=44 => gen_video(&mut rng),
            45..=54 => gen_component(&mut rng),
            55..=57 => gen_snap_rows(&mut rng),
            58..=63 => gen_editor_action(&mut rng),
            64..=67 => gen_batch(&mut rng),
            _ => gen_route_large(&mut rng),
        };
        let prompt = sanitize(&maybe_polite(&mut rng, raw_prompt));
        let resp = sanitize(&raw_resp);
        out.push((prompt, resp));
    }

    rng.shuffle(&mut out);
    out
}
