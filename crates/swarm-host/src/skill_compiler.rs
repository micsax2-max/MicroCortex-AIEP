use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::config::SwarmConfig;
use crate::registry::{RegistryTree, SpecialistMeta};
use crate::safety::MaturityTier;

#[derive(Clone, Debug, Serialize)]
pub struct CompileReport {
    pub skill_id: String,
    pub tsv_path: PathBuf,
    pub meta_path: PathBuf,
    pub model_path: PathBuf,
    pub unique_seed_rows: usize,
    pub augmented_rows: usize,
    pub trained: bool,
}

pub struct CompileOptions<'a> {
    pub domain: &'a str,
    pub skill_name: &'a str,
    pub group: Option<&'a str>,
    pub from_tsv: Option<&'a Path>,
    pub min_count: usize,
    pub target_rows: usize,
    pub preset: &'a str,
    pub steps: usize,
    pub dry_run: bool,
}

/// Compile repeated verified `(prompt, aiep_json)` rows (e.g. from escalated flywheel logs)
/// into a brand-new specialist under `registry/<domain>/[group/]specialists/<skill_name>.{json,tsv,mai}`.
pub fn compile_skill(config: &SwarmConfig, opts: &CompileOptions<'_>) -> Result<CompileReport, String> {
    let registry_dir = config
        .registry_dir
        .as_ref()
        .ok_or_else(|| "no `registry_dir` configured in manifest".to_string())?;

    let source_tsv = match opts.from_tsv {
        Some(p) => p.to_path_buf(),
        None => {
            let fw = config
                .flywheel_dir
                .as_ref()
                .ok_or_else(|| "no `flywheel_dir` configured; pass `--from <tsv>`".to_string())?;
            let esc = fw.join("escalated").join(format!("{}.tsv", opts.domain));
            if esc.is_file() {
                esc
            } else {
                fw.join(format!("{}.tsv", opts.domain))
            }
        }
    };

    if !source_tsv.is_file() {
        return Err(format!("source TSV not found: {}", source_tsv.display()));
    }

    let raw = fs::read_to_string(&source_tsv)
        .map_err(|e| format!("failed to read {}: {e}", source_tsv.display()))?;

    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for line in raw.lines() {
        let Some((p, j)) = line.split_once('\t') else { continue };
        let p = p.trim();
        let j = j.trim();
        if p.is_empty() || j.is_empty() {
            continue;
        }
        // Only keep rows with valid JSON targets.
        if serde_json::from_str::<serde_json::Value>(j).is_err() {
            continue;
        }
        *counts.entry((p.to_string(), j.to_string())).or_insert(0) += 1;
    }

    let seeds: Vec<(String, String)> = counts
        .into_iter()
        .filter(|(_, c)| *c >= opts.min_count.max(1))
        .map(|(pair, _)| pair)
        .collect();

    if seeds.is_empty() {
        return Err(format!(
            "no valid rows met min_count={} in {}",
            opts.min_count,
            source_tsv.display()
        ));
    }

    // Build augmented rows with lightweight deterministic phrasing variations.
    let mut augmented = Vec::with_capacity(opts.target_rows.max(seeds.len()));
    let mut idx = 0usize;
    let total = opts.target_rows.max(seeds.len());
    while augmented.len() < total {
        let (p, j) = &seeds[idx % seeds.len()];
        let variant = match (idx / seeds.len()) % 4 {
            0 => p.clone(),
            1 => format!("please {p}"),
            2 => p.to_lowercase(),
            _ => format!("{p} now"),
        };
        augmented.push((variant, j.clone()));
        idx += 1;
    }

    let mut spec_dir = registry_dir.join(opts.domain);
    if let Some(g) = opts.group {
        spec_dir = spec_dir.join(g);
    }
    spec_dir = spec_dir.join("specialists");

    let skill_id = match opts.group {
        Some(g) => format!("{}/{}/{}", opts.domain, g, opts.skill_name),
        None => format!("{}/{}", opts.domain, opts.skill_name),
    };
    let tsv_path = spec_dir.join(format!("{}.tsv", opts.skill_name));
    let meta_path = spec_dir.join(format!("{}.json", opts.skill_name));
    let model_path = spec_dir.join(format!("{}.mai", opts.skill_name));

    if opts.dry_run {
        return Ok(CompileReport {
            skill_id,
            tsv_path,
            meta_path,
            model_path,
            unique_seed_rows: seeds.len(),
            augmented_rows: augmented.len(),
            trained: false,
        });
    }

    fs::create_dir_all(&spec_dir)
        .map_err(|e| format!("failed to create {}: {e}", spec_dir.display()))?;

    let mut tsv_buf = String::new();
    for (p, j) in &augmented {
        tsv_buf.push_str(p);
        tsv_buf.push('\t');
        tsv_buf.push_str(j);
        tsv_buf.push('\n');
    }
    fs::write(&tsv_path, tsv_buf)
        .map_err(|e| format!("failed to write {}: {e}", tsv_path.display()))?;

    let keywords = extract_keywords(&seeds);
    let meta = SpecialistMeta {
        group: opts.group.map(String::from),
        description: Some(format!(
            "Auto-compiled skill from {} ({} seeds)",
            source_tsv.display(),
            seeds.len()
        )),
        keywords,
        max_tokens: Some(128),
        temperature: Some(0.0),
        policy: None,
        enabled: Some(true),
        // Newly compiled skills start in Shadow maturity ("younger inside, older forage").
        maturity: Some(MaturityTier::Shadow),
        nl_fallback_cmd: None,
    };
    let meta_json = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    fs::write(&meta_path, meta_json)
        .map_err(|e| format!("failed to write {}: {e}", meta_path.display()))?;

    train_and_quantize(config, &tsv_path, &model_path, opts.preset, opts.steps)?;

    Ok(CompileReport {
        skill_id,
        tsv_path,
        meta_path,
        model_path,
        unique_seed_rows: seeds.len(),
        augmented_rows: augmented.len(),
        trained: true,
    })
}

