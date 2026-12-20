# Contributing to MicroCortex AIEP (`microcortex-aiep`)

We welcome contributions from **universities, AI research labs, systems engineers, and hobbyists**! Whether you want to scale `aiep-hive` toward 1B+ distributed neurons, port specialists to Linux/Windows, or add a new AIEP v0.2 micro-specialist, this guide will help you get started.

---

## High-Impact Research & Engineering Tracks

1. **Scaling `aiep-hive` to 10M → 1B+ Neurons (Academic / Cluster Track):**
   - Distributed HNSW sharding across `aiep-mesh` LAN/cluster nodes.
   - Product Quantization (PQ) or Binary Quantization for 256-dim embeddings (4×–8× memory reduction).
   - NVMe-backed / `mmap` HNSW graph traversal (DiskANN-style).
   - Multi-hop spiking / Hebbian activation across `data/synapses.json`.
2. **Cross-Platform OS Specialists:**
   - Linux (`dbus`, `wmctrl`/`swaymsg`, `pactl`, `gsettings`) and Windows (PowerShell / WinRT) backends for `aiep-settings`, `aiep-wm`, `aiep-open`, and `aiep-voice`.
3. **New AIEP v0.2 Specialists:**
   - Creative apps (Blender, GIMP, Audacity, DaVinci Resolve), scientific tools, robotics/CAD bridges, or local document pipelines.
4. **Autonomous Safety & Evaluation:**
   - Stronger anomaly detection in `aiep-guard`, adversarial prompt testing for `aiep-coach`, and formal policy verification.

---

## Adding a New AIEP v0.2 Specialist

1. Create `crates/aiep-<name>/` implementing `aiep_core::AiEngine` (see `crates/aiep-dictate` or `crates/aiep-plan` for minimal templates).
2. Add an `aiep_core::conformance::verify_engine` unit test so protocol compliance is verified automatically.
3. Add an `examples/gen_<name>_data.rs` generator for synthetic prompt → JSON training pairs.
4. Register the crate in workspace `Cargo.toml` and add an entry to `swarm.example.json`.
5. Run the test suite:
   ```bash
   cargo test -p aiep-<name> -p swarm-host
   ```

---

## Pull Request Checklist

- [ ] Code compiles cleanly (`cargo build --release`) with minimal/no new external crate dependencies.
- [ ] All unit and AIEP v0.2 conformance tests pass (`cargo test`).
- [ ] No personal file paths, API keys, tokens, or local logs (`audit.jsonl`, `swarm.json`, `data/thalamus.hnsw.bin`) are committed.
- [ ] Documentation (`README.md`, `ARCHITECTURE.md`, or `USER_GUIDE.md`) is updated if you added a new specialist or CLI flag.

---

## License

By contributing to **MicroCortex AIEP**, you agree that your contributions will be licensed under the same dual **MIT OR Apache-2.0** license as the project.
