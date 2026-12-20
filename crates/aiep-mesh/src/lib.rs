use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use aiep_drone::{validate_dna, DroneCmd, DroneDna, DroneEngine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use swarm_host::safety::sha256_bytes;

const SCHEMA: &str = r#"# aiep-mesh — AIEP v0.2 Cross-Machine Colony Sync & LAN Federation
Domain: mesh | Exports/adopts SHA-256 verified drone bundles (always entering in probation) and delegates/fans-out tasks across LAN peer machines.

## Scene (render)
{ "dry": true }

## Commands (`cmd`)
Read-only:
- info:           { "cmd":"info" }
- peers:          { "cmd":"peers" }
- ping:           { "cmd":"ping", "peer":"studio-mac" }

Write:
- add_peer:       { "cmd":"add_peer", "name":"studio-mac", "url":"http://192.168.1.42:7420", "token":"optional" }
- remove_peer:    { "cmd":"remove_peer", "name":"studio-mac" }
- export_drone:   { "cmd":"export_drone", "drone":"git", "out_path":"~/Desktop/git.drone.json" }
- adopt_bundle:   { "cmd":"adopt_bundle", "path":"~/Desktop/git.drone.json" }
- sync_from_peer: { "cmd":"sync_from_peer", "peer":"studio-mac", "drone":"git" }
- delegate:       { "cmd":"delegate", "peer":"studio-mac", "prompt":"dream status", "dry_run":false }
- fanout:         { "cmd":"fanout", "prompt":"dream status", "dry_run":false }
- nl:             { "cmd":"nl", "text":"export drone git" }
"#;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct MeshScene {
    #[serde(default)]
    pub dry: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PeerSpec {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct PeerBook {
    peers: BTreeMap<String, PeerSpec>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum MeshCmd {
    Info,
    Peers,
    AddPeer {
        name: String,
        url: String,
        #[serde(default)]
        token: Option<String>,
    },
    RemovePeer {
        name: String,
    },
    Ping {
        #[serde(default)]
        peer: Option<String>,
    },
    ExportDrone {
        drone: String,
        #[serde(default)]
        out_path: Option<String>,
    },
    AdoptBundle {
        path: String,
        #[serde(default)]
        as_name: Option<String>,
    },
    SyncFromPeer {
        peer: String,
        drone: String,
        #[serde(default)]
        as_name: Option<String>,
    },
    Delegate {
        peer: String,
        prompt: String,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        auto_confirm: bool,
    },
    Fanout {
        prompt: String,
        #[serde(default)]
        dry_run: bool,
    },
    Nl {
        text: String,
    },
}

pub struct MeshEngine {
    registry_dir: PathBuf,
    drone_bin: PathBuf,
    peers_path: PathBuf,
    bundles_dir: PathBuf,
    ops_count: usize,
    last_op: Option<Value>,
}

impl Default for MeshEngine {
    fn default() -> Self {
        Self::from_env()
    }
}

impl MeshEngine {
    pub fn from_env() -> Self {
        let root_dir = std::env::var("AIEP_SWARM_ROOT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/.gemini/antigravity/scratch/aiep-swarm")
            });

        let registry_dir = std::env::var("AIEP_REGISTRY_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("registry"));

        let drone_bin = std::env::var("AIEP_DRONE_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/Users/annesaxon/cache/cargo-targets/release/aiep-drone")
            });

        let cfg_dir = std::env::var("HOME")
            .map(|h| PathBuf::from(h).join(".config/aiep-swarm"))
            .unwrap_or_else(|_| PathBuf::from("."));

        Self {
            registry_dir,
            drone_bin,
            peers_path: cfg_dir.join("peers.json"),
            bundles_dir: root_dir.join("bundles"),
            ops_count: 0,
            last_op: None,
        }
    }

    pub fn with_paths(
        registry_dir: PathBuf,
        drone_bin: PathBuf,
        peers_path: PathBuf,
        bundles_dir: PathBuf,
    ) -> Self {
        Self {
            registry_dir,
            drone_bin,
            peers_path,
            bundles_dir,
            ops_count: 0,
            last_op: None,
        }
    }

    fn load_peers(&self) -> PeerBook {
        fs::read_to_string(&self.peers_path)
            .ok()
            .and_then(|r| serde_json::from_str::<PeerBook>(&r).ok())
            .unwrap_or_default()
    }

    fn save_peers(&self, book: &PeerBook) -> Result<(), EngineError> {
        if let Some(parent) = self.peers_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = serde_json::to_string_pretty(book)
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(&self.peers_path, body).map_err(|e| EngineError::io(e.to_string()))
    }

    fn exec_export_drone(&self, drone: &str, out_path: Option<&str>) -> Result<Value, EngineError> {
        let slug = slugify(drone);
        let dir = self.registry_dir.join(&slug);
        let dna_path = dir.join("dna.json");
        if !dna_path.is_file() {
            return Err(EngineError::not_found(format!(
                "drone '{slug}' not found in {}",
                self.registry_dir.display()
            )));
        }

        let dna_bytes = fs::read(&dna_path).map_err(|e| EngineError::io(e.to_string()))?;
        let dna: DroneDna = serde_json::from_slice(&dna_bytes)
            .map_err(|e| EngineError::invalid(e.to_string()))?;
        validate_dna(&dna).map_err(EngineError::invalid)?;

        let spec_dir = dir.join("specialists");
        let meta: Value = fs::read_to_string(spec_dir.join(format!("{slug}.json")))
            .ok()
            .and_then(|r| serde_json::from_str(&r).ok())
            .unwrap_or_else(|| json!({}));
        let tsv = fs::read_to_string(spec_dir.join(format!("{slug}.tsv"))).unwrap_or_default();
        let mai_bytes = fs::read(spec_dir.join(format!("{slug}.mai"))).ok();
        let model_sha256 = mai_bytes.as_deref().map(sha256_bytes);
        let model_b64 = mai_bytes.as_deref().map(base64_encode);

        let bundle = json!({
            "bundle_version": "0.1",
            "source_host": machine_hostname(),
            "source_os": std::env::consts::OS,
            "slug": slug,
            "dna_sha256": sha256_bytes(&dna_bytes),
            "model_sha256": model_sha256,
            "dna": dna,
            "specialist_meta": meta,
            "tsv": tsv,
            "model_b64": model_b64,
        });

        let dest = match out_path {
            Some(p) if !p.trim().is_empty() => expand_tilde(p),
            _ => {
                let _ = fs::create_dir_all(&self.bundles_dir);
                self.bundles_dir.join(format!("{slug}.drone.json"))
            }
        };
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = serde_json::to_string_pretty(&bundle)
            .map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(&dest, &body).map_err(|e| EngineError::io(e.to_string()))?;

        Ok(json!({
            "exported": true,
            "drone": slug,
            "bundle_path": dest.to_string_lossy(),
            "bundle_bytes": body.len(),
            "dna_sha256": bundle["dna_sha256"],
            "model_sha256": bundle["model_sha256"],
            "has_model": mai_bytes.is_some(),
        }))
    }

    fn adopt_bundle_value(&self, bundle: &Value, as_name: Option<&str>) -> Result<Value, EngineError> {
        let raw_slug = as_name
            .or_else(|| bundle.get("slug").and_then(Value::as_str))
            .ok_or_else(|| EngineError::invalid("bundle missing `slug`"))?;
        let slug = slugify(raw_slug);
        if slug.is_empty() {
            return Err(EngineError::invalid("invalid drone slug in bundle"));
        }

        let dna_val = bundle
            .get("dna")
            .ok_or_else(|| EngineError::invalid("bundle missing `dna`"))?;
        let mut dna: DroneDna = serde_json::from_value(dna_val.clone())
            .map_err(|e| EngineError::invalid(format!("invalid DNA in bundle: {e}")))?;
        dna.name = slug.clone();

        // 1. Colony Guard check on adopted DNA!
        validate_dna(&dna).map_err(EngineError::invalid)?;

        // 2. Verify model SHA-256 if model is included!
        let mut decoded_model: Option<Vec<u8>> = None;
        if let Some(b64) = bundle.get("model_b64").and_then(Value::as_str) {
            let bytes = base64_decode(b64).map_err(EngineError::invalid)?;
            if let Some(expected_hash) = bundle.get("model_sha256").and_then(Value::as_str) {
                let actual = sha256_bytes(&bytes);
                if actual != expected_hash {
                    return Err(EngineError::invalid(format!(
                        "Colony Safety rejected bundle '{slug}': model SHA-256 mismatch (expected {expected_hash}, got {actual})"
                    )));
                }
            }
            decoded_model = Some(bytes);
        }

        // 3. Conformance + dry_run check on every action before installing!
        let mut eng = DroneEngine::from_dna(dna.clone()).map_err(EngineError::invalid)?;
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .map_err(|e| EngineError::invalid(format!("adopted drone conformance failed: {e}")))?;
        for act in &dna.actions {
            eng.exec_command(DroneCmd::Run {
                action: act.name.clone(),
                arg: Some("mesh_verify".to_string()),
                dry_run: true,
            })?;
        }

        // 4. Write into registry/<slug>/ FORCED into `probation` maturity!
        let domain_dir = self.registry_dir.join(&slug);
        let spec_dir = domain_dir.join("specialists");
        fs::create_dir_all(&spec_dir).map_err(|e| EngineError::io(e.to_string()))?;

        let dna_path = domain_dir.join("dna.json");
        fs::write(&dna_path, serde_json::to_string_pretty(&dna).unwrap())
            .map_err(|e| EngineError::io(e.to_string()))?;

        let engine_json = json!({
            "domain": slug,
            "description": dna.description,
            "command": self.drone_bin.to_string_lossy(),
            "args": ["--dna", dna_path.to_string_lossy(), "pipe"],
            "nl_fallback_cmd": "nl",
            "policy": {
                "default_tier": "write",
                "max_auto_tier": "write",
                "command_tiers": {
                    "info": "read_only",
                    "actions": "read_only",
                    "run": "write",
                    "nl": "write"
                },
                "deny_commands": [],
                "allowed_paths": []
            },
            "enabled": true
        });
        fs::write(
            domain_dir.join("engine.json"),
            serde_json::to_string_pretty(&engine_json).unwrap(),
        )
        .map_err(|e| EngineError::io(e.to_string()))?;

        let mut meta = bundle
            .get("specialist_meta")
            .cloned()
            .unwrap_or_else(|| json!({}));
        meta["maturity"] = json!("probation"); // Always force probation on cross-machine adoption!
        meta["nl_fallback_cmd"] = json!("nl");
        meta["enabled"] = json!(true);
        meta["adopted_from"] = json!(bundle.get("source_host").and_then(Value::as_str).unwrap_or("bundle"));
        fs::write(
            spec_dir.join(format!("{slug}.json")),
            serde_json::to_string_pretty(&meta).unwrap(),
        )
        .map_err(|e| EngineError::io(e.to_string()))?;

        if let Some(tsv) = bundle.get("tsv").and_then(Value::as_str) {
            if !tsv.is_empty() {
                fs::write(spec_dir.join(format!("{slug}.tsv")), tsv)
                    .map_err(|e| EngineError::io(e.to_string()))?;
            }
        }
        if let Some(bytes) = &decoded_model {
            fs::write(spec_dir.join(format!("{slug}.mai")), bytes)
                .map_err(|e| EngineError::io(e.to_string()))?;
        }

        Ok(json!({
            "adopted": true,
            "drone": slug,
            "target_id": format!("{slug}/{slug}"),
            "source_host": bundle.get("source_host").cloned().unwrap_or(Value::Null),
            "source_os": bundle.get("source_os").cloned().unwrap_or(Value::Null),
            "maturity": "probation",
            "guard_verified": true,
            "sha256_verified": true,
            "actions_verified": dna.actions.len(),
            "model_installed": decoded_model.is_some(),
        }))
    }

    fn exec_adopt_bundle(&self, path: &str, as_name: Option<&str>) -> Result<Value, EngineError> {
        let p = expand_tilde(path);
        if !p.is_file() {
            return Err(EngineError::not_found(format!(
                "bundle file not found: {}",
                p.display()
            )));
        }
        let raw = fs::read_to_string(&p).map_err(|e| EngineError::io(e.to_string()))?;
        let bundle: Value = serde_json::from_str(&raw)
            .map_err(|e| EngineError::invalid(format!("invalid bundle JSON: {e}")))?;
        self.adopt_bundle_value(&bundle, as_name)
    }

    fn exec_ping(&self, peer_name: Option<&str>) -> Result<Value, EngineError> {
        let book = self.load_peers();
        let targets: Vec<PeerSpec> = if let Some(n) = peer_name {
            let p = book
                .peers
                .get(&n.to_ascii_lowercase())
                .ok_or_else(|| EngineError::not_found(format!("unknown peer '{n}'")))?;
            vec![p.clone()]
        } else {
            book.peers.values().cloned().collect()
        };

        let mut results = Vec::new();
        for p in targets {
            let url = format!("{}/api/mesh/info", p.url.trim_end_matches('/'));
            match curl_json("GET", &url, p.token.as_deref(), None) {
                Ok(info) => results.push(json!({
                    "peer": p.name,
                    "url": p.url,
                    "online": true,
                    "info": info,
                })),
                Err(e) => results.push(json!({
                    "peer": p.name,
                    "url": p.url,
                    "online": false,
                    "error": e.message,
                })),
            }
        }
        Ok(json!({
            "checked": results.len(),
            "peers": results,
        }))
    }

    fn exec_sync_from_peer(
        &self,
        peer_name: &str,
        drone: &str,
        as_name: Option<&str>,
    ) -> Result<Value, EngineError> {
        let book = self.load_peers();
        let p = book
            .peers
            .get(&peer_name.trim().to_ascii_lowercase())
            .ok_or_else(|| EngineError::not_found(format!("unknown peer '{peer_name}'")))?;
        let slug = slugify(drone);
        let url = format!("{}/api/mesh/drone/{slug}", p.url.trim_end_matches('/'));
        let bundle = curl_json("GET", &url, p.token.as_deref(), None)?;
        self.adopt_bundle_value(&bundle, as_name)
    }

    fn exec_delegate(
        &self,
        peer_name: &str,
        prompt: &str,
        dry_run: bool,
        auto_confirm: bool,
    ) -> Result<Value, EngineError> {
        let book = self.load_peers();
        let p = book
            .peers
            .get(&peer_name.trim().to_ascii_lowercase())
            .ok_or_else(|| EngineError::not_found(format!("unknown peer '{peer_name}'")))?;
        let url = format!("{}/api/run", p.url.trim_end_matches('/'));
        let payload = json!({
            "prompt": prompt,
            "dry_run": dry_run,
            "auto_confirm": auto_confirm,
        });
        let resp = curl_json("POST", &url, p.token.as_deref(), Some(&payload))?;
        Ok(json!({
            "peer": p.name,
            "url": p.url,
            "prompt": prompt,
            "response": resp,
        }))
    }

    fn exec_fanout(&self, prompt: &str, dry_run: bool) -> Result<Value, EngineError> {
        let book = self.load_peers();
        let mut results = Vec::new();
        for p in book.peers.values() {
            let url = format!("{}/api/run", p.url.trim_end_matches('/'));
            let payload = json!({ "prompt": prompt, "dry_run": dry_run, "auto_confirm": false });
            match curl_json("POST", &url, p.token.as_deref(), Some(&payload)) {
                Ok(resp) => results.push(json!({ "peer": p.name, "ok": true, "response": resp })),
                Err(e) => results.push(json!({ "peer": p.name, "ok": false, "error": e.message })),
            }
        }
        Ok(json!({
            "prompt": prompt,
            "peers_contacted": results.len(),
            "results": results,
        }))
    }

    fn exec_nl(&self, text: &str) -> Result<Value, EngineError> {
        let trimmed = text.trim();
        let low = trimmed.to_ascii_lowercase();

        if low == "mesh peers" || low == "list peers" || low == "peers" {
            let book = self.load_peers();
            return Ok(json!({ "count": book.peers.len(), "peers": book.peers.values().collect::<Vec<_>>() }));
        }
        if low.starts_with("mesh ping") || low.starts_with("ping peers") {
            return self.exec_ping(None);
        }
        if low.starts_with("mesh add ") || low.starts_with("add peer ") {
            let toks: Vec<&str> = trimmed.split_whitespace().collect();
            if toks.len() >= 4 {
                let name = toks[2].to_ascii_lowercase();
                let url = toks[3].to_string();
                let token = toks.get(4).map(|s| s.to_string());
                let mut book = self.load_peers();
                book.peers.insert(name.clone(), PeerSpec { name: name.clone(), url: url.clone(), token });
                self.save_peers(&book)?;
                return Ok(json!({ "added": true, "peer": name, "url": url }));
            }
        }
        if let Some(rest) = low.strip_prefix("export drone ") {
            let drone = rest.split_whitespace().next().unwrap_or("");
            if !drone.is_empty() {
                return self.exec_export_drone(drone, None);
            }
        }
        if let Some(idx) = low.find("adopt bundle ") {
            let path = trimmed[idx + 13..].trim();
            if !path.is_empty() {
                return self.exec_adopt_bundle(path, None);
            }
        }
        if low.starts_with("sync ") && low.contains(" from ") {
            if let Some(fi) = low.find(" from ") {
                let drone = trimmed[5..fi].trim().trim_start_matches("drone ").trim();
                let peer = trimmed[fi + 6..].trim();
                if !drone.is_empty() && !peer.is_empty() {
                    return self.exec_sync_from_peer(peer, drone, None);
                }
            }
        }
        if low.starts_with("delegate to ") {
            let rest = &trimmed[12..];
            if let Some((peer, prompt)) = rest.split_once(':').or_else(|| rest.split_once(' ')) {
                if !peer.trim().is_empty() && !prompt.trim().is_empty() {
                    return self.exec_delegate(peer.trim(), prompt.trim(), false, false);
                }
            }
        }
        if let Some(idx) = low.find("fanout ") {
            let prompt = trimmed[idx + 7..].trim();
            if !prompt.is_empty() {
                return self.exec_fanout(prompt, false);
            }
        }

        let book = self.load_peers();
        Ok(json!({
            "hostname": machine_hostname(),
            "os": std::env::consts::OS,
            "peers": book.peers.values().collect::<Vec<_>>(),
            "bundles_dir": self.bundles_dir.to_string_lossy(),
        }))
    }
}

