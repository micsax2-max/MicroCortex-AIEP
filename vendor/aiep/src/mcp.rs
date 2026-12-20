//! Standard JSON-RPC 2.0 Model Context Protocol (MCP) stdio server for any `AiEngine`.

use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

use crate::{AiEngine, EngineError, InspectRequest, RenderOptions};

/// Run the standard AIEP MCP server over stdin/stdout.
pub fn run_mcp<E: AiEngine>(engine: &mut E) -> Result<(), EngineError> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    run_mcp_io(engine, stdin.lock(), &mut stdout)
}

/// Testable MCP server loop over arbitrary `BufRead` / `Write` streams.
pub fn run_mcp_io<E: AiEngine, R: BufRead, W: Write>(
    engine: &mut E,
    reader: R,
    writer: &mut W,
) -> Result<(), EngineError> {
    let info = engine.info();
    for line in reader.lines() {
        let line = line.map_err(|e| EngineError::io(format!("stdin error: {e}")))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                });
                writeln!(writer, "{err}").ok();
                writer.flush().ok();
                continue;
            }
        };

        let Some(id) = req.get("id").cloned() else {
            // JSON-RPC notification: no response expected.
            continue;
        };
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(json!({}));

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": info.name, "version": info.version }
                }
            }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions(&info.domain) }
            }),
            "tools/call" => {
                let tool_name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                match dispatch_tool(engine, tool_name, args) {
                    Ok(text) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "content": [{ "type": "text", "text": text }] }
                    }),
                    Err(err) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": true,
                            "content": [{ "type": "text", "text": serde_json::to_string(&err).unwrap_or(err.message) }]
                        }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not found: {method}") }
            }),
        };

        writeln!(writer, "{response}").map_err(|e| EngineError::io(format!("stdout error: {e}")))?;
        writer.flush().map_err(|e| EngineError::io(format!("flush error: {e}")))?;
    }
    Ok(())
}

fn tool_definitions(domain: &str) -> Value {
    json!([
        {
            "name": "engine_info",
            "description": format!("Return AIEP metadata for this {domain} engine (name, version, domain, output formats)."),
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_schema",
            "description": format!("Return the compact, token-budgeted AIEP schema for this {domain} engine."),
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "render_scene",
            "description": format!("Build a complete {domain} artifact in one shot from a declarative Scene JSON."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scene": { "type": "object", "description": "Declarative Scene JSON (see get_schema)." },
                    "output": { "type": "string", "description": "Optional output file path." },
                    "width": { "type": "integer", "description": "Optional width override." },
                    "height": { "type": "integer", "description": "Optional height override." }
                },
                "required": ["scene"]
            }
        },
        {
            "name": "exec_command",
            "description": "Execute any incremental session command (add/update nodes, apply ops, undo/redo, inspect, export).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": { "type": "object" }
                },
                "required": ["command"]
            }
        },
        {
            "name": "inspect",
            "description": "Return standardized quantitative inspection (summary, per-node bounds/metrics, warnings, optional preview).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "preview_path": { "type": "string" },
                    "preview_max_dim": { "type": "integer" }
                }
            }
        },
        {
            "name": "export",
            "description": "Export the current artifact to disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" }
                },
                "required": ["path"]
            }
        }
    ])
}

fn dispatch_tool<E: AiEngine>(engine: &mut E, name: &str, args: Value) -> Result<String, EngineError> {
    match name {
        "engine_info" => Ok(serde_json::to_string_pretty(&engine.info()).unwrap()),
        "get_schema" => Ok(engine.schema().to_string()),
        "render_scene" => {
            let scene_val = args
                .get("scene")
                .cloned()
                .ok_or_else(|| EngineError::invalid("missing 'scene' argument"))?;
            let scene: E::Scene = serde_json::from_value(scene_val)
                .map_err(|e| EngineError::parse(format!("invalid scene: {e}")))?;
            let opts = RenderOptions {
                output: args.get("output").and_then(|v| v.as_str()).map(|s| s.to_string()),
                width: args.get("width").and_then(|v| v.as_u64()).map(|v| v as usize),
                height: args.get("height").and_then(|v| v.as_u64()).map(|v| v as usize),
            };
            let rep = engine.render_scene(scene, &opts)?;
            Ok(serde_json::to_string_pretty(&rep).unwrap())
        }
        "exec_command" => {
            let cmd_val = args
                .get("command")
                .cloned()
                .ok_or_else(|| EngineError::invalid("missing 'command' argument"))?;
            let cmd: E::Command = serde_json::from_value(cmd_val)
                .map_err(|e| EngineError::parse(format!("invalid command: {e}")))?;
            let val = engine.exec_command(cmd)?;
            Ok(serde_json::to_string_pretty(&val).unwrap())
        }
        "inspect" => {
            let req = InspectRequest {
                preview_path: args.get("preview_path").and_then(|v| v.as_str()).map(|s| s.to_string()),
                preview_max_dim: args.get("preview_max_dim").and_then(|v| v.as_u64()).map(|v| v as usize),
            };
            let rep = engine.inspect(&req)?;
            Ok(serde_json::to_string_pretty(&rep).unwrap())
        }
        "export" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| EngineError::invalid("missing 'path' argument"))?;
            let res = engine.export(path)?;
            Ok(serde_json::to_string_pretty(&res).unwrap())
        }
        other => Err(EngineError::not_found(format!("unknown MCP tool '{other}'"))),
    }
}
