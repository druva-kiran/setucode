//! UI rendering and terminal presentation matching the SetuCode styling.
#![forbid(unsafe_code)]

use crate::config::AppConfig;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

pub fn get_git_branch(workspace: &Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(workspace)
        .output()
        .ok()?;
    if output.status.success() {
        let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !branch.is_empty() {
            return Some(branch);
        }
    }
    None
}

/// Print the welcoming banner with full styling, model, endpoint, workspace, and git branch.
pub fn print_welcome_banner(
    cfg: &AppConfig,
    skills_count: usize,
    tools_count: usize,
    git_branch: Option<&str>,
) {
    let term_width = crossterm::terminal::size()
        .map(|(w, _)| (w as usize).min(90))
        .unwrap_or(80);
    let inner_width = term_width.saturating_sub(4).max(60);

    let title = " ✦ Welcome ✦ ";
    let top_border_len = inner_width.saturating_sub(title.len() + 2);
    let left_dashes = "─".repeat(top_border_len / 2);
    let right_dashes = "─".repeat(top_border_len.saturating_sub(top_border_len / 2));

    println!();
    println!(
        "\x1b[36m  ╭─{}\x1b[1;36m{}\x1b[0m\x1b[36m{}─╮\x1b[0m",
        left_dashes, title, right_dashes
    );

    let print_row = |styled_prefix: &str, text: &str, display_len: usize| {
        let spaces = " ".repeat(inner_width.saturating_sub(display_len + 2));
        println!(
            "\x1b[36m  │\x1b[0m  {}{}{}\x1b[36m│\x1b[0m",
            styled_prefix, text, spaces
        );
    };

    let title_line = "⚡ SetuCode v0.1.0 — Autonomous AI Coding Assistant";
    print_row("\x1b[1;37m", title_line, title_line.len());
    println!(
        "\x1b[36m  │\x1b[0m{}\x1b[36m│\x1b[0m",
        " ".repeat(inner_width)
    );

    let prov_display = format!("🤖 Provider  : {}", cfg.provider);
    print_row(
        "\x1b[1m🤖 Provider\x1b[0m  : \x1b[1;36m",
        &format!("{}\x1b[0m", cfg.provider),
        prov_display.len(),
    );

    let model_display = format!("⚡ Model     : {}", cfg.model);
    print_row(
        "\x1b[1m⚡ Model\x1b[0m     : \x1b[1;37m",
        &format!("{}\x1b[0m", cfg.model),
        model_display.len(),
    );

    if let Some(ref ep) = cfg.endpoint {
        let ep_display = format!("🌐 Endpoint  : {}", ep);
        print_row(
            "\x1b[1m🌐 Endpoint\x1b[0m  : \x1b[2;37m",
            &format!("{}\x1b[0m", ep),
            ep_display.len(),
        );
    }

    let ws_str = cfg.workspace.display().to_string();
    let ws_display = format!("📁 Workspace : {}", ws_str);
    print_row(
        "\x1b[1m📁 Workspace\x1b[0m : \x1b[2;37m",
        &format!("{}\x1b[0m", ws_str),
        ws_display.len(),
    );

    if let Some(branch) = git_branch {
        let git_display = format!("🌿 Git       : {}", branch);
        print_row(
            "\x1b[1m🌿 Git\x1b[0m       : \x1b[1;32m",
            &format!("{}\x1b[0m", branch),
            git_display.len(),
        );
    }

    let meta_str = format!(
        "🧩 Skills: {} available  │  ⚙ Tools: {} loaded",
        skills_count, tools_count
    );
    print_row(
        "\x1b[2;37m",
        &format!("{}\x1b[0m", meta_str),
        meta_str.len(),
    );

    println!(
        "\x1b[36m  ╰─{}─╯\x1b[0m",
        "─".repeat(inner_width.saturating_sub(2))
    );
    println!(
        "  \x1b[2;37mCommands: \x1b[1;36m/model\x1b[0m \x1b[1;36m/config\x1b[0m \x1b[1;36m/setup\x1b[0m \x1b[1;36m/mode\x1b[0m \x1b[1;36m/skills\x1b[0m \x1b[1;36m/help\x1b[0m \x1b[1;36m/exit\x1b[0m\x1b[2;37m (Type '/' for commands)\x1b[0m\n"
    );
}

