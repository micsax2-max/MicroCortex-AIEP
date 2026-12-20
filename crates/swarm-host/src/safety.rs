use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::{RiskTier, SafetySpec, SwarmConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MaturityTier {
    /// Brand-new / untrusted specialist: read-only dry-run observation only.
    Shadow,
    /// Clamped to `ReadOnly` auto-execution; all writes require confirmation.
    Probation,
    /// Full configured policy.
    #[default]
    Active,
}

impl std::fmt::Display for MaturityTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MaturityTier::Shadow => write!(f, "shadow"),
            MaturityTier::Probation => write!(f, "probation"),
            MaturityTier::Active => write!(f, "active"),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EngineHealth {
    pub maturity: MaturityTier,
    pub consecutive_ok: usize,
    pub total_ok: usize,
    pub total_errors: usize,
    #[serde(default)]
    pub recent_error_ms: Vec<u64>,
    #[serde(default)]
    pub needs_rework: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_alarm: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ColonyState {
    #[serde(default)]
    pub engines: BTreeMap<String, EngineHealth>,
}

impl ColonyState {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create state dir {}: {e}", parent.display()))?;
            }
        }
        let encoded = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, encoded)
            .map_err(|e| format!("failed to write colony state {}: {e}", path.display()))
    }

    pub fn entry_for(&mut self, name: &str, default_maturity: MaturityTier) -> &mut EngineHealth {
        self.engines
            .entry(name.to_string())
            .or_insert_with(|| EngineHealth {
                maturity: default_maturity,
                ..Default::default()
            })
    }

    /// Record a successful execution; promotes `Shadow -> Probation -> Active` after `promote_after_ok`.
    pub fn record_ok(
        &mut self,
        name: &str,
        default_maturity: MaturityTier,
        promote_after_ok: usize,
    ) -> Option<String> {
        let h = self.entry_for(name, default_maturity);
        h.total_ok += 1;
        h.consecutive_ok += 1;
        if promote_after_ok > 0 && h.consecutive_ok >= promote_after_ok {
            match h.maturity {
                MaturityTier::Shadow => {
                    h.maturity = MaturityTier::Probation;
                    h.consecutive_ok = 0;
                    return Some(format!("promoted '{name}' from shadow -> probation"));
                }
                MaturityTier::Probation => {
                    h.maturity = MaturityTier::Active;
                    h.consecutive_ok = 0;
                    h.needs_rework = false;
                    return Some(format!("promoted '{name}' from probation -> active"));
                }
                MaturityTier::Active => {}
            }
        }
        None
    }

    /// Record an error/denial; fires an alarm pheromone and auto-demotes to `Probation` if
    /// errors within `window_secs` reach `threshold`.
    pub fn record_error(
        &mut self,
        name: &str,
        default_maturity: MaturityTier,
        reason: &str,
        spec: &SafetySpec,
    ) -> Option<String> {
        let now = now_ms();
        let window_ms = spec.alarm_window_secs.saturating_mul(1000);
        let h = self.entry_for(name, default_maturity);
        h.total_errors += 1;
        h.consecutive_ok = 0;
        h.recent_error_ms.push(now);
        h.recent_error_ms
            .retain(|&ts| now.saturating_sub(ts) <= window_ms);

        if spec.alarm_error_threshold > 0 && h.recent_error_ms.len() >= spec.alarm_error_threshold {
            let alarm = format!(
                "ALARM: '{}' hit {} errors in {}s (last: {reason}); demoted to probation (needs rework)",
                name,
                h.recent_error_ms.len(),
                spec.alarm_window_secs
            );
            if h.maturity == MaturityTier::Active {
                h.maturity = MaturityTier::Probation;
            }
            h.needs_rework = true;
            h.last_alarm = Some(alarm.clone());
            return Some(alarm);
        }
        None
    }
}

/// Clamp an engine's effective `max_auto_tier` according to its maturity.
pub fn effective_max_auto_tier(configured: RiskTier, maturity: MaturityTier) -> RiskTier {
    match maturity {
        MaturityTier::Active => configured,
        MaturityTier::Probation | MaturityTier::Shadow => RiskTier::ReadOnly.min(configured),
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PinRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_sha256: Option<String>,
}

/// Nestmate identity lockfile (`swarm.lock.json`) storing trusted SHA-256 digests.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PinLockfile {
    pub version: String,
    #[serde(default)]
    pub router_sha256: Option<String>,
    #[serde(default)]
    pub engines: BTreeMap<String, PinRecord>,
}