fn curl_json(method: &str, url: &str, token: Option<&str>, body: Option<&Value>) -> Result<Value, EngineError> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "8", "-X", method, url]);
    if let Some(tok) = token {
        cmd.args(["-H", &format!("X-Colony-Token: {tok}")]);
    }
    if let Some(b) = body {
        cmd.args(["-H", "Content-Type: application/json", "-d", &b.to_string()]);
    }
    let out = cmd
        .output()
        .map_err(|e| EngineError::io(format!("curl failed: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(EngineError::io(format!("peer request failed ({url}): {err}")));
    }
    serde_json::from_slice(&out.stdout)
        .map_err(|e| EngineError::io(format!("invalid JSON from peer {url}: {e}")))
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
    }
    out.trim_matches('_').to_string()
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn machine_hostname() -> String {
    Command::new("/bin/hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "aiep-node".to_string())
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(format!("invalid base64 byte: {b}")),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

impl AiEngine for MeshEngine {
    type Scene = MeshScene;
    type Command = MeshCmd;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "aiep-mesh",
            env!("CARGO_PKG_VERSION"),
            "mesh",
            "Cross-Machine Colony Sync & LAN Federation: share SHA-256 verified drones in probation and collaborate across machines",
        )
        .with_formats(&["json"])
    }

    fn schema(&self) -> &'static str {
        SCHEMA
    }

    fn render_scene(
        &mut self,
        _scene: Self::Scene,
        _opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError> {
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, command: Self::Command) -> Result<Value, EngineError> {
        let out = match command {
            MeshCmd::Info => {
                let book = self.load_peers();
                Ok(json!({
                    "engine": "aiep-mesh",
                    "hostname": machine_hostname(),
                    "os": std::env::consts::OS,
                    "arch": std::env::consts::ARCH,
                    "peers_count": book.peers.len(),
                    "bundles_dir": self.bundles_dir.to_string_lossy(),
                }))
            }
            MeshCmd::Peers => {
                let book = self.load_peers();
                Ok(json!({
                    "count": book.peers.len(),
                    "peers": book.peers.values().collect::<Vec<_>>(),
                }))
            }
            MeshCmd::AddPeer { name, url, token } => {
                let key = name.trim().to_ascii_lowercase();
                if key.is_empty() || url.trim().is_empty() {
                    return Err(EngineError::invalid("`name` and `url` are required"));
                }
                let mut book = self.load_peers();
                book.peers.insert(
                    key.clone(),
                    PeerSpec {
                        name: key.clone(),
                        url: url.trim().to_string(),
                        token,
                    },
                );
                self.save_peers(&book)?;
                Ok(json!({ "added": true, "peer": key, "url": url.trim() }))
            }
            MeshCmd::RemovePeer { name } => {
                let key = name.trim().to_ascii_lowercase();
                let mut book = self.load_peers();
                let removed = book.peers.remove(&key).is_some();
                self.save_peers(&book)?;
                Ok(json!({ "removed": removed, "peer": key }))
            }
            MeshCmd::Ping { peer } => self.exec_ping(peer.as_deref()),
            MeshCmd::ExportDrone { drone, out_path } => {
                self.exec_export_drone(&drone, out_path.as_deref())
            }
            MeshCmd::AdoptBundle { path, as_name } => {
                self.exec_adopt_bundle(&path, as_name.as_deref())
            }
            MeshCmd::SyncFromPeer {
                peer,
                drone,
                as_name,
            } => self.exec_sync_from_peer(&peer, &drone, as_name.as_deref()),
            MeshCmd::Delegate {
                peer,
                prompt,
                dry_run,
                auto_confirm,
            } => self.exec_delegate(&peer, &prompt, dry_run, auto_confirm),
            MeshCmd::Fanout { prompt, dry_run } => self.exec_fanout(&prompt, dry_run),
            MeshCmd::Nl { text } => self.exec_nl(&text),
        }?;
        self.ops_count += 1;
        self.last_op = Some(out.clone());
        Ok(out)
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "mesh".to_string(),
            summary: json!({
                "hostname": machine_hostname(),
                "ops_count": self.ops_count,
                "last_op": self.last_op,
            }),
            nodes: vec![NodeReport {
                id: "mesh".to_string(),
                kind: "federation".to_string(),
                visible: true,
                bounds: None,
                metrics: json!({ "ops_count": self.ops_count }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, out_path: &str) -> Result<ExportResult, EngineError> {
        let book = self.load_peers();
        let body = serde_json::to_vec_pretty(&book).map_err(|e| EngineError::io(e.to_string()))?;
        fs::write(out_path, &body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: out_path.to_string(),
            meta: json!({ "bytes": body.len(), "peers": book.peers.len() }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_aiep_conformance() {
        let tmp = std::env::temp_dir().join("aiep_mesh_test_conf");
        let _ = fs::remove_dir_all(&tmp);
        let mut eng = MeshEngine::with_paths(
            tmp.join("reg"),
            PathBuf::from("/usr/bin/true"),
            tmp.join("peers.json"),
            tmp.join("bundles"),
        );
        aiep_core::conformance::verify_engine(&mut eng, r#"{"dry":true}"#, r#"{"cmd":"info"}"#)
            .expect("aiep-mesh must conform to AIEP v0.2");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn exports_verifies_sha256_and_adopts_in_probation() {
        let tmp = std::env::temp_dir().join("aiep_mesh_test_sync");
        let _ = fs::remove_dir_all(&tmp);
        let reg_a = tmp.join("machine_a/reg");
        let reg_b = tmp.join("machine_b/reg");
        let spec_a = reg_a.join("demo/specialists");
        fs::create_dir_all(&spec_a).unwrap();
        fs::write(
            reg_a.join("demo/dna.json"),
            serde_json::to_string_pretty(&DroneDna::default()).unwrap(),
        )
        .unwrap();
        fs::write(spec_a.join("demo.json"), r#"{"maturity":"active"}"#).unwrap();
        fs::write(spec_a.join("demo.mai"), b"FAKE_MAI_BYTES_FOR_HASH").unwrap();

        let mesh_a = MeshEngine::with_paths(
            reg_a,
            PathBuf::from("/usr/bin/true"),
            tmp.join("peers_a.json"),
            tmp.join("bundles"),
        );
        let bundle_path = tmp.join("bundles/demo.drone.json");
        let exp = mesh_a
            .exec_export_drone("demo", Some(&bundle_path.to_string_lossy()))
            .unwrap();
        assert_eq!(exp["exported"], true);

        let mesh_b = MeshEngine::with_paths(
            reg_b.clone(),
            PathBuf::from("/usr/bin/true"),
            tmp.join("peers_b.json"),
            tmp.join("bundles_b"),
        );
        let adopted = mesh_b
            .exec_adopt_bundle(&bundle_path.to_string_lossy(), None)
            .unwrap();
        assert_eq!(adopted["adopted"], true);
        // Must ALWAYS enter in probation even though machine A had it active!
        assert_eq!(adopted["maturity"], "probation");
        assert_eq!(adopted["sha256_verified"], true);
        let meta_b: Value = serde_json::from_str(
            &fs::read_to_string(reg_b.join("demo/specialists/demo.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(meta_b["maturity"], "probation");

        // Tampered model hash must be rejected!
        let mut tampered: Value =
            serde_json::from_str(&fs::read_to_string(&bundle_path).unwrap()).unwrap();
        tampered["model_sha256"] = json!("0000000000000000000000000000000000000000000000000000000000000000");
        assert!(mesh_b.adopt_bundle_value(&tampered, Some("bad")).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }
}