/// Format human-friendly tool action name and target.
pub fn format_tool_action(name: &str, args: &serde_json::Value) -> (String, String) {
    let path = args
        .get("path")
        .or_else(|| args.get("source"))
        .or_else(|| args.get("destination"))
        .or_else(|| args.get("query"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    match name {
        "read_file" => {
            let start = args.get("start_line").and_then(|v| v.as_u64());
            let end = args.get("end_line").and_then(|v| v.as_u64());
            let lines = match (start, end) {
                (Some(s), Some(e)) => format!(" (L{}-L{})", s, e),
                (Some(s), None) => format!(" (from L{})", s),
                _ => String::new(),
            };
            ("Read".into(), format!("{}{}", path, lines))
        }
        "write_file" => {
            let size = args
                .get("content")
                .and_then(|v| v.as_str())
                .map(|s| s.len())
                .unwrap_or(0);
            ("Write".into(), format!("{} ({} bytes)", path, size))
        }
        "edit_file" => ("Edit".into(), path.to_string()),
        "move_file" => {
            let dest = args
                .get("destination")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            ("Move".into(), format!("{} → {}", path, dest))
        }
        "list_directory" => (
            "Explore".into(),
            if path.is_empty() {
                ".".into()
            } else {
                path.into()
            },
        ),
        "search_files" => {
            let q = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            ("Search".into(), format!("\"{}\"", q))
        }
        "run_command" => {
            let cmd = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
            let truncated = if cmd.len() > 60 {
                format!("{}…", &cmd[..60])
            } else {
                cmd.to_string()
            };
            ("Run".into(), truncated)
        }
        "create_plan" => ("Plan".into(), "Create task plan".into()),
        "update_plan_task" => {
            let tid = args.get("task_id").and_then(|v| v.as_str()).unwrap_or("?");
            let st = args.get("status").and_then(|v| v.as_str()).unwrap_or("");
            ("Plan".into(), format!("Task #{} → {}", tid, st))
        }
        _ => (name.into(), path.to_string()),
    }
}

pub fn print_tool_start(action: &str, target: &str) {
    let target_str = if target.is_empty() {
        String::new()
    } else {
        format!(" \x1b[37m{}\x1b[0m", target)
    };
    println!(
        "  \x1b[36m╭─\x1b[0m \x1b[1;36m⚙ {}\x1b[0m{}",
        action, target_str
    );
}

pub fn print_tool_done(action: &str, elapsed_ms: u128, error: Option<&str>) {
    let dur = format!(" \x1b[33m({}ms)\x1b[0m", elapsed_ms);
    if let Some(err) = error {
        println!(
            "  \x1b[31m╰─\x1b[0m \x1b[1;31m✗ {} failed:\x1b[0m \x1b[31m{}\x1b[0m{}",
            action, err, dur
        );
    } else {
        println!(
            "  \x1b[32m╰─\x1b[0m \x1b[2;32m✓ {} completed\x1b[0m{}",
            action, dur
        );
    }
}

pub fn print_thinking() {
    println!("  \x1b[2;36m⚡ Thinking...\x1b[0m");
}

pub fn print_prompt(mode: &str) {
    print!("  \x1b[1;36m[{}]\x1b[0m \x1b[1;36m❯\x1b[0m ", mode);
    let _ = io::stdout().flush();
}

/// Render response in an elegant bordered panel with elapsed time and model name.
pub fn print_response_panel(text: &str, elapsed: Option<Duration>, model: &str) {
    if text.trim().is_empty() {
        return;
    }

    let term_width = crossterm::terminal::size()
        .map(|(w, _)| (w as usize).min(100))
        .unwrap_or(80);
    let inner_width = term_width.saturating_sub(4).max(60);

    let stats_str = match elapsed {
        Some(d) => format!(" (⏱ {:.1}s │ ⚡ {}) ", d.as_secs_f64(), model),
        None => format!(" (⚡ {}) ", model),
    };

    let title_prefix = "╭─ SetuCode ";
    let top_dashes = inner_width.saturating_sub(title_prefix.len() + stats_str.len() + 2);
    let dashes_str = "─".repeat(top_dashes);

    println!();
    println!(
        "\x1b[36m  {}{}\x1b[2;37m{}\x1b[0m\x1b[36m─╮\x1b[0m",
        title_prefix, dashes_str, stats_str
    );

    for line in text.lines() {
        println!("\x1b[36m  │\x1b[0m  {}", line);
    }

    println!(
        "\x1b[36m  ╰─{}─╯\x1b[0m",
        "─".repeat(inner_width.saturating_sub(2))
    );
    println!();
}
