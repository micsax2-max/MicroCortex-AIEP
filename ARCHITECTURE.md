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

### Current Measured Architecture (Phase 3 — 10M Neurons in < 1 GB RAM)
`aiep-hive` replaces linear specialist scanning with a sparse **1-bit Binary Quantized HNSW (`HNSW0004`)** vector thalamus:
- **Embeddings:** 256-bit binary vectors (`[u64; 4]` = `32 bytes` per neuron, 8.1× smaller than `int8`) scored via 4-instruction CPU `XOR + popcount` Hamming distance.
- **Graph Edges:** Cache-contiguous flat `u32` Layer-0 arena (`L0_STRIDE = 12`, `48 bytes`) + 4-byte packed `NeuronMeta` (`93 bytes/neuron` total).
- **Live Hebbian Plasticity (`hebbian.rs`):** Every real command executed by `swarm-host` updates `data/synapses.json` in `<1 ms` (chain LTP `+0.08`, 120s temporal session LTP `+0.05`, mild failure LTD `-0.03`).
- **Measured Benchmarks (Apple Silicon laptop, pure Rust CPU, zero GPU):**
  - **1,000,068 neurons:** `88.91 MB` RAM (`85.26 MB` on disk), **`0.105 ms`** query latency, `0.11%` sparsity (`6.9 s` build).
  - **10,000,068 neurons:** **`888.93 MB` RAM** (`852.53 MB` on disk), **`0.799 ms`** query latency (`30.57×` faster than brute force), **`0.01%` active sparsity** (1,215 of 10M neurons visited).

### Research Roadmap: Scaling to 100M → 1B Neurons
At **`93 bytes/neuron`**:
- **100M neurons** ≈ `8.9 GB` RAM (fits on any 16–32 GB laptop/desktop).
- **1B neurons** ≈ **`89 GB` RAM** — fits inside a **single 128 GB Mac Studio or Linux server** without even requiring multi-node sharding!

**Recommended Academic / Cluster Research Tracks:**
1. **Distributed Sharded HNSW over `aiep-mesh`:** Partition the 1B-neuron cortex into $K$ regional shards (e.g. 16 nodes × 62.5M neurons ≈ 27 GB/node) with a lightweight L1 coarse router broadcasting queries in parallel and merging top-$k$ activations.
2. **Product Quantization (PQ) / Binary Quantization:** Compressing 256-dim `int8` vectors to 32-byte binary or 64-byte PQ codes cuts 1B-neuron RAM by **4×–8×** (~55–110 GB total), enabling single-server 1B-neuron experiments.
3. **Mmap / DiskANN-style NVMe Graph:** Keeping upper HNSW layers in RAM and streaming leaf neighborhoods from NVMe SSDs.
4. **Online Hebbian Routing & Spiking Dynamics:** Replacing static cosine routing with multi-hop recurrent firing across `synapses.json` so complex reasoning emerges from chained micro-specialists.

---

## 6. Blueprint for Robotics, Self-Driving Vehicles & Embedded Edge AI

**MicroCortex AIEP** maps naturally onto physical autonomous systems (robots, self-driving cars, drones, and spacecraft) by treating every hardware subsystem as an isolated **AIEP v0.2 specialist**:

| Physical Subsystem | MicroCortex AIEP Role | Safety / Real-Time Guarantee |
| :--- | :--- | :--- |
| **Perception (Vision, LiDAR, Radar)** | Dedicated read-only specialists (`aiep-screen` / sensor drivers) | Local on-device inference, `ReadOnly` tier, zero cloud latency |
| **Planning & Decision Routing** | `aiep-hive` (Phase 3 Binary HNSW) + `aiep-plan` | `<1 ms` sparse routing (`0.01%` active neurons), multi-step Blackboard plans |
| **Actuation (Steering, Braking, Arms)** | Audited AIEP engines with strict bounds + `quorum.rs` | `Destructive`/safety-critical actions require N-voter consensus + hard range clamps |
| **Fault Detection & Recovery** | `aiep-guard` + `aiep-medic` + `swarm.lock.json` | Cryptographic binary/weight verification; faulty modules auto-quarantined without crashing the vehicle |
| **Fleet Knowledge Sharing** | `aiep-mesh` | Signed skill bundles shared across vehicles/robots, always entering in `probation` until validated |

Because the OS kernel and deterministic Rust controllers handle low-level PID/control loops, **100% of the sparse neural cortex** stays dedicated to high-level perception fusion, situational memory, hazard avoidance, and mission planning — running on a fraction of the power of GPU-heavy autonomous stacks.

---

## 7. Workspace Crate Map (31 Crates)

| Category | Crates |
| :--- | :--- |
| **Orchestration & UI** | `swarm-host`, `swarm-ui`, `apps/swarm-widget` (Swift macOS HUD) |
| **Planning & Brain** | `aiep-plan`, `aiep-hive`, `aiep-mem` |
| **Self-Hatching & Learning** | `aiep-queen`, `aiep-drone`, `aiep-scout`, `aiep-coach`, `aiep-dream`, `aiep-teach` |
| **OS & File Control** | `aiep-fs`, `aiep-find`, `aiep-open`, `aiep-settings`, `aiep-wm`, `aiep-sys`, `aiep-proc`, `aiep-events` |
| **Language, Voice & Web** | `aiep-dictate`, `aiep-spell`, `aiep-voice`, `aiep-web`, `aiep-clip`, `aiep-ask` |
| **Creative, Vision & Security** | `aiep-pixelmator`, `aiep-screen`, `aiep-guard`, `aiep-medic` |
| **Networking** | `aiep-mesh` |
