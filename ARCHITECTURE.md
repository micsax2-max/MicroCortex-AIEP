# System Architecture — MicroCortex AIEP (`microcortex-aiep`)

This document explains the technical design of **MicroCortex AIEP** for researchers, systems engineers, and university labs looking to extend the colony or scale the **Pinhead Brain (`aiep-hive`)** toward 1B+ neurons.

---

## 1. Design Philosophy: Tiny Specialists + Deterministic Protocols

Monolithic LLMs spend billions of floating-point operations on routine OS actions (renaming a file, toggling dark mode, sharpening an image) and can still hallucinate invalid flags or unsafe shell commands.

**MicroCortex AIEP** separates **intent understanding** from **execution**:
1. **Execution** is handled by small, audited Rust engines implementing the **AIEP v0.2** protocol (`aiep-core`). Every engine exposes a strict JSON schema, runs over persistent NDJSON `stdio` pipes, and enforces deterministic validation.
2. **Intelligence** is decomposed into dozens of tiny Q8-quantized transformer models (`.mai`, ~130 KB – 5.3 MB each) that only need to map natural language into their own small JSON command schema.
3. **Coordination** is handled by a deterministic Rust host (`swarm-host`) with a shared Blackboard, policy firewall, cryptographic lockfile, and sparse HNSW neural router (`aiep-hive`).

---

## 2. End-to-End Request Lifecycle

```text
Prompt
  │
  ├─ 1. Explicit Override (@engine <task>) ───────────────────────┐
  │                                                               │
  ├─ 2. Multi-Step Task Splitter (aiep-plan)                      │
  │     • Quote-aware splitting on "and", "then", ";", ","        │
  │     • Auto-expands file refs -> find (save_as: "found")       │
  │     • Carries app context (e.g. "in Pixelmator") forward      │
  │     • Wires pronoun follow-ups ({{found.top_path|json}})      │
  │                                                               │
  ├─ 3. Per-Step Routing (router.rs)                              │
  │     • Lossless verbatim guards (dictate, spell, plan, ask...) │
  │     • 5.5M Intent Translator (models/intent_mini_q8.mai)      │
  │     • Domain/keyword fallback + Hierarchical L1/L2/L3 router  │
  │                                                               │
  ├─ 4. Policy & Colony Safety (policy.rs, guard.rs, safety.rs)   │
  │     • Risk tier check: ReadOnly / Write / Destructive         │
  │     • Path allowlist & denylist                               │
  │     • SHA-256 binary & model verification (swarm.lock.json)   │
  │     • Maturity gate: probation / active / quarantined         │
  │                                                               │
  ├─ 5. Execution & Blackboard (host.rs, blackboard.rs)           │
  │     • Lazy/LRU model loading (model_pool.rs)                  │
  │     • Persistent NDJSON pipe to specialist (pipe_client.rs)   │
  │     • Optional N-voter quorum (quorum.rs)                     │
  │     • Stores step results in Blackboard for downstream steps  │
  │                                                               │
  └─ 6. Self-Healing & Telemetry (medic, audit.jsonl, swarm-ui)   │
        • On file/command error -> aiep-medic diagnoses & retries │
        • Logs full trace to audit.jsonl & flywheel_logs/         │
        • Updates Hebbian synapses & live telemetry graphs        │
```

---

## 3. The AIEP v0.2 Protocol

Every specialist binary implements `aiep_core::AiEngine` and speaks line-delimited JSON over `stdin`/`stdout` (`<engine> pipe`):

| Method | Purpose |
| :--- | :--- |
| `info` | Returns engine name, version, domain, description, and supported formats |
| `schema` | Returns concise human- & model-readable command schema |
| `render_scene` | Initializes or updates engine state |
| `exec_command` | Executes a strongly typed JSON command (`{"cmd": "...", ...}`) |
| `inspect` | Returns structured telemetry nodes and summary metrics |
| `export` | Exports artifacts or state to disk |

Every crate includes an automated `aiep_core::conformance::verify_engine` unit test.

---

## 4. Ant-Colony Biology Mapped to Systems Engineering

