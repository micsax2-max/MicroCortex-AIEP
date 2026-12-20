//! # AIEP Core (`aiep-core`)
//!
//! Shared Rust SDK for the **AI Engine Protocol (AIEP v0.1)** — a universal,
//! domain-agnostic standard for non-human, declarative AI-native creative engines.
//!
//! Implement [`AiEngine`] once for any engine (image, audio, video, document layout,
//! 3D/CAD, UI) and automatically get:
//! - Standard CLI (`info`, `schema`, `render`, `pipe`, `mcp`) via [`cli::run_cli`]
//! - Persistent NDJSON session pipe via [`pipe::run_pipe`]
//! - Standard JSON-RPC 2.0 MCP stdio server via [`mcp::run_mcp`]
//! - Automated AIEP v0.1 conformance verification via [`conformance::verify_engine`]

pub mod cli;
pub mod conformance;
pub mod events;
pub mod mcp;
pub mod pipe;

use std::collections::BTreeMap;
use std::fmt;
use std::io::Write;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const AIEP_VERSION: &str = "0.2";
pub const AIEP_COMPAT_VERSIONS: &[&str] = &["0.1", "0.2"];

/// Optional AIEP v0.2 capability metadata advertised by an engine in `EngineInfo`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineCapabilities {
    #[serde(default)]
    pub events: bool,
    #[serde(default)]
    pub undo: bool,
    #[serde(default)]
    pub dry_run: bool,
    /// Optional default risk tiers per command (`"read_only"`, `"write"`, `"destructive"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub command_tiers: BTreeMap<String, String>,
}

impl EngineCapabilities {
    pub fn is_empty(&self) -> bool {
        !self.events && !self.undo && !self.dry_run && self.command_tiers.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EngineInfo {
    pub name: String,
    pub version: String,
    /// Domain identifier, e.g. "image", "audio", "video", "layout", "3d", "ui".
    pub domain: String,
    pub description: String,
    pub aiep_version: String,
    /// Supported output formats, e.g. ["png", "jpg", "webp"] or ["wav", "flac"].
    #[serde(default)]
    pub output_formats: Vec<String>,
    /// Optional AIEP v0.2 capability metadata.
    #[serde(default, skip_serializing_if = "EngineCapabilities::is_empty")]
    pub capabilities: EngineCapabilities,
}

impl EngineInfo {
    pub fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        domain: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            domain: domain.into(),
            description: description.into(),
            aiep_version: AIEP_VERSION.to_string(),
            output_formats: Vec::new(),
            capabilities: EngineCapabilities::default(),
        }
    }

    pub fn with_formats(mut self, formats: &[&str]) -> Self {
        self.output_formats = formats.iter().map(|s| (*s).to_string()).collect();
        self
    }

    pub fn with_capabilities(mut self, capabilities: EngineCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    ParseError,
    InvalidInput,
    NotFound,
    IoError,
    RenderError,
    Unsupported,
    Internal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EngineError {
    pub code: ErrorCode,
    pub message: String,
}

impl EngineError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub fn parse(msg: impl Into<String>) -> Self { Self::new(ErrorCode::ParseError, msg) }
    pub fn invalid(msg: impl Into<String>) -> Self { Self::new(ErrorCode::InvalidInput, msg) }
    pub fn not_found(msg: impl Into<String>) -> Self { Self::new(ErrorCode::NotFound, msg) }
    pub fn io(msg: impl Into<String>) -> Self { Self::new(ErrorCode::IoError, msg) }
    pub fn render(msg: impl Into<String>) -> Self { Self::new(ErrorCode::RenderError, msg) }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{:?}] {}", self.code, self.message)
    }
}

impl std::error::Error for EngineError {}

impl From<String> for EngineError {
    fn from(s: String) -> Self {
        Self::render(s)
    }
}

impl From<&str> for EngineError {
    fn from(s: &str) -> Self {
        Self::render(s)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RenderOptions {
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub width: Option<usize>,
    #[serde(default)]
    pub height: Option<usize>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InspectRequest {
    #[serde(default)]
    pub preview_path: Option<String>,
    #[serde(default)]
    pub preview_max_dim: Option<usize>,
}

/// Standardized per-node inspection record (layer, track, clip, page, mesh, widget).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NodeReport {
    pub id: String,
    pub kind: String,
    pub visible: bool,
    /// Optional domain bounds (e.g. `[x0, y0, x1, y1]` for 2D, `[start_s, end_s]` for timeline).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Vec<f64>>,
    /// Arbitrary domain-specific metrics (e.g. `coverage_pct`, `opacity`, `peak_db`).
    #[serde(default)]
    pub metrics: Value,
}

/// Standardized quantitative inspection envelope returned by every AIEP engine.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InspectEnvelope {
    pub domain: String,
    /// Domain-wide summary (e.g. width, height, mean_luminance, duration_s, lufs).
    pub summary: Value,
    #[serde(default)]
    pub nodes: Vec<NodeReport>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_path: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportResult {
    pub path: String,
    #[serde(default)]
    pub meta: Value,
}

/// The single trait any creative/technical engine implements to conform to AIEP v0.1.
pub trait AiEngine {
    type Scene: DeserializeOwned;
    type Command: DeserializeOwned;

    /// Metadata identifying the engine and its domain.
    fn info(&self) -> EngineInfo;

    /// Compact, token-efficient self-description (`<= 4000` bytes recommended).
    fn schema(&self) -> &'static str;

    /// Single-shot declarative build from a full `Scene`.
    fn render_scene(
        &mut self,
        scene: Self::Scene,
        opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError>;

    /// Execute an incremental session command (used by both `pipe` and `mcp`).
    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError>;

    /// Quantitative self-verification of the current engine state.
    fn inspect(&self, req: &InspectRequest) -> Result<InspectEnvelope, EngineError>;

    /// Export the current artifact to disk.
    fn export(&self, path: &str) -> Result<ExportResult, EngineError>;

    /// Optional AIEP v0.2: stream reactive NDJSON `EventEnvelope`s to `writer` (`<bin> events`).
    fn stream_events(&mut self, _writer: &mut dyn Write) -> Result<(), EngineError> {
        Err(EngineError::new(
            ErrorCode::Unsupported,
            "this engine does not support reactive event streaming",
        ))
    }
}

pub use cli::run_cli;
pub use events::{emit_event, EventEnvelope};
