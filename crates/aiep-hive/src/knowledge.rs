use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::embed_text;
use crate::hnsw::BinVec;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Engram {
    pub id: String,
    pub title: String,
    pub topic: String,
    pub fact: String,
    pub source: String,
    pub created_ms: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn load_engrams(path: &Path) -> Vec<Engram> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .filter_map(|l| serde_json::from_str::<Engram>(l.trim()).ok())
        .collect()
}

pub fn append_engrams(path: &Path, items: &[Engram]) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let existing: HashSet<String> = load_engrams(path).into_iter().map(|e| e.id).collect();
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open knowledge file: {e}"))?;

    let mut added = 0usize;
    let mut seen = existing;
    for item in items {
        if !seen.insert(item.id.clone()) {
            continue;
        }
        if let Ok(line) = serde_json::to_string(item) {
            writeln!(f, "{line}").map_err(|e| format!("write engram: {e}"))?;
            added += 1;
        }
    }
    Ok(added)
}

/// Recursively ingest text/Markdown/code documentation from a local folder into compact engrams.
pub fn ingest_folder(
    folder: &Path,
    knowledge_path: &Path,
    max_files: usize,
) -> Result<(Vec<Engram>, usize), String> {
    if !folder.exists() {
        return Err(format!("folder not found: {}", folder.display()));
    }
    let topic = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("local")
        .to_string();

    let mut files = Vec::new();
    if folder.is_file() {
        files.push(folder.to_path_buf());
    } else {
        collect_text_files(folder, 0, 5, max_files.clamp(1, 500), &mut files);
    }

    let mut extracted = Vec::new();
    let ts = now_ms();

    for fpath in &files {
        let Ok(raw) = fs::read_to_string(fpath) else {
            continue;
        };
        let fname = fpath
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("doc")
            .to_string();
        let src_str = fpath.to_string_lossy().to_string();

        let chunks = extract_document_facts(&fname, &raw, 8);
        for (idx, (title, fact)) in chunks.into_iter().enumerate() {
            let id = format!("local:{}:{}:{idx}", slug(&topic), slug(&title));
            extracted.push(Engram {
                id,
                title,
                topic: topic.clone(),
                fact,
                source: src_str.clone(),
                created_ms: ts,
            });
        }
    }

    let added = append_engrams(knowledge_path, &extracted)?;
    Ok((extracted, added))
}

fn collect_text_files(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    max_files: usize,
    out: &mut Vec<std::path::PathBuf>,
) {
    if depth > max_depth || out.len() >= max_files {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= max_files {
            break;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.')
            || matches!(
                name.as_str(),
                "target" | "node_modules" | "data" | "models" | "bundles" | "flywheel_logs"
            )
        {
            continue;
        }
        if path.is_dir() {
            collect_text_files(&path, depth + 1, max_depth, max_files, out);
        } else if path.is_file() {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "md" | "txt" | "rst" | "org") {
                if let Ok(meta) = entry.metadata() {
                    if meta.len() > 0 && meta.len() <= 512_000 {
                        out.push(path);
                    }
                }
            }
        }
    }
}

fn extract_document_facts(filename: &str, raw: &str, max_chunks: usize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut current_heading = filename.to_string();
    let mut para_buf = String::new();

    let flush = |heading: &str, buf: &mut String, out: &mut Vec<(String, String)>| {
        let cleaned = buf
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        buf.clear();
        if cleaned.len() < 30 {
            return;
        }
        // Skip pure markdown tables / code fence noise
        if cleaned.starts_with('|') || cleaned.starts_with("```") {
            return;
        }
        let fact = truncate_chars(&cleaned, 240);
        out.push((heading.to_string(), fact));
    };

    let mut in_code = false;
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if t.starts_with('#') {
            flush(&current_heading, &mut para_buf, &mut out);
            if out.len() >= max_chunks {
                break;
            }
            let h = t.trim_start_matches('#').trim();
            if !h.is_empty() {
                current_heading = format!("{filename} — {h}");
            }
            continue;
        }
        if t.is_empty() {
            flush(&current_heading, &mut para_buf, &mut out);
            if out.len() >= max_chunks {
                break;
            }
            continue;
        }
        if !para_buf.is_empty() {
            para_buf.push(' ');
        }
        para_buf.push_str(t.trim_start_matches(|c: char| matches!(c, '-' | '*' | '>')));
    }
    if out.len() < max_chunks {
        flush(&current_heading, &mut para_buf, &mut out);
    }
    out
}

