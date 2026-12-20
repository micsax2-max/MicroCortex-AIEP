# `aiep-swarm` — Comprehensive User & Power-User Guide

Welcome to your local-first, self-growing AI colony (**33 core specialists**, **hatched app & CLI drones**, and a **1,000,010-neuron Pinhead Brain**).

---

## 1. Four Ways to Control Your Colony

| Method | How to Use It | Best For |
|---|---|---|
| **Floating HUD Widget** | Press **`⌥Space`** anywhere on macOS (`SwarmWidget.app`) | Instant everyday commands (~5 ms) |
| **Hands-Free Voice** | Click **`Swarm → Hands-Free Voice (Hey Swarm)`** or **`🎤`** in the HUD, then say **"Hey Swarm, ..."** | Talking to your Mac without touching the keyboard |
| **Colony Control Centre** | Click **`Swarm → Open Control Centre`** (`http://127.0.0.1:7420/`) | Live Activity-vs-Uptime graph, telemetry, safety pins, promote/demote/quarantine |
| **Terminal CLI** | `swarm-host --config swarm.example.json run "<prompt>"` | Scripting, batch jobs, and `--dry-run` / `--json` inspection |

> **Tip:** Whenever you add new engines or rebuild binaries, click **`Swarm → Restart Control Centre`** in the menu bar so the live server picks up the changes.

---

## 2. Everyday Specialists & Example Prompts

### Files, Apps & OS Control
- **Find & Open (`find` + `open` + `fs`):**
  - `find aurora_peaks.png`
  - `open file aurora_peaks.png` *(auto-chains `find` → `open`)*
  - `find Gemini_Generated_Image and open it`
  - `find report.pdf and copy it to Desktop` *(supports `Desktop`, `Downloads`, `Documents`, `Pictures`, or any path)*
  - `list files in ~/Desktop`
- **System Settings (`settings`):**
  - `enable dark mode` / `turn off dark mode`
  - `set volume to 40` / `mute`
  - `show system info` (`sys`)
- **Windows & Processes (`wm` + `proc`):**
  - `list open windows`
  - `list running processes`
- **Spell Checker (`spell`):**
  - `check spelling: teh quik brown fox`

### Web, Research & Messenger AI
- **Web Search (`web`):**
  - `google how ant colonies cooperate`
  - `search wikipedia stigmergy`
  - `search youtube rust async tutorial`
- **Web-to-Document Clipper (`clip`):**
  - `lift this page into a new document`
  - `lift how ant colonies cooperate into a new document`
- **Messenger AI (`ask` — Escalates to Frontier AIs):**
  - `ask gemini how quantum tunneling works`
  - `ask chatgpt why do ant colonies use stigmergy`
  - `ask claude explain Rust lifetimes simply`
  - `ask perplexity latest local AI news`
  - *(Uses `GEMINI_API_KEY` / `OPENAI_API_KEY` / `ANTHROPIC_API_KEY` / local Ollama automatically if set, or opens the browser with your prompt pre-filled & copied to clipboard!)*
- **Breadcrumb Memory (`mem`):**
  - `remember my studio IP is 192.168.1.42`
  - `recall studio IP`

### Creative & Music Specialists
- **Pixelmator Pro (`pixelmator` — native AppleScript):**
  - `pixelmator status`
  - `remove background in pixelmator pro`
  - `upscale image in pixelmator pro` *(300% ML Super Resolution)*
  - `enhance photo in pixelmator pro` / `denoise image in pixelmator pro`
  - `resize image to 1920x1080 in pixelmator`
  - `export pixelmator image as webp for web to ~/Desktop/hero.webp`
- **PhotoCraft AI (`pcai` 3-voter quorum + `pcai_10m`):**
  - `@pcai {"cmd":"info"}`
- **Music & Audio (`wuerfel`, `wuerfel_piano`, `violin`, `violin_live`, `violin_full`, `conductor`):**
  - Direct AIEP targeting: `@wuerfel {"cmd":"info"}` · `@violin {"cmd":"info"}`

---

## 3. Growing, Teaching & Automating Your Colony

Your colony can discover new software on its own, hatch new micro-AIs, teach them, and coach them hands-free:

### Queen Ant (`queen`) — Hatch Drones on Demand
- `discover scriptable apps` *(scans macOS for `.sdef` apps)*
- `hatch an ai for Music` *(inspects `.sdef`, writes `dna.json`, trains `~140 KB` `.mai` in ~3 seconds, registers in `probation`)*
- `list drones`
- `retire drone <name>`

### Scout Ant (`scout`) — Autonomous OS & CLI Forager
- `scout scan` *(lists unintegrated macOS apps)*
- `scout and hatch 3 new drones` *(hatches, trains, and safely `dry_run`-tests 3 apps)*
- `scout and integrate all apps` *(onboards every scriptable macOS app)*
- `scout cli` *(discovers installed CLI tools: `git`, `ffmpeg`, `brew`, `python3`, `sips`, `cargo`, `jq`, etc.)*
- `scout and hatch 5 cli drones` *(safe direct-argv CLI drones — zero shell invocation)*
- `test drone git` *(runs Colony Guard + AIEP conformance + all-action dry-run suite)*

### Colony Teacher (`teach`) — Researches Facts & Teaches Drones
- `research Pixelmator Pro` *(extracts `.sdef` + memory + Wikipedia summary → stores in `memory.jsonl`)*
- `teach notes` *(enriches `dna.json` phrases, expands `.tsv`, retrains `.mai`)*
- `teach notes that 'jot a memo' means new_note` *(teaches a custom phrase)*
- `teach all drones` *(runs a curriculum across hatched drones)*

