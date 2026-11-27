# SetuCode Python -> Rust Parity Audit Checklist

This document maps all features from SetuCode's Python implementation to their Rust architecture equivalents in SetuCode-RS.

| Python Feature | Python Source | Rust Target Module | Task ID | Parity Status |
| :--- | :--- | :--- | :--- | :--- |
| **Agent Loop State Machine** | `app/agent/loop.py` | `setu-core::agent_loop` | P0-T5, P2-T1 | In Progress |
| **Agent State & Tracking** | `app/agent/state.py` | `setu-core::agent_loop` | P2-T1 | In Progress |
| **Layered Settings** | `app/config/settings.py` | `setu-core::config` | P0-T3 | Completed |
| **Event Bus & Event Types** | `app/events/bus.py`, `events.py` | `setu-protocol`, `setu-core::bus` | P0-T2, P2-T2 | Core Types Done |
| **Anthropic Provider** | `app/providers/anthropic.py` | `setu-core::providers::anthropic` | P0-T5, P1-T2 | In Progress |
| **OpenAI Responses Provider** | `app/providers/openai.py` | `setu-core::providers::openai` | P1-T3 | Planned |
| **Google Gemini Provider** | `app/providers/gemini.py` | `setu-core::providers::gemini` | P1-T4 | Planned |
| **Context Prefix Cache** | `app/context/prefix_cache.py`| `setu-core::context::prompt` | P1-T6 | Planned |
| **Context Compaction** | `app/context/compaction.py` | `setu-core::context::compact` | P4-T3 | Planned |
| **Output Truncation & Spilling**| `app/context/manager.py` | `setu-core::context::truncate` | P4-T1 | Planned |
| **Backward Walk Prune** | `app/context/budget.py` | `setu-core::context::prune` | P4-T2 | Planned |
| **Tool Registry** | `app/tools/registry.py` | `setu-core::tools::ToolRegistry` | P0-T5, P2-T3 | In Progress |
| **File Read & ReadState** | `app/tools/read_file.py` | `setu-core::tools::read`, `edit::state` | P1-T7 | In Progress |
| **File Edit & Matchers** | `app/tools/edit_file.py` | `setu-core::edit` (5-level cascade) | P1-T8 | In Progress |
| **V4A Patch Tool** | New feature | `setu-core::edit::v4a` | P1-T9 | Planned |
| **Command Execution & PTY** | `app/tools/run_command.py` | `setu-core::tools::shell` | P3-T7 | Planned |
| **Search (Glob & Grep)** | `app/tools/search_files.py`| `setu-core::tools::search` | P4-T8 | Planned |
| **File Directory Listing** | `app/tools/list_directory.py`| `setu-core::tools::read` | P1-T7 | In Progress |
| **File Movement / Rename** | `app/tools/move_file.py` | `setu-core::tools::edit` | P1-T8 | In Progress |
| **File Write** | `app/tools/write_file.py` | `setu-core::tools::edit` | P1-T8 | In Progress |
| **Permissions & Policy** | `app/permissions/policy.py`| `setu-core::policy` | P3-T1, P3-T3 | Planned |
| **Sandboxing & Isolation** | `app/permissions/sandbox.py`| `setu-sandbox` (bwrap, landlock)| P3-T4 | Planned |
| **Memory System & Wiki** | `app/memory/manager.py` | `setu-core::memory` | P4-T7 | Planned |
| **Subagents Execution** | `app/subagents/manager.py` | `setu-core::subagents` | P4-T4 | Planned |
| **Plan Mode & Tools** | `app/plan/manager.py` | `setu-core::tools::plan` | P1-T6 | Planned |
| **Skills & Rules System** | `app/skills/manager.py` | `setu-core::skills` | P4-T5 | Planned |
| **Shadow Git Snapshots** | New feature | `setu-core::shadowgit` | P2-T8 | Planned |
| **Terminal UI (Ratatui)** | `dashboard/` | `setu-tui` (DEC 2026 sync output) | P2-T9 | Planned |
| **Headless CI Exec** | New CLI | `setu-cli::exec` | P2-T10 | In Progress |
| **Statistical Eval Harness**| New CLI | `setu-cli::eval` | P4-T9 | Planned |