/// Study a topic online via Wikipedia's free public search + summary API (zero API key),
/// distilling the top articles into compact offline engrams stored in `data/knowledge.jsonl`.
pub fn study_wikipedia_topic(
    topic: &str,
    limit: usize,
    knowledge_path: &Path,
) -> Result<(Vec<Engram>, usize), String> {
    let lim = limit.clamp(1, 25);
    let encoded = url_encode(topic.trim());
    let search_url = format!(
        "https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch={encoded}&srlimit={lim}&format=json"
    );

    let output = Command::new("/usr/bin/curl")
        .args([
            "-sS",
            "-L",
            "-m",
            "12",
            "-A",
            "MicroCortex-AIEP/0.2 (https://github.com/microcortex-aiep)",
            &search_url,
        ])
        .output()
        .map_err(|e| format!("failed to invoke curl: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("Wikipedia fetch failed: {stderr}"));
    }

    let body = String::from_utf8_lossy(&output.stdout);
    let val: Value = serde_json::from_str(&body)
        .map_err(|e| format!("invalid Wikipedia JSON: {e}"))?;

    let items = val
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let ts = now_ms();
    let mut engrams = Vec::new();
    for item in items {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let raw_snip = item
            .get("snippet")
            .and_then(Value::as_str)
            .unwrap_or("");
        if title.is_empty() {
            continue;
        }
        let fact = truncate_chars(&strip_html_tags(raw_snip), 240);
        if fact.len() < 15 {
            continue;
        }
        let source = format!("https://en.wikipedia.org/wiki/{}", title.replace(' ', "_"));
        let id = format!("wiki:{}", slug(&title));
        engrams.push(Engram {
            id,
            title,
            topic: topic.trim().to_string(),
            fact,
            source,
            created_ms: ts,
        });
    }

    let added = append_engrams(knowledge_path, &engrams)?;
    Ok((engrams, added))
}

/// 100% offline semantic recall over learned knowledge engrams using 256-bit Binary Hamming
/// similarity + lexical token overlap.
pub fn recall_knowledge(knowledge_path: &Path, query: &str, top_k: usize) -> Vec<(f32, Engram)> {
    let all = load_engrams(knowledge_path);
    if all.is_empty() {
        return Vec::new();
    }
    let q_bin = BinVec::quantize(&embed_text(query));
    let q_low = query.to_ascii_lowercase();
    let q_tokens: Vec<&str> = q_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 3)
        .collect();

    let mut scored: Vec<(f32, Engram)> = all
        .into_iter()
        .map(|e| {
            let corpus = format!("{} {} {}", e.title, e.topic, e.fact);
            let e_bin = BinVec::quantize(&embed_text(&corpus));
            let bin_sim = q_bin.similarity(&e_bin);
            let c_low = corpus.to_ascii_lowercase();
            let hits = q_tokens.iter().filter(|&&t| c_low.contains(t)).count();
            let lex_bonus = if q_tokens.is_empty() {
                0.0
            } else {
                (hits as f32 / q_tokens.len() as f32) * 0.45
            };
            (bin_sim * 0.55 + lex_bonus, e)
        })
        .filter(|(score, _)| *score >= 0.32)
        .collect();

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(top_k.clamp(1, 15));
    scored
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn slug(s: &str) -> String {
    s.to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(48)
        .collect()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
