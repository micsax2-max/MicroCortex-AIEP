# Installation Guide — MicroCortex AIEP (`microcortex-aiep`)

This guide walks through installing, building, configuring, and running **MicroCortex AIEP** on a fresh machine (macOS Apple Silicon / Intel, or Linux/Windows for headless CLI + Control Centre).

---

## 1. Prerequisites

- **Rust toolchain** (`1.78+` recommended): install via [rustup.rs](https://rustup.rs/).
- **Git** (for cloning the repository).
- **macOS (optional, for native desktop features):**
  - Xcode Command Line Tools (`xcode-select --install`) to compile `apps/swarm-widget/SwarmWidget.app` with `swiftc`.
  - macOS 13+ for on-device `SFSpeechRecognizer` wake-word and live dictation.

> **Platform support:** The Rust core (`swarm-host`, `swarm-ui`, `aiep-hive`, `aiep-plan`, `aiep-fs`, `aiep-spell`, `aiep-mem`, `aiep-mesh`, `aiep-coach`, etc.) is cross-platform. macOS-specific specialists (`aiep-pixelmator`, `aiep-wm`, `aiep-voice`, `SwarmWidget.app`, `.sdef` app hatching) gracefully degrade or can be disabled in `swarm.json` on Linux/Windows.

---

## 2. Self-Contained Dependencies (`vendor/`)

`aiep-core` (`vendor/aiep`) and `micro-ai` (`vendor/micro-ai`) are bundled directly inside this repository, so **no external repositories or extra downloads are required** — just clone/download and build.

---

## 3. Build the Workspace

From inside `microcortex-aiep/`:

```bash
# Build all 29 workspace crates in release mode
cargo build --release

# Run the unit & AIEP v0.2 conformance test suite
cargo test
```

Compiled binaries are placed in `target/release/` (or your custom `CARGO_TARGET_DIR` if set).

---

## 4. Configure `swarm.json`

Copy the example manifest (already configured to use `./target/release/`):

```bash
cp swarm.example.json swarm.json
```

> **Note:** On Linux/Windows, set `"enabled": false` on macOS-only engines (`pixelmator`, `wm`, `voice`) if you don't need them.

---

## 5. Models (`.mai` Q8 Weights)

Quantized `*_q8.mai` models in `models/` are small (~130 KB – 5.3 MB each) and ready to run immediately.

If you want to **retrain any specialist from scratch** (or train on custom data), use the built-in flywheel:

```bash
# Example: generate training data and train the Task-Splitter specialist
cargo run -p aiep-plan --example gen_plan_data -- data/plan_data.tsv 1500
./target/release/swarm-host --config swarm.json flywheel train plan \
  --data data/plan_data.tsv --preset nano --steps 900

# Example: retrain the 5.5M Intent Translator router model
cargo run -p swarm-host --example gen_intent_data -- data/intent_data.tsv 12000
```

---

## 6. Pin & Verify the Colony Lockfile

Before running, pin SHA-256 hashes of all specialist binaries and models into `swarm.lock.json`:

```bash
./target/release/swarm-host --config swarm.json safety pin
./target/release/swarm-host --config swarm.json safety verify
```

You should see `[OK]` for every enabled engine.

---

## 7. Initialize the 1M-Neuron Pinhead Brain (`aiep-hive`)

The HNSW index file (`data/thalamus.hnsw.bin`, ~450 MB) is intentionally excluded from Git so the repo stays lightweight. Generate it locally in seconds:

```bash
# Index all active core engines and drones
./target/release/swarm-host --config swarm.json run "hive reindex"

# Grow the sparse cortex to 1,000,000 neurons (~431 MB RAM)
./target/release/swarm-host --config swarm.json run "grow cortex 1000000"

# Benchmark HNSW vs brute-force latency
./target/release/swarm-host --config swarm.json run "benchmark hive"
```

---

## 8. Hatch Local Apps & CLI Drones (Optional)

Let the Scout & Queen automatically discover and hatch micro-AI drones for the apps and CLI tools installed on *your* machine:

```bash
# Discover & hatch macOS scriptable apps (.sdef) + CLI developer tools
./target/release/swarm-host --config swarm.json run "scout forage"

# Autonomously exam, repair, and promote probation drones to active
./target/release/swarm-host --config swarm.json run "coach all"
```

---

## 9. Launch the Control Centre & macOS Widget

### Browser Control Centre (`swarm-ui`)

```bash
./target/release/swarm-ui --config swarm.json --port 7420
```

Open **http://127.0.0.1:7420** in your browser.

### Native macOS Widget (`SwarmWidget.app`)

```bash
bash apps/swarm-widget/build.sh
open apps/swarm-widget/SwarmWidget.app
```

**macOS Permissions (first run):**
Grant the following in **System Settings → Privacy & Security** when prompted:
- **Accessibility** — for the global `⌥Space` hotkey and paste (`⌘V`) support.
- **Automation** — for Finder, System Events, Notes, Music, and Pixelmator Pro control.
- **Microphone** & **Speech Recognition** — for `"Hey Swarm"` wake-word listening and `🎙` Live Dictation.

---

## 10. Multi-Machine LAN Cluster Setup (`aiep-mesh`)

To connect multiple machines on the same network (for sharing hatched drones or distributing work):

1. On **Machine B** (worker/peer), start Control Centre in LAN mode with a shared bearer token:
   ```bash
   ./target/release/swarm-ui --config swarm.json --port 7420 --lan --token "your-secret-token"
   ```
2. On **Machine A**, register Machine B as a peer:
   ```bash
   ./target/release/swarm-host --config swarm.json run \
     "add peer lab-node-2 http://192.168.1.50:7420 token your-secret-token"
   ```
3. Verify connectivity and sync/delegate:
   ```bash
   ./target/release/swarm-host --config swarm.json run "ping peers"
   ./target/release/swarm-host --config swarm.json run "delegate to lab-node-2: brain stats"
   ```

---

## 11. Troubleshooting

| Issue | Fix |
| :--- | :--- |
| `cargo build` fails looking for `aiep` or `micro-ai` | Verify the sibling directory layout in Section 2 or update `path = ...` in `crates/*/Cargo.toml`. |
| `safety verify` reports `mismatch` after rebuilding | Re-run `swarm-host --config swarm.json safety pin` whenever you recompile binaries or retrain models. |
| `osascript` returns `-1743` (Not authorized) | Grant Automation permission in **System Settings → Privacy & Security → Automation**. |
| `SwarmWidget.app` doesn't pick up newly compiled binaries | Quit `SwarmWidget.app` from the menu bar and reopen it so it restarts the embedded `swarm-ui` server. |
| Port `7420` already in use | Pass `--port 7421` to `swarm-ui`, or stop any previous `swarm-ui` process (`pkill swarm-ui`). |
