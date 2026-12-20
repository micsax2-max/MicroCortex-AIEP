# `aiep-swarm` — Architecture & Design (v0.1)

## Core Thesis

Instead of one massive general-purpose LLM clicking pixels on a GUI, **`aiep-swarm`** pairs:
1. **`micro-ai`** — Dozens of tiny, pure-Rust, Q8-quantized specialist transformers (`nano` ~336 KB RAM, `micro` ~1.5 MB RAM, `mini` ~6.5 MB RAM), each trained to do **one narrow job** (`prompt -> AIEP JSON`).
2. **`aiep-core`** — A universal, domain-agnostic engine trait (`AiEngine`) where every creative app and OS subsystem exposes the exact same interface (`info`, `schema`, `render`, persistent NDJSON `pipe`, `mcp`, and `inspect`).
3. **`swarm-host`** — A deterministic, memory-safe Rust supervisor that owns routing, cross-step state, security policy, process lifecycle, retries, and the training flywheel.

**Golden Rule:** *Micro-AIs are probabilistic and untrusted; they only propose AIEP JSON. Rust is deterministic and authoritative; it validates, authorizes, executes, and logs.*

---

## System Topology

```text
User Prompt / OS Event / Parent MCP Client
                 │
                 ▼
┌───────────────────────────────────────────────────────────┐
│                      swarm-host (Rust)                    │
│                                                           │
│  [1] Router (RuleRouter or MicroAiRouter)                 │
│       └── emits ordered Vec<RouteStep>                    │
│                                                           │
│  [2] Blackboard (BTreeMap<String, serde_json::Value>)     │
│       └── resolves {{step.field}} before each step        │
│                                                           │
│  [3] Specialist Pool (HashMap<String, micro_ai::MicroAi>) │
│       └── converts step.task -> raw AIEP JSON string      │
│           (or accepts direct JSON when task starts with {)│
│                                                           │
│  [4] PolicyGate (deterministic)                           │
│       ├── command deny-list                               │
│       ├── RiskTier: ReadOnly | Write | Destructive        │
│       └── allowed_paths prefix check                      │
│                                                           │
│  [5] PipeClient Pool (child processes, lazy spawn)        │
│       └── 1 NDJSON cmd in -> 1 {ok, result/error} out     │
│                                                           │
│  [6] FlywheelLogger                                       │
│       └── appends verified `prompt\taiep_json` to TSV     │
└───────┬────────────────────┬────────────────────┬─────────┘
        │ stdin/stdout pipe  │ stdin/stdout pipe  │
        ▼                    ▼                    ▼
     pcai (image)        aiep-fs (fs)        aiep-sys (system)
```

---

## Execution Pipeline (Per Step)

For each `RouteStep { target, task, save_as }` (capped at `config.max_steps`):

1. **Resolve templates:** Substitute `{{1.path}}` or `{{latest.id}}` from the `Blackboard` into `task`.
2. **Synthesize command JSON:**
   - If `task` starts with `{`, parse it directly (useful for testing, scripting, and raw control before a `.mai` exists).
   - Otherwise, call `MicroAi::complete(&task, max_tokens, temperature)` on the engine's specialist `.mai` model.
3. **Validate JSON:** Parse with `serde_json::from_str::<Value>`. Reject malformed output before touching the engine.
4. **Authorize via `PolicyGate`:**
   - Inspect command name (`cmd` or `op` field).
   - `Deny` → abort step, do not send to engine.
   - `NeedsConfirm` → abort step unless `--yes` / interactive confirmation is granted.
   - `Allow` → proceed (or stop here if `--dry-run`).
5. **Execute over AIEP `pipe`:**
   - Lazily spawn `<command> <args>` (default `["pipe"]`).
   - Write one JSON line to stdin, read one JSON line from stdout.
   - If the engine returns `{ "ok": false, "error": ... }`, record the structured error (and in Week 3+, feed it back for retry/escalation).
6. **Commit to Blackboard:**
   - On `ok: true`, store `result` under the 1-based step index (`"1"`, `"2"`, …) and under `save_as` if provided.
7. **Record to Flywheel:**
   - On `ok: true` (when not raw JSON and not dry-run), append `task\tcompact_json\n` to the engine's `.tsv` log for future `micro-ai train` distillation.