impl PinLockfile {
    pub fn load(path: &Path) -> Option<Self> {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let encoded = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, encoded)
            .map_err(|e| format!("failed to write lockfile {}: {e}", path.display()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PinStatus {
    Ok,
    Unpinned,
    Tampered { expected: String, actual: String },
    Missing { message: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct VerifyEntry {
    pub name: String,
    pub model_status: PinStatus,
    pub binary_status: PinStatus,
}

/// Compute SHA-256 pins for all enabled engines and the router model.
pub fn generate_lockfile(config: &SwarmConfig) -> Result<PinLockfile, String> {
    let mut lock = PinLockfile {
        version: "0.1".to_string(),
        router_sha256: None,
        engines: BTreeMap::new(),
    };
    if let Some(rm) = &config.router.model {
        if rm.is_file() {
            lock.router_sha256 = Some(sha256_file(rm)?);
        }
    }
    for eng in config.engines.iter().filter(|e| e.enabled) {
        let model_sha256 = match &eng.model {
            Some(p) if p.is_file() => Some(sha256_file(p)?),
            _ => None,
        };
        let binary_sha256 = if eng.command.is_file() {
            Some(sha256_file(&eng.command)?)
        } else {
            None
        };
        lock.engines.insert(
            eng.name.clone(),
            PinRecord {
                model_sha256,
                binary_sha256,
            },
        );
    }
    Ok(lock)
}

/// Verify all enabled engines against inline `sha256` fields and an optional `PinLockfile`.
pub fn verify_pins(config: &SwarmConfig, lock: Option<&PinLockfile>) -> Vec<VerifyEntry> {
    let mut out = Vec::new();
    for eng in config.engines.iter().filter(|e| e.enabled) {
        let lock_rec = lock.and_then(|l| l.engines.get(&eng.name));
        let expected_model = eng
            .model_sha256
            .as_deref()
            .or_else(|| lock_rec.and_then(|r| r.model_sha256.as_deref()));
        let expected_bin = eng
            .binary_sha256
            .as_deref()
            .or_else(|| lock_rec.and_then(|r| r.binary_sha256.as_deref()));

        let model_status = match (&eng.model, expected_model) {
            (None, _) => PinStatus::Ok,
            (Some(_), None) => PinStatus::Unpinned,
            (Some(p), Some(exp)) => check_file_hash(p, exp),
        };
        let binary_status = match expected_bin {
            None => PinStatus::Unpinned,
            Some(exp) => check_file_hash(&eng.command, exp),
        };
        out.push(VerifyEntry {
            name: eng.name.clone(),
            model_status,
            binary_status,
        });
    }
    out
}

pub fn check_file_hash(path: &Path, expected_hex: &str) -> PinStatus {
    match sha256_file(path) {
        Ok(actual) if actual.eq_ignore_ascii_case(expected_hex.trim()) => PinStatus::Ok,
        Ok(actual) => PinStatus::Tampered {
            expected: expected_hex.trim().to_lowercase(),
            actual,
        },
        Err(message) => PinStatus::Missing { message },
    }
}

/// Move a suspect or malfunctioning `.mai` model into `quarantine_dir` with a reason sidecar.
pub fn quarantine_model(
    config: &SwarmConfig,
    engine_name: &str,
    reason: &str,
) -> Result<PathBuf, String> {
    let eng = config
        .find_engine(engine_name)
        .ok_or_else(|| format!("unknown engine '{engine_name}'"))?;
    let model_path = eng
        .model
        .as_ref()
        .ok_or_else(|| format!("engine '{engine_name}' has no model configured"))?;
    if !model_path.is_file() {
        return Err(format!("model file not found: {}", model_path.display()));
    }

    let q_dir = config
        .safety
        .quarantine_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from("./quarantine"));
    fs::create_dir_all(&q_dir)
        .map_err(|e| format!("failed to create quarantine dir {}: {e}", q_dir.display()))?;

    let ts = now_ms();
    let safe_name = engine_name.replace('/', "_");
    let dst = q_dir.join(format!("{safe_name}.{ts}.mai"));
    let hash = sha256_file(model_path).unwrap_or_else(|_| "unknown".to_string());

    fs::rename(model_path, &dst).or_else(|_| {
        fs::copy(model_path, &dst)
            .and_then(|_| fs::remove_file(model_path))
    })
    .map_err(|e| format!("failed to move {} to {}: {e}", model_path.display(), dst.display()))?;

    let sidecar = dst.with_extension("reason.json");
    let meta = serde_json::json!({
        "engine": engine_name,
        "original_path": model_path,
        "quarantined_path": dst,
        "sha256": hash,
        "ts_ms": ts,
        "reason": reason,
    });
    let _ = fs::write(&sidecar, serde_json::to_string_pretty(&meta).unwrap_or_default());
    Ok(dst)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------- Pure-Rust FIPS 180-4 SHA-256 (zero external crates) ----------------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len += data.len() as u64;
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            let pad = [0u8; 64];
            let rem = 64 - self.buf_len;
            self.update(&pad[..rem]);
        }
        let zeros = 56 - self.buf_len;
        if zeros > 0 {
            let pad = [0u8; 56];
            self.update(&pad[..zeros]);
        }
        self.update(&bit_len.to_be_bytes());
        let mut out = String::with_capacity(64);
        for w in self.state {
            out.push_str(&format!("{w:08x}"));
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        let delta = [a, b, c, d, e, f, g, h];
        for i in 0..8 {
            self.state[i] = self.state[i].wrapping_add(delta[i]);
        }
    }
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize_hex()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|e| format!("failed to open {} for sha256: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16_384];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn maturity_promotion_and_alarm_demotion() {
        let spec = SafetySpec {
            promote_after_ok: 2,
            alarm_error_threshold: 2,
            alarm_window_secs: 60,
            ..Default::default()
        };
        let mut state = ColonyState::default();

        // Shadow -> Probation after 2 ok runs
        assert!(state.record_ok("new_ai", MaturityTier::Shadow, 2).is_none());
        assert!(state.record_ok("new_ai", MaturityTier::Shadow, 2).is_some());
        assert_eq!(state.engines["new_ai"].maturity, MaturityTier::Probation);

        // Probation -> Active after 2 more ok runs
        assert!(state.record_ok("new_ai", MaturityTier::Shadow, 2).is_none());
        assert!(state.record_ok("new_ai", MaturityTier::Shadow, 2).is_some());
        assert_eq!(state.engines["new_ai"].maturity, MaturityTier::Active);

        // 2 errors within window -> alarm + demoted back to Probation + needs_rework
        assert!(state.record_error("new_ai", MaturityTier::Active, "bad json", &spec).is_none());
        let alarm = state.record_error("new_ai", MaturityTier::Active, "bad json", &spec);
        assert!(alarm.is_some());
        assert_eq!(state.engines["new_ai"].maturity, MaturityTier::Probation);
        assert!(state.engines["new_ai"].needs_rework);
    }
}