| Biological Mechanism | MicroCortex AIEP Component | Implementation |
| :--- | :--- | :--- |
| **Queen laying workers** | `aiep-queen` + `aiep-drone` | Parses macOS `.sdef` XML or CLI `--help`, writes `registry/<domain>/<name>/dna.json`, generates synthetic TSV pairs, trains & quantizes a `.mai` model, registers in `probation`. |
| **Foraging scouts** | `aiep-scout` | Scans `/Applications` and `$PATH` dev tools, hatches missing drones, runs dry-run tests, records pheromone trails. |
| **Brood coaching** | `aiep-coach` | Runs autonomous exam suites against `probation` drones, repairs schemas, retrains, and graduates proven drones to `active`. |
| **Colony nurse / sleep** | `aiep-dream` | Idle maintenance daemon: replays failed logs from `flywheel_logs/`, tightens models, prunes weak synapses. |
| **Trophallaxis (knowledge sharing)** | `aiep-teach` & `aiep-mem` | Researches external facts, enriches drone curricula, and stores persistent breadcrumb memories with decay/reinforcement. |
| **Colony immunity** | `aiep-guard` + `safety.rs` | Detects anomalous tool bursts, enforces SHA-256 pinning (`swarm.lock.json`), and quarantines malfunctioning or foreign agents. |
| **Colony migration** | `aiep-mesh` | Packages signed drone bundles (`.tar.gz` + SHA-256) for cross-machine adoption (always entering in `probation`) and LAN peer delegation. |

---

## 5. Pinhead Brain (`aiep-hive`) & Scaling to 1B Neurons

### Current Measured Architecture (Phase 2 — 1M Neurons)
`aiep-hive` replaces linear specialist scanning with a sparse **HNSW (Hierarchical Navigable Small World)** vector thalamus:
- **Embeddings:** 256-dimensional `int8` quantized vectors (`256 bytes` per neuron).
- **Graph Edges:** 4-byte `u32` neighbor indices (halving graph RAM vs `usize` on 64-bit systems).
- **Plasticity:** Co-activated neuron pairs strengthen/decay via Hebbian weights stored in `data/synapses.json`, with periodic sleep pruning.
- **Measured Benchmark (Apple Silicon laptop, single process):**
  - **Neurons:** `1,000,010` (`33` core + `32` drones + `999,945` cortex shards)
  - **RAM:** `431.48 MB` (`450.81 MB` persisted at `data/thalamus.hnsw.bin`)
  - **Query Latency:** `0.96 ms` (`159.65×` faster than brute-force scan)
  - **Active Sparsity:** `0.07%` of neurons touched per thought

### Research Roadmap: Scaling to 10M → 1B Neurons
Because `int8` embeddings + `u32` HNSW scale linearly at ~`430 bytes/neuron`:
- **10M neurons** ≈ `4.3 GB` RAM (fits in a single workstation; comparable parameter-routing capacity to a small dense LLM while activating <0.01% per query).
- **1B neurons** ≈ `430 GB` RAM (exceeds consumer desktops).

**Recommended Academic / Cluster Research Tracks:**
1. **Distributed Sharded HNSW over `aiep-mesh`:** Partition the 1B-neuron cortex into $K$ regional shards (e.g. 16 nodes × 62.5M neurons ≈ 27 GB/node) with a lightweight L1 coarse router broadcasting queries in parallel and merging top-$k$ activations.
2. **Product Quantization (PQ) / Binary Quantization:** Compressing 256-dim `int8` vectors to 32-byte binary or 64-byte PQ codes cuts 1B-neuron RAM by **4×–8×** (~55–110 GB total), enabling single-server 1B-neuron experiments.
3. **Mmap / DiskANN-style NVMe Graph:** Keeping upper HNSW layers in RAM and streaming leaf neighborhoods from NVMe SSDs.
4. **Online Hebbian Routing & Spiking Dynamics:** Replacing static cosine routing with multi-hop recurrent firing across `synapses.json` so complex reasoning emerges from chained micro-specialists.

---

## 6. Workspace Crate Map (29 Crates)

| Category | Crates |
| :--- | :--- |
| **Orchestration & UI** | `swarm-host`, `swarm-ui`, `apps/swarm-widget` (Swift macOS HUD) |
| **Planning & Brain** | `aiep-plan`, `aiep-hive`, `aiep-mem` |
| **Self-Hatching & Learning** | `aiep-queen`, `aiep-drone`, `aiep-scout`, `aiep-coach`, `aiep-dream`, `aiep-teach` |
| **OS & File Control** | `aiep-fs`, `aiep-find`, `aiep-open`, `aiep-settings`, `aiep-wm`, `aiep-sys`, `aiep-proc`, `aiep-events` |
| **Language, Voice & Web** | `aiep-dictate`, `aiep-spell`, `aiep-voice`, `aiep-web`, `aiep-clip`, `aiep-ask` |
| **Creative & Security** | `aiep-pixelmator`, `aiep-guard`, `aiep-medic` |
| **Networking** | `aiep-mesh` |
