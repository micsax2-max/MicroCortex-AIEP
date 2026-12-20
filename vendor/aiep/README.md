# AIEP — AI Engine Protocol

> **A universal, domain-agnostic protocol and Rust SDK for AI-native, zero-GUI creative & technical engines.**

Human software is organized around menus, ribbons, drop-downs, sliders, and pointer gestures. Those abstractions exist for human eyes and hands — for AI agents, they are pure friction.

**AIEP (AI Engine Protocol)** defines a tiny, consistent contract so *any* engine — **image, audio, video, document layout, 3D/CAD, UI, or data visualization** — can be operated natively by AI agents with minimal tokens, zero GUI overhead, and deterministic quantitative self-verification.

---

## Why AIEP?

| Human-GUI Automation | AIEP-Native Engine |
|---|---|
| Dozens of screenshot → click menu → drag → dialog cycles | **1 declarative JSON call** builds an entire multi-layer/multi-track artifact |
| Fragile pixel coordinates & modal UI state | **Named addressing** (`"sky"`, `"bass"`, `"title"`) + **normalized units** (`0.0..1.0`) |
| Huge prompt overhead to explain toolbars | **Token-budgeted `schema`** (`<= 600` tokens) learned in one read |
| Guessing whether output looks right | **Quantitative `inspect`** envelope (bounds, coverage, metrics, warnings, preview) |
| Custom glue per app | **One trait (`AiEngine`)** → instant CLI, NDJSON pipe, MCP server, and conformance tests |

---

## The 5 Universal Modes

Every AIEP-conforming binary exposes the exact same interface:

```bash
<engine> info                         # Engine metadata JSON (name, domain, aiep_version)
<engine> schema                       # Compact token-budgeted spec (~450 tokens)
<engine> render scene.json -o out.png # Single-shot declarative build (`-` reads stdin)
<engine> pipe                         # Persistent NDJSON session (0ms startup per op)
<engine> mcp                          # Standard JSON-RPC 2.0 MCP stdio server
```

See the full formal specification in [`SPEC.md`](./SPEC.md).

---

## Quick Start (Rust SDK)

Add `aiep-core` to your `Cargo.toml`, implement the single `AiEngine` trait, and call `aiep_core::run_cli(engine)`:

```rust
use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope,
    InspectRequest, NodeReport, RenderOptions,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct MyScene { width: usize, height: usize }

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum MyCommand { Ping }

struct MyEngine { width: usize, height: usize }

impl AiEngine for MyEngine {
    type Scene = MyScene;
    type Command = MyCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new("my-engine", "0.1.0", "image", "Example AIEP engine")
            .with_formats(&["png"])
    }

    fn schema(&self) -> &'static str {
        "# My Engine (AIEP v0.1)\nScene: { width, height }\nCommands: { cmd: \"ping\" }\n"
    }

    fn render_scene(&mut self, scene: MyScene, _opts: &RenderOptions) -> Result<InspectEnvelope, EngineError> {
        self.width = scene.width;
        self.height = scene.height;
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: MyCommand) -> Result<Value, EngineError> {
        match cmd {
            MyCommand::Ping => Ok(json!({ "pong": true })),
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "image".into(),
            summary: json!({ "width": self.width, "height": self.height }),
            nodes: vec![NodeReport {
                id: "canvas".into(),
                kind: "layer".into(),
                visible: true,
                bounds: Some(vec![0.0, 0.0, self.width as f64, self.height as f64]),
                metrics: json!({ "coverage_pct": 100.0 }),
            }],
            warnings: vec![],
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        Ok(ExportResult { path: path.into(), meta: json!({}) })
    }
}

fn main() {
    aiep_core::run_cli(MyEngine { width: 1024, height: 1024 });
}
```

Try the included runnable example right now:

```bash
cargo run --example minimal_engine -- info
cargo run --example minimal_engine -- schema
printf '{"cmd":"ping"}\n' | cargo run --example minimal_engine -- pipe
```

---

## Plugging Any AIEP Engine Into an AI Agent (MCP)

Every AIEP engine ships with a zero-config JSON-RPC 2.0 MCP stdio server (`<engine> mcp`) exposing `engine_info`, `get_schema`, `render_scene`, `exec_command`, `inspect`, and `export`:

```json
{
  "mcpServers": {
    "photocraft-ai": {
      "command": "/path/to/pcai",
      "args": ["mcp"]
    }
  }
}
```

---

## Automated Conformance Verification

Any engine can prove AIEP v0.1 compliance in one line inside `cargo test`:

```rust
aiep_core::conformance::verify_engine(&mut engine, sample_scene_json, sample_command_json)
    .expect("must conform to AIEP v0.1");
```

The conformance suite verifies:
1. Valid `EngineInfo` with `aiep_version: "0.1"`
2. Non-empty, token-budgeted `schema()`
3. Single-shot `render_scene()` returning a matching-domain `InspectEnvelope`
4. Direct `inspect()` with structured summary
5. NDJSON `pipe` handling valid commands and returning `parse_error` on malformed JSON
6. MCP stdio `initialize`, `tools/list`, and `tools/call(get_schema)`

---

## Reference Implementations

- **PhotoCraft AI (`pcai`)** — Domain: `image` (26 blend modes, 20 filters, 18+ color/tone adjustments, 5 layer styles, 10 procedural brushes, SVG paths, multi-stop gradients, native text).

---

## Contributing & License

Contributions, domain proposals (audio, video, layout, 3D, UI), and new reference implementations are very welcome — see [`CONTRIBUTING.md`](./CONTRIBUTING.md).

Dual-licensed under **MIT** ([`LICENSE-MIT`](./LICENSE-MIT)) or **Apache-2.0** ([`LICENSE-APACHE`](./LICENSE-APACHE)), at your option.
