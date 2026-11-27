//! Fast post-edit CLI diagnostics hook (P4-T8).
use std::path::Path;
use std::time::Duration;

pub struct DiagnosticsRunner;

impl DiagnosticsRunner {
    /// Detect project toolchain and run fast diagnostic check (< 2s).
    pub async fn run_fast_diagnostics(repo_root: &Path) -> Option<String> {
        let (cmd, args): (&str, &[&str]) = if repo_root.join("Cargo.toml").exists() {
            ("cargo", &["check", "--message-format=short", "--quiet"])
        } else if repo_root.join("pyproject.toml").exists() || repo_root.join("ruff.toml").exists()
        {
            ("ruff", &["check", "."])
        } else if repo_root.join("package.json").exists() {
            ("tsc", &["--noEmit"])
        } else if repo_root.join("go.mod").exists() {
            ("go", &["vet", "./..."])
        } else {
            return None;
        };

        let mut command = tokio::process::Command::new(cmd);
        command.args(args).current_dir(repo_root).kill_on_drop(true);

        let timeout = Duration::from_secs(2);
        match tokio::time::timeout(timeout, command.output()).await {
            Ok(Ok(output)) => {
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let mut combined = format!("{}{}", stdout, stderr);
                    if combined.len() > 2048 {
                        combined.truncate(2048);
                        combined.push_str("\n[diagnostics truncated]");
                    }
                    Some(format!(
                        "<file_diagnostics>\n{}\n</file_diagnostics>",
                        combined.trim()
                    ))
                } else {
                    None
                }
            }
            Ok(Err(_)) | Err(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_diagnostics_detection_rust() {
        let dir = tempdir().unwrap();
        let repo = dir.path();
        std::fs::write(repo.join("Cargo.toml"), "[package]\nname = \"test\"\n").unwrap();

        let diag = DiagnosticsRunner::run_fast_diagnostics(repo).await;
        let _ = diag;
    }
}
