# SetuCode (SetuCode-RS)

A high-performance, autonomous AI coding agent written in native Rust. Built to help you inspect, write, test, and fix code with sandbox isolation, workspace policy enforcement, and seamless custom endpoint support.

---

## Table of Contents
- [What is SetuCode?](#what-is-setucode)
- [Key Features](#key-features)
- [Architecture & Crates](#architecture--crates)
- [Setup & Installation](#setup--installation)
- [How to Run](#how-to-run)
- [Configuration & Custom Endpoints](#configuration--custom-endpoints)
- [Slash Commands](#slash-commands)
- [Running Tests & Linting](#running-tests--linting)
- [Project Structure](#project-structure)

---

## What is SetuCode?

SetuCode is an autonomous software engineering assistant built from the ground up in Rust (2024 edition). It operates in your terminal, executes tools inside an isolated workspace sandbox, tracks filesystem changes with ShadowGit snapshots, catches compiler or test errors in a self-healing loop, and streams rich, real-time activity trees.

---

## Key Features

- **Blazing Fast Native Rust**: Minimal memory footprint, single static binary, no Python runtime requirements.
- **Provider Agnostic & Custom Endpoints**: Native streaming support for Anthropic Claude, OpenAI, Google Gemini, and generic OpenAI-compatible local/remote servers (Ollama, LMStudio, vLLM, OpenRouter).
- **Workspace Sandbox Isolation**: Strict path confinement preventing read/write outside the designated workspace root.
- **ShadowGit Micro-Snapshots**: Zero-friction automatic change rollback and branch-isolated working trees.
- **Autonomous Self-Correction**: Captures compiler output, test exit codes, and stack traces to autonomously diagnose and heal code.
- **Rich Interactive TUI**: Cyan rounded borders, live activity trees (`╭─ ⚙ Tool` / `╰─ ✓ Done`), token and timing metrics, and non-blocking input handling.
- **Dynamic Skills & Instructions**: Discovers and loads `SKILL.md` modules from `.agents/skills`, `skills/`, and `.setucode/skills`.

---

## Architecture & Crates

SetuCode is organized as a modular Rust workspace:

| Crate | Purpose |
|---|---|
| `setu-core` | Agent core: ReAct turn loop, providers (OpenAI, Anthropic, Gemini), tools, policy engine, skills, and shadow git |
| `setu-cli` | Interactive TUI REPL, configuration manager, live event renderer, and CLI dispatcher |
| `setu-protocol` | Core domain event and message types |
| `setu-sandbox` | Process execution sandbox and workspace boundary security |
| `setu-tui` | Terminal user interface widgets and event loop integration |

---

## Setup & Installation

### Prerequisites

- [Rust](https://rustup.rs/) (stable toolchain, 2024 edition compatible)
- Git

### Build from Source

```bash
git clone https://github.com/druva-kiran/setucode.git
cd setucode
cargo build --release
```

The optimized binary is located at `./target/release/setucode`.

---

## How to Run

### Interactive REPL

Launch the interactive REPL with live streaming activity:

```bash
# Via cargo
cargo run -- run

# Or via release binary
./target/release/setucode run
```

### Direct Task Execution

Run a single command or question non-interactively:

```bash
./target/release/setucode "Inspect src/main.rs and run tests"
```

---

## Configuration & Custom Endpoints

SetuCode loads and updates `.env` automatically in your workspace root.

### View Current Configuration
```bash
./target/release/setucode config
```

### Switch Custom Base URL & Model
```bash
# Ollama
./target/release/setucode config --endpoint http://localhost:11434/v1 --model llama3.2

# OpenRouter
./target/release/setucode config --endpoint https://openrouter.ai/api/v1 --model anthropic/claude-3.5-sonnet

# LMStudio
./target/release/setucode config --endpoint http://localhost:1234/v1 --model mistral-7b-instruct
```

### Interactive Setup Wizard
```bash
./target/release/setucode setup
# or
./target/release/setucode config --setup
```

---

## Slash Commands

Within the interactive REPL session, use slash commands to inspect or adjust settings on the fly:

- `/config` — Display active configuration, endpoints, models, and workspace
- `/setup` — Launch interactive configuration wizard mid-session
- `/model [name]` — View or dynamically switch active LLM model
- `/endpoint [url]` — View or switch custom base URL
- `/provider [name]` — View or switch provider (`openai`, `claude`, `gemini`, `ollama`)
- `/skills` — List discovered skills and active capabilities
- `/mode [manual|accept_edits|auto]` — Switch execution permission mode
- `/clear` — Clear terminal screen
- `/help` — Display command cheat sheet
- `/exit` or `/quit` — Exit the REPL session

---

## Running Tests & Linting

```bash
# Run all workspace unit and integration tests (66+ tests)
cargo test

# Check code formatting
cargo fmt --check

# Run Clippy with warnings treated as errors
cargo clippy --all-targets -- -D warnings
```

---

## Project Structure

```text
setucode/
├── Cargo.toml               # Workspace configuration
├── deny.toml                # License and advisory policies
├── rust-toolchain.toml      # Pinned stable Rust toolchain
├── .env.example             # Template environment configuration
├── crates/
│   ├── setu-core/           # Agent loop, providers, tools, skills, policy
│   ├── setu-cli/            # REPL, TUI renderer, config & setup CLI
│   ├── setu-protocol/       # Wire protocols, events, schemas
│   ├── setu-sandbox/        # Filesystem isolation & process guards
│   └── setu-tui/            # Terminal user interface components
├── docs/                    # Parity benchmarks and design docs
└── fixtures/golden/         # Replay eval test fixtures
```
