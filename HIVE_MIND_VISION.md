# `aiep-hive` — The Pinhead Brain Blueprint (v2 Vision)

> *"A honeybee brain is ~1 mm³ (~1 million neurons), runs on a drop of nectar, navigates miles, learns patterns, and coordinates a colony."*

`aiep-hive` is the biological cognition layer built on top of `aiep-swarm` — turning a collection of tiny, zero-idle-RAM micro-AI specialists into a unified, self-wiring **Pinhead Brain**.

## The 4-Layer Architecture

### Layer 1 — Micro-Neurons (`10 KB – 150 KB` each)
- Every specialist (`aiep-*`) and hatched drone (`registry/<slug>/`) is a single specialized neuron or cortical micro-column.
- Sleeping neurons occupy **0 MB RAM** (lazy LRU `ModelPool`) and wake in milliseconds only when fired.

### Layer 2 — Vector Thalamus (Sub-Millisecond Semantic Routing)
- Every neuron's description, keywords, DNA phrases, and memory engrams are projected into a compact L2-normalized embedding vector (starting with pure-Rust 256-dim hashed word + character-trigram vectors; scaling to HNSW at 100K+ neurons).
- Any thought/goal activates the **Top-K** matching neurons in **< 1 ms** via cosine similarity — no brittle keyword rules required.

### Layer 3 — Hebbian Synapses & Global Workspace (Recurrent Thinking Loop)
- **Wave 1 (Sensory Firing):** Vector Thalamus fires the top-K neurons matching the incoming goal and recalls episodic breadcrumbs from `memory.jsonl`.
- **Wave 2 (Spreading Activation):** Neurons wired by strong **Hebbian synapses** (`synapses.json`) to Wave 1 winners also fire — creating associative recall (`find → open`, `scout → queen → coach`, `pixelmator → fs`).
- **Wave 3 (Consensus & Reinforcement):** The activated coalition converges on the Global Workspace blackboard. Winning pathways are reinforced (*"neurons that fire together wire together"*), while unused synapses decay during sleep cycles (`sleep_prune`).

### Layer 4 — Autonomous Lifecycle & Immune System
- **Neurogenesis:** `aiep-scout` + `aiep-queen` hatch new neurons for unseen macOS apps and CLI tools.
- **Sleep & Drills:** `aiep-coach` + `aiep-dream` run autonomous exams, retrain `.mai` weights, prune weak synapses, and promote proven `probation` drones to `active`.
- **Immune System:** `aiep-guard` + `swarm.lock.json` SHA-256 pinning + `probation` maturity protect the hive from corrupted or rogue neurons.
- **Distributed Body:** `aiep-mesh` connects multiple Macs/Linux/Windows machines on a LAN so specialized clusters cooperate like linked hemispheres.

## Scaling Path
- **Phase 1 (Implemented Now — `crates/aiep-hive`):** 256-dim pure-Rust Vector Thalamus over all core specialists + hatched drones + memory engrams, persistent Hebbian `synapses.json`, 3-wave Global Workspace `think` loop, and `sleep_prune`.
- **Phase 2 (10K+ Neurons):** Hierarchical HNSW vector index + memory-mapped `.mai` weight shards.
- **Phase 3 (1M+ Neurons — True Pinhead Brain):** Sharded multi-machine HNSW across `aiep-mesh` LAN nodes + asynchronous event-driven spiking waves over `aiep-events`.
