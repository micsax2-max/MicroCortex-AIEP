# MicroCortex AIEP (`microcortex-aiep`)

> **A local-first, ant-colony-inspired Rust operating system controller and sparse 1M+ neuron "Pinhead Brain" architecture.**

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org/)
[![Protocol: AIEP v0.2](https://img.shields.io/badge/Protocol-AIEP%20v0.2-green.svg)](./ARCHITECTURE.md)

**MicroCortex AIEP** explores an alternative to monolithic, cloud-hosted LLMs: instead of sending every keystroke to a massive 100B+ parameter model, it orchestrates a **colony of tiny, specialized micro-AI models** (`.mai` Q8 quantized weights, ~130 KB – 5.3 MB each) over deterministic **AIEP v0.2** Rust engines, coordinated by a **sparse HNSW neural router ("Pinhead Brain")**.

Today, the system runs **100% locally on a single laptop** with:
- **35 core specialist engines** (files, Finder, system settings, Pixelmator Pro, web search, clipping, dictation, spelling, voice TTS, security guard, medic, multi-step planner, and more)
- **32+ self-hatched drones** automatically generated from installed macOS `.sdef` scripting dictionaries and CLI `--help` docs
- **1,000,010 sparse neurons** in **`431.48 MB` RAM** (`0.96 ms` HNSW lookup, **`159.65×` faster** than brute force, **`0.07%` active sparsity**)
- **A native macOS HUD (`SwarmWidget.app`)** with `⌥Space` quick prompt, on-device `"Hey Swarm"` wake word, and live dictation, backed by a **Colony Control Centre** web dashboard (`swarm-ui`).

---

## Why This Project Is Open-Source (Call for Universities & Research Labs)

Scaling a biological-style sparse neural swarm from **1 Million neurons (~431 MB RAM)** to **1 Billion neurons (~430 GB RAM + multi-node HNSW sharding)** requires workstation-class memory or a networked cluster beyond a single home desktop.

We are releasing **MicroCortex AIEP** under a permissive **MIT / Apache-2.0** license so **universities, AI research labs, and independent systems engineers** can:
1. Reproduce the 1M-neuron Pinhead Brain and 60+ specialist colony on consumer hardware today.
2. Research **sparse, biologically-inspired routing** (`aiep-hive`), **Hebbian synaptic plasticity**, **autonomous self-hatching & coaching** (`aiep-queen`, `aiep-scout`, `aiep-coach`, `aiep-dream`), and **AI immune systems** (`aiep-guard`, cryptographic lockfiles, probation/quarantine).
3. Scale `aiep-hive` + `aiep-mesh` to **10M → 100M → 1B+ distributed neurons** across high-memory machines or LAN clusters.

| Scale Target | Neurons | Est. RAM (4-byte `u32` HNSW + `int8` 256-dim) | Target Hardware |
| :--- | ---: | ---: | :--- |
| **Proven Today** | 1,000,010 | **431.48 MB** (measured) | Any modern laptop |
| **Near-Term** | 10,000,000 | ~4.3 GB | 16–32 GB workstation |
| **Lab Scale** | 100,000,000 | ~43 GB | 64–128 GB Mac Studio / Linux server |
| **Research Goal** | 1,000,000,000 | ~430 GB (sharded over `aiep-mesh`) | Multi-node university cluster / 512 GB+ node |

---

## High-Level Architecture

```mermaid
flowchart TD
    User["User Input (⌥Space HUD / Voice / Dictation / CLI / Control Centre)"]
    User --> Plan["aiep-plan: Multi-Step Task Splitter"]
    Plan --> Router["Intent Translator (5.5M intent_mini_q8.mai) + Rule/Hierarchical Router"]
    Router --> Hive["aiep-hive: 1M-Neuron HNSW Thalamus & Hebbian Synapses"]
    Router --> Policy["Policy Engine + aiep-guard + swarm.lock.json (SHA-256)"]
    Policy --> Specialists["35 Core AIEP v0.2 Specialists (fs, find, open, settings, pixelmator, dictate, spell, voice, web, clip, ...)"]
    Policy --> Drones["32+ Hatched Drones (macOS .sdef apps & CLI tools)"]
    Specialists --> Blackboard["Shared Blackboard ({{found.top_path|json}}) + aiep-mem (Pheromone Memory)"]
    Drones --> Blackboard
    Blackboard --> SelfHeal["Self-Healing & Evolution: aiep-medic, aiep-queen, aiep-scout, aiep-coach, aiep-dream, aiep-teach"]
    SelfHeal --> Mesh["aiep-mesh: Cross-Machine Bundle Sync & LAN Peer Delegation"]
```

---

## Core Capabilities

- **Multi-Step Compound Commands (`aiep-plan`):** Ask for multiple things in one sentence — e.g. *"open my file 'sunset' in Pixelmator and remove the background and sharpen"* — and the planner automatically splits it into a Blackboard-linked chain (`find` → `pixelmator open` → `remove background` → `sharpen`).
- **Self-Hatching Ant Colony:**
  - `aiep-queen` inspects installed macOS apps (`.sdef`) and CLI tools (`--help`), generates DNA + synthetic datasets, trains a `.mai` micro-model, and registers the new drone in `probation`.
  - `aiep-scout` forages the OS to discover and auto-hatch unintegrated apps and dev tools (`git`, `brew`, `ffmpeg`, `python3`, `sips`, etc.).
  - `aiep-coach` autonomously exams, repairs, retrains, and graduates `probation` drones to `active`.
  - `aiep-dream` (Colony Nurse) replays failed logs while idle and tightens models via the flywheel.
  - `aiep-teach` researches facts and enriches drone curricula.
- **Colony Immune System & Safety:**
  - `swarm.lock.json` pins SHA-256 digests of every specialist binary and `.mai` model.
  - `aiep-guard` enforces behavioral anomaly detection, risk tiers (`read_only` / `write` / `destructive`), and automatic quarantine for rogue or malfunctioning agents.
  - `aiep-medic` diagnoses failed file lookups/commands, recovers via fuzzy scan, and stores working solutions in memory.
- **Pinhead Brain (`aiep-hive`):**
  - 256-dimensional `int8` embeddings indexed by a 4-byte `u32` HNSW graph (`data/thalamus.hnsw.bin`) with Hebbian co-activation weights (`data/synapses.json`) and sleep pruning.
- **Desktop & Voice Experience:**
  - `swarm-ui`: Browser-based **Colony Control Centre** (`http://127.0.0.1:7420`) with live Activity-vs-Uptime SVG telemetry, clean summaries + JSON `Details {}` toggle, and LAN mesh sync.
  - `SwarmWidget.app`: Native macOS dark HUD (`⌥Space`), `"Hey Swarm"` on-device wake word, spoken confirmations (`NSSpeechSynthesizer`), and **Live Dictation Mode** (`aiep-dictate`).

---

## Quick Start

> For full step-by-step setup (including sibling crate paths, macOS permissions, and LAN cluster setup), see **[INSTALL.md](./INSTALL.md)**.

```bash
# 1. Build all release binaries
cargo build --release

# 2. Copy the example manifest and update binary paths if needed
cp swarm.example.json swarm.json

# 3. Pin and verify all specialist binaries & .mai models
./target/release/swarm-host --config swarm.json safety pin
./target/release/swarm-host --config swarm.json safety verify

# 4. Run a multi-step command
./target/release/swarm-host --config swarm.json run \
  "plan: open my file 'sunset' in Pixelmator and remove the background and sharpen"

# 5. Launch the Colony Control Centre (http://127.0.0.1:7420)
./target/release/swarm-ui --config swarm.json --port 7420
```

On macOS, build the native `⌥Space` HUD & Voice Widget:

```bash
bash apps/swarm-widget/build.sh
open apps/swarm-widget/SwarmWidget.app
```

---

## Documentation

| Document | Description |
| :--- | :--- |
| **[INSTALL.md](./INSTALL.md)** | Full installation guide, prerequisites, dependency layout, model training, macOS permissions, and LAN cluster setup |
| **[ARCHITECTURE.md](./ARCHITECTURE.md)** | Deep dive into AIEP v0.2, routing, ant-colony lifecycle, 1M→1B Pinhead Brain scaling, and crate map |
| **[USER_GUIDE.md](./USER_GUIDE.md)** | Day-to-day prompt handbook for every specialist, HUD shortcut, voice command, and drone workflow |
| **[HIVE_MIND_VISION.md](./HIVE_MIND_VISION.md)** | Biological motivation and long-term roadmap for sparse neural swarms |
| **[DESIGN.md](./DESIGN.md)** | Original host, lazy/LRU model pool, hierarchical routing, and registry specification |
| **[ROADMAP.md](./ROADMAP.md)** | Phased development history and future milestones |
| **[CONTRIBUTING.md](./CONTRIBUTING.md)** | Guide for universities, researchers, and open-source contributors |

---

## License

Dual-licensed under the **MIT License** ([LICENSE](./LICENSE)) or **Apache License, Version 2.0**, at your option.
