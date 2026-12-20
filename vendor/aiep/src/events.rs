//! AIEP v0.2 optional NDJSON event streaming helpers (`<bin> events`).

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::EngineError;

/// Standardized reactive event envelope emitted as 1 NDJSON line per event on stdout.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventEnvelope {
    /// Dot-namespaced event type, e.g. `"fs.created"`, `"sys.battery_low"`.
    pub event: String,
    /// Engine or subsystem name that produced the event.
    pub source: String,
    /// Unix timestamp in milliseconds.
    pub ts_ms: u64,
    /// Event-specific structured payload.
    #[serde(default)]
    pub data: Value,
}

impl EventEnvelope {
    pub fn now(event: impl Into<String>, source: impl Into<String>, data: Value) -> Self {
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self {
            event: event.into(),
            source: source.into(),
            ts_ms,
            data,
        }
    }
}

/// Write a single `EventEnvelope` as compact NDJSON and flush immediately.
pub fn emit_event<W: Write + ?Sized>(writer: &mut W, ev: &EventEnvelope) -> Result<(), EngineError> {
    let encoded = serde_json::to_string(ev)
        .map_err(|e| EngineError::render(format!("failed to serialize event: {e}")))?;
    writeln!(writer, "{encoded}")
        .and_then(|_| writer.flush())
        .map_err(|e| EngineError::io(format!("failed to write event stream: {e}")))
}
