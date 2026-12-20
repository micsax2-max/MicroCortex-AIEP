use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{EngineSpec, EscalationSpec, PolicySpec};
use crate::safety::MaturityTier;

/// Base engine definition placed at `registry/<domain>/engine.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RegistryEngineBase {
    #[serde(default)]
    pub domain: Option<String>,
    #[serde(default)]
    pub description: String,
    pub command: PathBuf,
    #[serde(default = "default_pipe_args")]
    pub args: Vec<String>,
    #[serde(default)]
    pub policy: PolicySpec,
    #[serde(default)]
    pub escalation: EscalationSpec,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub nl_fallback_cmd: Option<String>,
}

fn default_pipe_args() -> Vec<String> {
    vec!["pipe".to_string()]
}

fn default_true() -> bool {
    true
}

/// Optional metadata placed at `registry/<domain>/[group/]specialists/<name>.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SpecialistMeta {
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub max_tokens: Option<usize>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub policy: Option<PolicySpec>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub maturity: Option<MaturityTier>,
    #[serde(default)]
    pub nl_fallback_cmd: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RegisteredSpecialist {
    /// Canonical target ID: `<domain>/<name>` or `<domain>/<group>/<name>`.
    pub id: String,
    pub domain: String,
    pub group: Option<String>,
    pub name: String,
    pub model: Option<PathBuf>,
    pub tsv: Option<PathBuf>,
    pub keywords: Vec<String>,
    pub enabled: bool,
}

/// Discovered hierarchical routing tree inside `registry/`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RegistryTree {
    pub root: PathBuf,
    pub l1_router: Option<PathBuf>,
    /// `domain -> router.mai`
    pub domain_routers: BTreeMap<String, PathBuf>,
    /// `domain/group -> router.mai`
    pub group_routers: BTreeMap<String, PathBuf>,
    pub specialists: Vec<RegisteredSpecialist>,
}