### Autonomous Drone Coach (`coach`) — Hands-Free Self-Improvement
- `eval git` *(grades a drone on a synthetic natural-language exam)*
- `coach git` *(measures baseline %, repairs every missed phrase, retrains `.mai`, re-evaluates to 100%, auto-graduates `probation` → `active`)*
- `start autonomous drone coaching` *(starts a low-CPU background worker that drills & improves drones every 5 minutes without human input)*
- `coach status` *(shows daemon state & every drone's exam score)*
- `coach stop` *(pauses the background coach)*

### Colony Nurse / Dreamer (`dream`) — Idle Maintenance & Graduation
- `dream status` *(shows macOS idle time, `probation` vs `active` drones, recent audit failures)*
- `dream now` *(reviews failed logs, deduplicates flywheel logs, verifies & promotes proven `probation` drones to `active`)*
- `deep dream and tighten models` *(also retrains & tightens `.mai` models)*
- `review failed logs`

### Voice / Ear (`voice`)
- `voice status`
- `say hello from the colony`
- `list voices`
- `set wake word to hey colony`
- `change voice to Daniel`
- `stop speaking`

---

## 4. The Pinhead Brain (`hive` — 1,000,010 Neurons)

Your `aiep-hive` specialist runs a pure-Rust, 4-byte `u32` HNSW Vector Thalamus (`int8` quantized, ~431 MB RAM for 1M neurons) with Hebbian synaptic wiring:

- `brain stats` *(total neurons, core vs drones vs cortex shards, HNSW layers, RAM, synapse count)*
- `hive think <any complex goal>` *(sub-millisecond multi-wave sensory firing + spreading activation + Hebbian reinforcement)*
- `benchmark hive` *(live HNSW vs brute-force speed & sparsity benchmark)*
- `show synapses` *(strongest learned neural pathways)*
- `wire pixelmator to open` *(manually strengthen a synaptic pathway)*
- `grow cortex 100000` *(supports shorthand like `50k`, `500k`, `1m`)*
- `sleep prune synapses` *(decays & prunes weak unused synapses)*
- `hive reindex` *(resets index back to just your real core specialists + hatched drones)*

---

## 5. Multi-Machine Colony Sync & LAN Federation (`mesh`)

Link Macs, Linux, and Windows machines on the same Wi-Fi/LAN to share learned drones safely and delegate tasks:

### Step 1 — Start Control Centre in LAN Mode on a Peer Machine
```bash
swarm-ui --config swarm.example.json --lan --token my-colony-secret
```

### Step 2 — Connect & Collaborate From This Mac
- `mesh add studio-mac http://192.168.1.42:7420 my-colony-secret`
- `mesh ping` *(checks online status, OS, uptime, and drone count of every peer)*
- `sync git from studio-mac` *(pulls a peer's learned drone, verifies SHA-256 + Colony Guard, installs in **`probation`**)*
- `delegate to studio-mac: dream status` *(runs a command on the peer machine)*
- `mesh fanout dream status` *(broadcasts to all LAN peers and aggregates their results)*
- **Offline Sync (AirDrop / USB):**
  - `export drone git` *(creates SHA-256 verified `bundles/git.drone.json`)*
  - `adopt bundle ~/Desktop/git.drone.json` *(verifies hash + Colony Guard + installs in `probation`)*

---

## 6. Colony Safety & Immune System

Your colony is built with defense-in-depth so rogue or malfunctioning AIs cannot harm your system:
1. **SHA-256 Nestmate Pinning (`swarm.lock.json`):** Every core engine's binary and `.mai` model is hashed and verified before loading. Run **`Pin SHA-256`** / **`Verify Nestmates`** in Control Centre (or `swarm-host safety pin`).
2. **Maturity Tiers (`shadow` → `probation` → `active`):** Every newly hatched or cross-machine adopted drone starts in **`probation`** — read-only commands auto-run, while writes require confirmation until promoted.
3. **Colony Guard (`aiep-guard` + `validate_dna`):** Blocks shell escapes (`do shell script`, `rm -rf`, `sudo`, `curl`, `bash`/`sh`) in drone DNA, scans files/directories, and audits macOS LaunchAgents (`@guard {"cmd":"audit_persistence"}`).
4. **Colony Medic (`aiep-medic`):** Automatically steps in when a file lookup or open fails, searches fuzzy matches & memory, and stores working fixes.
5. **Emergency HALT:** Click **`Swarm → Emergency HALT`** in the menu bar (or in Control Centre) to freeze all swarm execution instantly; click **`Resume Colony`** when ready.

---

## 7. Power-User Tips & Shortcuts

- **Target a Specific Specialist Directly:** Prefix any prompt with `@<name>` + JSON:
  - `@find {"cmd":"nl","text":"aurora_peaks.png"}`
  - `@hive {"cmd":"benchmark","queries":20,"top_k":5}`
  - `@notes/notes {"cmd":"actions"}`
- **Safe Previews:** Check **`Dry run`** in the `⌥Space` HUD or Control Centre to see exact routing & generated AppleScript/CLI commands without executing them.
- **macOS Permissions (One-Time):**
  - *Automation:* First time `pixelmator` or a macOS app drone controls an app, click **Allow**.
  - *Microphone & Speech Recognition:* First time you click **`🎤`** in `SwarmWidget.app`, click **Allow** for on-device `"Hey Swarm"` listening.
- **Backing Up / Moving to Another Computer:** Copy `aiep-swarm/`, `aiep/`, `ai_train/micro-ai/`, and `~/.config/aiep-swarm/` (skip `target/` and optionally skip `data/thalamus.hnsw.bin` to keep the backup under 250 MB — regenerate 1M neurons in 29s with `grow cortex 1m`).
