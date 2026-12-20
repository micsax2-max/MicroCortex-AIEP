# AI Engine Protocol (AIEP) Specification — v0.1

## Purpose

Human creative software is organized around menus, drop-downs, toolbars, modal dialogs, and pointer gestures. **AIEP (AI Engine Protocol)** defines a universal, domain-agnostic interface so *any* engine — image, audio, video, document layout, 3D/CAD, UI, or data visualization — can be operated natively by AI agents with minimal tokens, zero GUI overhead, and deterministic self-verification.

## Core Principles

1. **Declarative First, Imperative When Needed** — Every engine supports building a complete artifact in **one shot** (`render`) from a compact JSON document, *and* supports incremental mutations (`pipe` / `mcp`) for iterative refinement.
2. **Named Addressing** — Layers, tracks, clips, pages, and objects are addressed by human/AI-meaningful names (`"sky"`, `"bass"`, `"title"`), never fragile UI selection state.
3. **Normalized Units** — Engines SHOULD support normalized coordinates (`0.0..1.0` in space or time) alongside native units (`px`, `mm`, `s`, `beats`), enabling resolution- and framerate-independent authoring.
4. **Token-Budgeted Self-Description** — Every engine exposes a compact `schema` (recommended `<= 600` tokens / `<= 4000` bytes) so any LLM can learn the full engine in a single context read.
5. **Quantitative Self-Verification (`inspect`)** — Every engine returns structured, machine-readable metrics (dimensions/duration, per-node bounds/coverage, domain metrics, warnings, and optional lightweight preview path) so an AI can verify its own output without guessing.

## The 5 Universal Modes

Every AIEP-conforming binary exposes the same CLI subcommands:

| Subcommand | Purpose |
|---|---|
| `<bin> info` | Print JSON `EngineInfo` (name, version, domain, `aiep_version: "0.1"`). |
| `<bin> schema` | Print the compact token-budgeted schema reference to stdout. |
| `<bin> render <scene.json\|-> [-o <out>]` | Render a declarative scene in one shot and print JSON `{ ok, elapsed_ms, output, inspect }`. |
| `<bin> pipe` | Persistent NDJSON session: 1 JSON command per line on `stdin` → 1 JSON response per line on `stdout`. |
| `<bin> mcp` | Standard JSON-RPC 2.0 MCP (Model Context Protocol) stdio server exposing `engine_info`, `get_schema`, `render_scene`, `exec_command`, `inspect`, and `export`. |

## Standard Wire Envelopes

### Pipe Response
Success:
```json
{ "ok": true, "result": { ... } }
```
Error:
```json
{ "ok": false, "error": { "code": "invalid_input", "message": "..." } }
```

Standard error codes: `parse_error`, `invalid_input`, `not_found`, `io_error`, `render_error`, `unsupported`, `internal`.

### Inspection Envelope (`InspectEnvelope`)
```json
{
  "domain": "image",
  "summary": { "width": 1200, "height": 800, "mean_luminance": 0.156 },
  "nodes": [
    {
      "id": "moon",
      "kind": "layer",
      "visible": true,
      "bounds": [810, 132, 918, 240],
      "metrics": { "coverage_pct": 1.4, "opacity": 1.0 }
    }
  ],
  "warnings": [],
  "preview_path": null
}
```

## Conformance

An engine conforms to **AIEP v0.1** when it implements `aiep_core::AiEngine` and passes `aiep_core::conformance::verify_engine(...)`.
