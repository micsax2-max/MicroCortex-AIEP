# `aiep-swarm` — Multi-Week Roadmap

A phased, incremental plan to evolve **AIEP** (`aiep-core`) + **`micro-ai`** (`.mai` Q8 models) into a deterministic, local-first Rust swarm that controls both creative software and the OS.

---

## Week 1 — Architecture & Rust Swarm Host Scaffold *(Current Step)*
- [x] Define `aiep-swarm` architecture ([DESIGN.md](./DESIGN.md)) and AIEP v0.2 extension notes.
- [x] Scaffold Cargo workspace at `aiep-swarm/` with `crates/swarm-host`.
- [x] Implement core host modules:
  - `config.rs` — JSON manifest (`swarm.json`) for engines, `.mai` models, router, and risk policy.
  - `router.rs` — `Router` trait, `RuleRouter` (`@engine` prefix + keyword scoring), and `MicroAiRouter`.
  - `blackboard.rs` — Cross-step JSON context store with `{{step.field}}` template interpolation.
  - `policy.rs` — Deterministic `PolicyGate` (`ReadOnly` / `Write` / `Destructive`, deny-lists, allowed paths).
  - `pipe_client.rs` — Lazy-spawned persistent NDJSON AIEP `pipe` client with clean shutdown.
  - `flywheel.rs` — Verified `prompt<TAB>aiep_json` TSV logger ready for `micro-ai train`.
  - `host.rs` & `main.rs` — `list`, `check`, `run`, `repl`, and NDJSON `pipe` modes.
- [x] Verify offline build and unit tests against `aiep-core` and `micro-ai`.
- [ ] **Your smoke test:** Point `swarm.json` at your built `pcai` binary + `pcai_nano_q8.mai` and run a real `swarm-host run --dry-run`.

## Week 2 — First Real OS Engine (`aiep-fs`) & End-to-End Chain *(Done)*
- [x] Add `crates/aiep-fs` implementing `aiep_core::AiEngine` (`domain: "fs"`):
  - Read-only first: `list`, `search`, `stat`, `read_text`, `find_recent`.
  - Scoped write later (behind policy `Write`): `mkdir`, `copy`, `move`, `tag`.
- [x] Pass `aiep_core::conformance::verify_engine` for `aiep-fs`.
- [x] Generate synthetic `prompt<TAB>aiep_json` data and train `fs_nano_q8.mai` (~150 KB).
- [x] Prove a **2-step cross-engine chain**: `aiep-fs` (`find_recent` screenshot) → blackboard `{{1.path}}` → `pcai` (edit & export).

## Week 3 — System & Process Control (`aiep-sys`, `aiep-proc`) *(Done)*
- [x] Add `crates/aiep-sys` (`domain: "system"`): volume, brightness, clipboard, notifications, battery/power, basic sysinfo.
- [x] Add `crates/aiep-proc` (`domain: "process"`): list running processes, launch app, check status, graceful stop (`Destructive` tier).
- [x] Add an interactive confirmation prompt in `repl` and `run` when `PolicyGate` returns `NeedsConfirm`.
- [x] Add **retry-on-error** loop: when an engine returns `{ ok: false, error }`, re-prompt the specialist (or repair model) up to `max_retries`.
- [x] Train `sys_nano_q8.mai` and `proc_nano_q8.mai`.

## Week 4 — Learned Router, Lazy/LRU Pool & Escalation Bridge *(Done)*
- [x] Switch `swarm-host` from eager model loading to a **lazy LRU model cache** (`max_loaded_models`) plus **idle shutdown** on `PipeClient` (`idle_timeout_secs`) so thousands of `.mai` specialists cost near-zero idle RAM.
- [x] Build a synthetic router dataset (`user_intent<TAB>[{"target":"...","task":"..."}]`) combining all installed engines and 2–3 step chains.
- [x] Train `router_micro_q8.mai` (~1 MB) and switch `swarm.json` from `rules` to `micro_ai` routing (keeping `@engine` override).
- [x] Add an **Escalation backend** in `swarm-host`: when a `nano`/`micro` model fails validation after `max_retries`, optionally escalate to a `mini`/`small` `.mai` or an external LLM over MCP/stdio.
- [x] Add a `flywheel` CLI subcommand to inspect logged TSV counts, deduplicate, and kick off `micro-ai train` + `quantize` for any specialist.

## Week 5 — AIEP v0.2: Event Streams & Reactive Swarm *(Done)*
- [x] Extend `aiep-core` (backwards-compatible v0.2) with optional `events` / `subscribe` NDJSON streaming and `capabilities` metadata on `EngineInfo`.
- [x] Add `crates/aiep-events` (or `events` mode in `aiep-fs` / `aiep-sys`): file watcher, battery threshold, clipboard change, hotkeys.
- [x] Add **trigger rules** & **loop protection** in `swarm-host`:
  - Event deduplication window
  - Max hop count & per-minute action budget
  - Global emergency kill-switch (`swarm-host halt`)

## Week 6 — Window Management, Space Stack & Always-On Daemon *(Done)*
- [x] Add `crates/aiep-wm` (`domain: "window"`): focus, tile, resize, workspaces (and integrate with `space-desktop` / `space-settings` or macOS Accessibility).
- [x] Wire additional trained specialists (`editor_mini_q8.mai`, `conductor_micro_q8.mai`, etc.) into `swarm.json`.
- [x] Add daemon packaging (`launchd` on macOS / `systemd --user` on Linux), rotating audit log, and latency/memory telemetry (`swarm-host stats`).
- [x] Optional: expose `swarm-host` itself as an **MCP server** (so a human or large LLM can delegate entire multi-app workflows to the local micro-AI swarm).

## Week 7 — Scaling to 1,000+ Specialists (`registry/` & Hierarchical Routing) *(Done)*
- [x] Add auto-discovered `registry/<domain>/` directory loader (`engine.json`, optional `router.mai`, `specialists/<name>.{json,mai,tsv}`) alongside single-file `swarm.json`.
- [x] Implement **hierarchical routing** (`L1 domain -> L2 group -> L3 specialist`) so each router only classifies ~20–50 labels while scaling to 8,000+ specialists.
- [x] Support `@domain/group/agent` explicit overrides and per-branch retraining without rebuilding the whole router tree.
- [x] Add an automated **skill-compiler** command: detect repeated escalated intents in `flywheel` logs, generate/augment synthetic `prompt<TAB>aiep_json` pairs, and mint a new Q8 `nano` `.mai` into `registry/`.