/// Retrain a single branch router (`"root"` for L1, `"<domain>"` for L2, `"<domain>/<group>"` for L3)
/// without touching any other branch in the registry tree.
pub fn train_branch_router(
    config: &SwarmConfig,
    tree: &RegistryTree,
    branch: &str,
    preset: &str,
    steps: usize,
) -> Result<(PathBuf, usize), String> {
    let mut rows: Vec<(String, String)> = Vec::new();
    let out_router = if branch == "root" {
        for sp in tree.specialists.iter().filter(|s| s.enabled) {
            for kw in &sp.keywords {
                rows.push((kw.clone(), sp.domain.clone()));
                rows.push((format!("please {kw}"), sp.domain.clone()));
            }
            if let Some(tsv) = &sp.tsv {
                collect_prompts_for_label(tsv, &sp.domain, &mut rows);
            }
        }
        tree.root.join("router.mai")
    } else if let Some((domain, group)) = branch.split_once('/') {
        for sp in tree
            .specialists
            .iter()
            .filter(|s| s.enabled && s.domain == domain && s.group.as_deref() == Some(group))
        {
            for kw in &sp.keywords {
                rows.push((kw.clone(), sp.name.clone()));
            }
            if let Some(tsv) = &sp.tsv {
                collect_prompts_for_label(tsv, &sp.name, &mut rows);
            }
        }
        tree.root.join(domain).join(group).join("router.mai")
    } else {
        for sp in tree.specialists.iter().filter(|s| s.enabled && s.domain == branch) {
            let label = sp.group.as_deref().unwrap_or(sp.name.as_str());
            for kw in &sp.keywords {
                rows.push((kw.clone(), label.to_string()));
            }
            if let Some(tsv) = &sp.tsv {
                collect_prompts_for_label(tsv, label, &mut rows);
            }
        }
        tree.root.join(branch).join("router.mai")
    };

    if rows.is_empty() {
        return Err(format!("no training rows found for branch '{branch}'"));
    }

    let tmp_tsv = std::env::temp_dir().join(format!(
        "aiep_router_{}_{}.tsv",
        branch.replace('/', "_"),
        std::process::id()
    ));
    let mut buf = String::new();
    for (p, label) in &rows {
        buf.push_str(p);
        buf.push('\t');
        buf.push_str(label);
        buf.push('\n');
    }
    fs::write(&tmp_tsv, buf).map_err(|e| format!("failed to write temp router TSV: {e}"))?;

    let res = train_and_quantize(config, &tmp_tsv, &out_router, preset, steps);
    let _ = fs::remove_file(&tmp_tsv);
    res?;
    Ok((out_router, rows.len()))
}

fn collect_prompts_for_label(tsv: &Path, label: &str, out: &mut Vec<(String, String)>) {
    let Ok(raw) = fs::read_to_string(tsv) else { return };
    for line in raw.lines().take(200) {
        if let Some((p, _)) = line.split_once('\t') {
            let p = p.trim();
            if !p.is_empty() {
                out.push((p.to_string(), label.to_string()));
            }
        }
    }
}

fn extract_keywords(seeds: &[(String, String)]) -> Vec<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "from", "into", "this", "that", "please", "now", "file",
        "files", "to", "in", "of", "on", "at", "by", "as", "is", "it", "be", "or", "an", "a",
    ];
    let mut set = BTreeSet::new();
    for (p, _) in seeds {
        for tok in p.split(|c: char| !c.is_alphanumeric()) {
            let w = tok.to_lowercase();
            if w.len() >= 3 && !STOP.contains(&w.as_str()) {
                set.insert(w);
            }
        }
    }
    set.into_iter().take(12).collect()
}

fn train_and_quantize(
    config: &SwarmConfig,
    tsv_path: &Path,
    model_out: &Path,
    preset: &str,
    steps: usize,
) -> Result<(), String> {
    let micro_ai_bin = config
        .micro_ai_bin
        .as_ref()
        .map(PathBuf::as_path)
        .unwrap_or_else(|| Path::new("micro-ai"));
    let f32_tmp = model_out.with_extension("f32.tmp.mai");

    if let Some(parent) = model_out.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }

    let status = Command::new(micro_ai_bin)
        .args([
            "train",
            "--data",
            &tsv_path.to_string_lossy(),
            "--preset",
            preset,
            "--steps",
            &steps.to_string(),
            "--grad-accum",
            "8",
            "--lr",
            "0.004",
            "--out",
            &f32_tmp.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("failed to spawn {}: {e}", micro_ai_bin.display()))?;
    if !status.success() {
        return Err(format!("micro-ai train exited with {status}"));
    }

    let q_status = Command::new(micro_ai_bin)
        .args([
            "quantize",
            "--in",
            &f32_tmp.to_string_lossy(),
            "--out",
            &model_out.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("failed to spawn {} quantize: {e}", micro_ai_bin.display()))?;
    let _ = fs::remove_file(&f32_tmp);
    if !q_status.success() {
        return Err(format!("micro-ai quantize exited with {q_status}"));
    }
    Ok(())
}
