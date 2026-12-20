//! Automated AIEP v0.1 conformance test suite.
//!
//! Any engine implementing [`AiEngine`] can call [`verify_engine`] inside a unit test
//! to prove it conforms to the AI Engine Protocol standard.

use std::io::Cursor;

use serde_json::Value;

use crate::{AIEP_COMPAT_VERSIONS, AiEngine, InspectRequest, RenderOptions, mcp, pipe};

/// Verify that `engine` conforms to all AIEP v0.1 requirements:
/// 1. Valid `EngineInfo` with protocol version `0.1`
/// 2. Non-empty, token-budgeted `schema()` (<= 6000 bytes hard limit)
/// 3. Single-shot `render_scene()` produces a valid `InspectEnvelope`
/// 4. `inspect()` returns matching domain and non-null summary
/// 5. `pipe` handles valid commands AND returns structured `parse_error` on malformed JSON
/// 6. `mcp` responds cleanly to `initialize`, `tools/list`, and `tools/call(get_schema)`
pub fn verify_engine<E: AiEngine>(
    engine: &mut E,
    sample_scene_json: &str,
    sample_command_json: &str,
) -> Result<(), String> {
    // 1. EngineInfo
    let info = engine.info();
    if info.name.trim().is_empty() || info.domain.trim().is_empty() {
        return Err("EngineInfo must provide non-empty name and domain".to_string());
    }
    if !AIEP_COMPAT_VERSIONS.contains(&info.aiep_version.as_str()) {
        return Err(format!(
            "expected aiep_version in {:?}, got '{}'",
            AIEP_COMPAT_VERSIONS, info.aiep_version
        ));
    }

    // 2. Token-budgeted schema
    let schema = engine.schema();
    if schema.trim().is_empty() {
        return Err("schema() must not be empty".to_string());
    }
    if schema.len() > 6000 {
        return Err(format!("schema() is {} bytes (> 6000 byte AIEP token budget)", schema.len()));
    }

    // 3. Single-shot render_scene
    let scene: E::Scene = serde_json::from_str(sample_scene_json)
        .map_err(|e| format!("sample_scene_json failed to parse: {e}"))?;
    let rep = engine
        .render_scene(scene, &RenderOptions::default())
        .map_err(|e| format!("render_scene failed: {e}"))?;
    if rep.domain != info.domain {
        return Err(format!("inspect.domain '{}' != info.domain '{}'", rep.domain, info.domain));
    }

    // 4. Direct inspect
    let rep2 = engine
        .inspect(&InspectRequest::default())
        .map_err(|e| format!("inspect failed: {e}"))?;
    if rep2.summary.is_null() {
        return Err("inspect.summary must not be null".to_string());
    }

    // 5. Pipe: valid command + malformed JSON handling
    let pipe_in = format!("{sample_command_json}\n{{bad json\n");
    let mut pipe_out = Vec::new();
    pipe::run_pipe_io(engine, Cursor::new(pipe_in.as_bytes()), &mut pipe_out)
        .map_err(|e| format!("pipe failed: {e}"))?;
    let pipe_str = String::from_utf8(pipe_out).map_err(|e| e.to_string())?;
    let pipe_lines: Vec<&str> = pipe_str.lines().collect();
    if pipe_lines.len() != 2 {
        return Err(format!("expected 2 pipe responses, got {}", pipe_lines.len()));
    }
    let r1: Value = serde_json::from_str(pipe_lines[0]).map_err(|e| e.to_string())?;
    let r2: Value = serde_json::from_str(pipe_lines[1]).map_err(|e| e.to_string())?;
    if r1.get("ok") != Some(&Value::Bool(true)) {
        return Err(format!("sample pipe command failed: {r1}"));
    }
    if r2.get("ok") != Some(&Value::Bool(false))
        || r2.pointer("/error/code").and_then(|v| v.as_str()) != Some("parse_error")
    {
        return Err(format!("malformed pipe JSON did not return parse_error: {r2}"));
    }

    // 6. MCP: initialize + tools/list + get_schema
    let mcp_in = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#, "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#, "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_schema","arguments":{}}}"#, "\n"
    );
    let mut mcp_out = Vec::new();
    mcp::run_mcp_io(engine, Cursor::new(mcp_in.as_bytes()), &mut mcp_out)
        .map_err(|e| format!("mcp failed: {e}"))?;
    let mcp_str = String::from_utf8(mcp_out).map_err(|e| e.to_string())?;
    let mcp_lines: Vec<&str> = mcp_str.lines().collect();
    if mcp_lines.len() != 3 {
        return Err(format!("expected 3 MCP responses, got {}", mcp_lines.len()));
    }
    let m2: Value = serde_json::from_str(mcp_lines[1]).map_err(|e| e.to_string())?;
    let tools = m2.pointer("/result/tools").and_then(|v| v.as_array()).ok_or("missing MCP tools")?;
    if tools.len() < 5 {
        return Err(format!("expected >= 5 standard AIEP MCP tools, got {}", tools.len()));
    }

    Ok(())
}
