//! Minimal JSON-RPC 2.0 MCP stdio server exposing `swarm-host` to any MCP client.

use std::io::{self, BufRead, Write};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::audit;
use crate::host::{ExecOptions, SwarmHost};
use crate::router::RouteStep;

#[derive(Deserialize)]
struct RpcRequest {
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

pub fn run_mcp(host: &mut SwarmHost) -> Result<(), String> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    run_mcp_io(host, stdin.lock(), &mut stdout)
}

pub fn run_mcp_io<R: BufRead, W: Write>(
    host: &mut SwarmHost,
    reader: R,
    writer: &mut W,
) -> Result<(), String> {
    for line in reader.lines() {
        let line = line.map_err(|e| format!("mcp stdin error: {e}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: RpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                });
                write_json(writer, &err)?;
                continue;
            }
        };

        // Notifications have no `id` and expect no reply.
        let Some(id) = req.id else { continue };

        let resp = match req.method.as_str() {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "aiep-swarm",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = req.params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match dispatch_tool(host, name, args) {
                    Ok(payload) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&payload).unwrap_or_default() }]
                        }
                    }),
                    Err(msg) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": true,
                            "content": [{ "type": "text", "text": msg }]
                        }
                    }),
                }
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("unknown method: {other}") }
            }),
        };

        write_json(writer, &resp)?;
    }
    Ok(())
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "swarm_list",
            "description": "List all configured AIEP engines, domains, models, and policy tiers.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "swarm_run",
            "description": "Route and execute a natural-language prompt (or `@engine <task>`) via the local micro-AI swarm.",
            "inputSchema": {
                "type": "object",
                "required": ["prompt"],
                "properties": {
                    "prompt": { "type": "string" },
                    "dry_run": { "type": "boolean", "default": false },
                    "auto_confirm": { "type": "boolean", "default": false }
                }
            }
        },
        {
            "name": "swarm_chain",
            "description": "Execute an explicit ordered array of `{target, task, save_as?}` steps sharing a blackboard.",
            "inputSchema": {
                "type": "object",
                "required": ["steps"],
                "properties": {
                    "steps": { "type": "array" },
                    "dry_run": { "type": "boolean", "default": false },
                    "auto_confirm": { "type": "boolean", "default": false }
                }
            }
        },
        {
            "name": "swarm_stats",
            "description": "Return audit-log run counts, latency percentiles, and registered model disk usage.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn dispatch_tool(host: &mut SwarmHost, name: &str, args: Value) -> Result<Value, String> {
    match name {
        "swarm_list" => {
            let engines: Vec<Value> = host
                .config()
                .engines
                .iter()
                .map(|e| {
                    json!({
                        "name": e.name,
                        "domain": e.domain,
                        "description": e.description,
                        "enabled": e.enabled,
                        "has_model": e.model.is_some(),
                        "max_auto_tier": e.policy.max_auto_tier,
                    })
                })
                .collect();
            Ok(json!({ "engines": engines }))
        }
        "swarm_run" => {
            let prompt = args
                .get("prompt")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing required `prompt` string".to_string())?;
            let opts = ExecOptions {
                dry_run: args.get("dry_run").and_then(Value::as_bool).unwrap_or(false),
                auto_confirm: args.get("auto_confirm").and_then(Value::as_bool).unwrap_or(false),
            };
            let report = host.execute(prompt, &opts);
            serde_json::to_value(report).map_err(|e| e.to_string())
        }
        "swarm_chain" => {
            let steps_val = args
                .get("steps")
                .cloned()
                .ok_or_else(|| "missing required `steps` array".to_string())?;
            let steps: Vec<RouteStep> =
                serde_json::from_value(steps_val).map_err(|e| format!("invalid steps: {e}"))?;
            let opts = ExecOptions {
                dry_run: args.get("dry_run").and_then(Value::as_bool).unwrap_or(false),
                auto_confirm: args.get("auto_confirm").and_then(Value::as_bool).unwrap_or(false),
            };
            let report = host.execute_plan(steps, &opts);
            serde_json::to_value(report).map_err(|e| e.to_string())
        }
        "swarm_stats" => {
            let stats = audit::summarize(host.config());
            serde_json::to_value(stats).map_err(|e| e.to_string())
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

fn write_json<W: Write>(writer: &mut W, val: &Value) -> Result<(), String> {
    let encoded = serde_json::to_string(val).map_err(|e| e.to_string())?;
    writeln!(writer, "{encoded}")
        .and_then(|_| writer.flush())
        .map_err(|e| format!("mcp stdout error: {e}"))
}