/// Scan `registry_dir` for:
/// - `registry/router.mai` (optional L1 domain router)
/// - `registry/<domain>/engine.json`
/// - `registry/<domain>/router.mai` (optional L2 router)
/// - `registry/<domain>/specialists/<name>.{json,mai,tsv}`
/// - `registry/<domain>/<group>/router.mai` (optional L3 router)
/// - `registry/<domain>/<group>/specialists/<name>.{json,mai,tsv}`
pub fn load_registry(registry_dir: &Path) -> Result<(RegistryTree, Vec<EngineSpec>), String> {
    let mut tree = RegistryTree {
        root: registry_dir.to_path_buf(),
        ..Default::default()
    };
    let mut specs = Vec::new();

    if !registry_dir.is_dir() {
        return Ok((tree, specs));
    }

    let root_router = registry_dir.join("router.mai");
    if root_router.is_file() {
        tree.l1_router = Some(root_router);
    }

    let mut domain_dirs: Vec<PathBuf> = fs::read_dir(registry_dir)
        .map_err(|e| format!("failed to read registry {}: {e}", registry_dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    domain_dirs.sort();

    for d_dir in domain_dirs {
        let Some(domain_name) = d_dir.file_name().and_then(|n| n.to_str()).map(String::from) else {
            continue;
        };
        if domain_name.starts_with('.') {
            continue;
        }
        let engine_json = d_dir.join("engine.json");
        if !engine_json.is_file() {
            continue;
        }
        let raw = fs::read_to_string(&engine_json)
            .map_err(|e| format!("failed to read {}: {e}", engine_json.display()))?;
        let base: RegistryEngineBase = serde_json::from_str(&raw)
            .map_err(|e| format!("failed to parse {}: {e}", engine_json.display()))?;

        let d_router = d_dir.join("router.mai");
        if d_router.is_file() {
            tree.domain_routers.insert(domain_name.clone(), d_router);
        }

        // Direct specialists under `<domain>/specialists/`.
        let direct_spec_dir = d_dir.join("specialists");
        if direct_spec_dir.is_dir() {
            scan_specialists_dir(
                &direct_spec_dir,
                &d_dir,
                &domain_name,
                None,
                &base,
                &mut tree,
                &mut specs,
            )?;
        }

        // Grouped specialists under `<domain>/<group>/specialists/`.
        let mut sub_dirs: Vec<PathBuf> = fs::read_dir(&d_dir)
            .map_err(|e| format!("failed to read {}: {e}", d_dir.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        sub_dirs.sort();

        for g_dir in sub_dirs {
            let Some(group_name) = g_dir.file_name().and_then(|n| n.to_str()).map(String::from) else {
                continue;
            };
            if group_name == "specialists" || group_name.starts_with('.') {
                continue;
            }
            let g_router = g_dir.join("router.mai");
            if g_router.is_file() {
                tree.group_routers
                    .insert(format!("{domain_name}/{group_name}"), g_router);
            }
            let g_spec_dir = g_dir.join("specialists");
            if g_spec_dir.is_dir() {
                scan_specialists_dir(
                    &g_spec_dir,
                    &d_dir,
                    &domain_name,
                    Some(&group_name),
                    &base,
                    &mut tree,
                    &mut specs,
                )?;
            }
        }
    }

    Ok((tree, specs))
}

fn scan_specialists_dir(
    spec_dir: &Path,
    domain_dir: &Path,
    domain_name: &str,
    dir_group: Option<&str>,
    base: &RegistryEngineBase,
    tree: &mut RegistryTree,
    specs: &mut Vec<EngineSpec>,
) -> Result<(), String> {
    let mut by_stem: HashMap<String, (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>)> =
        HashMap::new();

    for entry in fs::read_dir(spec_dir)
        .map_err(|e| format!("failed to read {}: {e}", spec_dir.display()))?
        .flatten()
    {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(String::from) else {
            continue;
        };
        if stem.starts_with('.') {
            continue;
        }
        let slot = by_stem.entry(stem).or_insert((None, None, None));
        match ext {
            "json" => slot.0 = Some(path),
            "mai" => slot.1 = Some(path),
            "tsv" => slot.2 = Some(path),
            _ => {}
        }
    }

    let mut stems: Vec<String> = by_stem.keys().cloned().collect();
    stems.sort();

    for stem in stems {
        let (json_path, mai_path, tsv_path) = by_stem.remove(&stem).unwrap();
        let meta: SpecialistMeta = if let Some(jp) = &json_path {
            let raw = fs::read_to_string(jp)
                .map_err(|e| format!("failed to read {}: {e}", jp.display()))?;
            serde_json::from_str(&raw)
                .map_err(|e| format!("failed to parse {}: {e}", jp.display()))?
        } else {
            SpecialistMeta::default()
        };

        let group = dir_group.map(String::from).or(meta.group);
        let id = match &group {
            Some(g) => format!("{domain_name}/{g}/{stem}"),
            None => format!("{domain_name}/{stem}"),
        };

        let enabled = meta.enabled.unwrap_or(base.enabled);
        let mut command = base.command.clone();
        let cmd_str = command.to_string_lossy();
        if !command.is_absolute() && (cmd_str.contains('/') || cmd_str.contains('\\')) {
            command = domain_dir.join(&command);
        }

        let mut policy = meta.policy.unwrap_or_else(|| base.policy.clone());
        for p in &mut policy.allowed_paths {
            if !p.is_absolute() {
                *p = domain_dir.join(&*p);
            }
        }

        let keywords = if meta.keywords.is_empty() {
            vec![stem.clone()]
        } else {
            meta.keywords
        };

        tree.specialists.push(RegisteredSpecialist {
            id: id.clone(),
            domain: domain_name.to_string(),
            group,
            name: stem.clone(),
            model: mai_path.clone(),
            tsv: tsv_path.clone(),
            keywords: keywords.clone(),
            enabled,
        });

        specs.push(EngineSpec {
            name: id,
            domain: base.domain.clone().unwrap_or_else(|| domain_name.to_string()),
            description: meta.description.unwrap_or_else(|| base.description.clone()),
            command,
            args: base.args.clone(),
            model: mai_path,
            max_tokens: meta.max_tokens.unwrap_or(128),
            temperature: meta.temperature.unwrap_or(0.0),
            keywords,
            policy,
            log_tsv: tsv_path,
            enabled,
            escalation: base.escalation.clone(),
            quorum: Default::default(),
            model_sha256: None,
            binary_sha256: None,
            maturity: meta.maturity.unwrap_or_default(),
            nl_fallback_cmd: meta.nl_fallback_cmd.or_else(|| base.nl_fallback_cmd.clone()),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_flat_and_grouped_specialists() {
        let root = std::env::temp_dir().join(format!("aiep_reg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("fs/specialists")).unwrap();
        fs::create_dir_all(root.join("image/filters/specialists")).unwrap();

        fs::write(
            root.join("fs/engine.json"),
            r#"{"command":"/bin/echo","description":"fs base"}"#,
        )
        .unwrap();
        fs::write(
            root.join("fs/specialists/list.json"),
            r#"{"keywords":["list","ls"]}"#,
        )
        .unwrap();

        fs::write(
            root.join("image/engine.json"),
            r#"{"command":"/bin/echo","domain":"image"}"#,
        )
        .unwrap();
        fs::write(root.join("image/filters/router.mai"), b"").unwrap();
        fs::write(
            root.join("image/filters/specialists/blur.json"),
            r#"{"keywords":["blur","gaussian"]}"#,
        )
        .unwrap();

        let (tree, specs) = load_registry(&root).unwrap();
        assert_eq!(specs.len(), 2);
        let ids: Vec<&str> = tree.specialists.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"fs/list"));
        assert!(ids.contains(&"image/filters/blur"));
        assert!(tree.group_routers.contains_key("image/filters"));

        let _ = fs::remove_dir_all(&root);
    }
}
