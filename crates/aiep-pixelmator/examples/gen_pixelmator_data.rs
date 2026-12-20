use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};

fn main() {
    let args: Vec<String> = env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "data/pixelmator_data.tsv".to_string());
    let count: usize = args
        .get(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);

    let templates: Vec<(&str, &str)> = vec![
        ("remove background in pixelmator pro", r#"{"cmd":"ml_action","action":"remove_background"}"#),
        ("pixelmator remove background", r#"{"cmd":"ml_action","action":"remove_background"}"#),
        ("cut out background in pixelmator", r#"{"cmd":"ml_action","action":"remove_background"}"#),
        ("upscale image in pixelmator pro", r#"{"cmd":"ml_action","action":"super_resolution"}"#),
        ("pixelmator super resolution", r#"{"cmd":"ml_action","action":"super_resolution"}"#),
        ("enhance photo in pixelmator pro", r#"{"cmd":"ml_action","action":"enhance"}"#),
        ("pixelmator auto enhance", r#"{"cmd":"ml_action","action":"enhance"}"#),
        ("denoise image in pixelmator pro", r#"{"cmd":"ml_action","action":"denoise","intensity":0.5}"#),
        ("remove noise in pixelmator", r#"{"cmd":"ml_action","action":"denoise","intensity":0.5}"#),
        ("deband image in pixelmator", r#"{"cmd":"ml_action","action":"deband"}"#),
        ("auto white balance in pixelmator", r#"{"cmd":"ml_action","action":"auto_white_balance"}"#),
        ("fix lighting in pixelmator", r#"{"cmd":"ml_action","action":"auto_light"}"#),
        ("auto color balance in pixelmator", r#"{"cmd":"ml_action","action":"auto_color_balance"}"#),
        ("select subject in pixelmator pro", r#"{"cmd":"ml_action","action":"select_subject"}"#),
        ("resize image to 1920x1080 in pixelmator", r#"{"cmd":"transform","action":"resize","width":1920,"height":1080}"#),
        ("resize image to 1080x1080 in pixelmator", r#"{"cmd":"transform","action":"resize","width":1080,"height":1080}"#),
        ("rotate right in pixelmator", r#"{"cmd":"transform","action":"rotate_right"}"#),
        ("rotate left in pixelmator", r#"{"cmd":"transform","action":"rotate_left"}"#),
        ("rotate 180 in pixelmator", r#"{"cmd":"transform","action":"rotate_180"}"#),
        ("flip horizontally in pixelmator", r#"{"cmd":"transform","action":"flip_h"}"#),
        ("flip vertically in pixelmator", r#"{"cmd":"transform","action":"flip_v"}"#),
        ("trim canvas in pixelmator", r#"{"cmd":"transform","action":"trim"}"#),
        ("merge all layers in pixelmator", r#"{"cmd":"transform","action":"merge_all"}"#),
        ("flatten layers in pixelmator", r#"{"cmd":"transform","action":"merge_all"}"#),
        ("undo in pixelmator", r#"{"cmd":"transform","action":"undo"}"#),
        ("redo in pixelmator", r#"{"cmd":"transform","action":"redo"}"#),
        ("export pixelmator image as png", r#"{"cmd":"export","format":"PNG"}"#),
        ("export pixelmator image as jpeg", r#"{"cmd":"export","format":"JPEG"}"#),
        ("export pixelmator image as webp for web", r#"{"cmd":"export","format":"WebP","for_web":true}"#),
        ("export pixelmator to desktop as png", r#"{"cmd":"export","path":"~/Desktop","format":"PNG"}"#),
        ("new pixelmator document 1920x1080", r#"{"cmd":"new_doc","width":1920,"height":1080}"#),
        ("new pixelmator document from clipboard", r#"{"cmd":"new_doc","from_clipboard":true}"#),
        ("pixelmator status", r#"{"cmd":"status"}"#),
        ("what is open in pixelmator pro", r#"{"cmd":"status"}"#),
    ];

    if let Some(parent) = std::path::Path::new(&out_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = File::create(&out_path).expect("create dataset file");
    let mut w = BufWriter::new(file);

    for i in 0..count {
        let (prompt, json) = templates[i % templates.len()];
        let parsed: serde_json::Value = serde_json::from_str(json).expect("valid json");
        assert!(parsed.get("cmd").is_some());
        writeln!(w, "{prompt}\t{json}").expect("write row");
    }
    w.flush().expect("flush");
    println!("wrote {count} verified rows to {out_path}");
}