---

## Why Child-Process `pipe` First?

- **Crash isolation:** A bug in an image filter or OS adapter cannot take down `swarm-host`.
- **Zero-latency reuse:** AIEP `pipe` is persistent NDJSON (no process startup cost after the first command).
- **Language-agnostic:** Any Rust, C, Python, or Swift (e.g., macOS Accessibility) binary that speaks AIEP `pipe` plugs right in.
- **Easy sandboxing later:** Each child process can be wrapped in `sandbox-exec` (macOS), `spacejail` / `bwrap` (Linux), or `setrlimit` without changing `swarm-host` internals.

---

## Scaling to 1,000+ Specialists (Serverless Micro-AIs)

Because Q8 `micro-ai` files are tiny (`nano` ~149 KB on disk / ~336 KB RAM; `micro` ~982 KB / ~1.5 MB RAM), **2,000 `nano` specialists occupy only ~300 MB on disk**. Rather than keeping every model resident, `swarm-host` treats specialists like on-demand serverless functions:

### 1. Lazy Loading, LRU Cache & Idle Shutdown
- **Model pool:** Replace eager startup loading with a lazy `LruCache<String, Arc<MicroAi>>` (configurable `max_loaded_models`, e.g., 32–64). Active RAM stays around 10–50 MB even with thousands of registered agents, and loading a 150 KB–1 MB `.mai` from SSD (or `mmap`) takes `< 1 ms`.
- **Pipe pool:** `PipeClient` is already lazy-spawned; add an optional `idle_timeout_secs` (e.g., 60 s) so idle child processes are cleanly shut down and automatically re-spawned on the next request.

### 2. Hierarchical Routing (Tree, Not Flat List)
A single flat router struggles to distinguish 2,000 targets in one pass. Use a **3-level tree** of tiny routers so each node only learns ~20–50 labels:
```text
User Prompt
  └─ L1 Domain Router (micro, ~20 choices: image, audio, fs, window, sys, net...)
       └─ L2 Group Router (nano/micro, ~20 choices: image/filters, image/layers...)
            └─ L3 Specialist (nano, ~20 choices: gaussian_blur, vignette...)
```
- A 3-level tree with 20 branches per level reaches **8,000 specialists** in ~3 ms.
- Explicit `@engine` or `@domain/group/agent` prefixes always bypass routing.
- Individual branches can be swapped or retrained independently without retraining the whole tree.

### 3. `registry/` Directory Layout
Once you outgrow a single `swarm.json`, organize specialists in a self-describing folder tree (auto-discovered by `swarm-host`):
```text
registry/
├── router.mai                  # L1 domain router
├── image/
│   ├── router.mai              # L2 group router (optional)
│   ├── engine.json             # AIEP binary path, args, base policy
│   └── specialists/
│       ├── blur.json           # metadata, keywords, risk override, max_tokens
│       ├── blur.mai            # Q8 nano/micro weights
│       └── blur.tsv            # flywheel log for retraining
├── fs/
│   ├── engine.json
│   └── specialists/
│       └── ...
```

### 4. Reflexes vs. Novel Reasoning (Compiled Intelligence)
- The 1,000+ `.mai` swarm acts as **muscle memory / reflexes**: instant, offline, deterministic, and bounded by `PolicyGate`.
- When a genuinely novel or ambiguous task arrives, `swarm-host` escalates **once** to a larger model (e.g., external LLM via MCP).
- Verified AIEP sequences from the escalation are captured in `*.tsv` so `micro-ai` can periodically compile recurring workflows into permanent, 150 KB offline specialists.

---

## Planned AIEP v0.2 Additions (Week 5)

To keep AIEP v0.1 (`aiep-core`) 100% backwards-compatible, OS-level features are strictly additive:
- **`events` mode (optional):** `<bin> events` emits NDJSON event envelopes (`{ "event": "fs.created", "ts_ms": ..., "data": { ... } }`).
- **`capabilities` on `EngineInfo` (optional):** Advertises whether an engine supports `events`, `undo`, `dry_run`, and declares default per-command risk tiers so `swarm.json` stays tiny.
