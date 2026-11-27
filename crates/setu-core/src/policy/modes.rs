//! Permission modes and protected-path guardrails (P3-T3).
use setu_protocol::PermissionMode;
use std::path::Path;

pub struct Guardrails;

impl Guardrails {
    /// Return true if the path points to protected internal metadata (.git or .setucode).
    pub fn is_protected_path(path: &Path) -> bool {
        let path_str = path.to_string_lossy();
        path_str.starts_with(".git")
            || path_str.contains("/.git")
            || path_str.starts_with(".setucode")
            || path_str.contains("/.setucode")
    }

    /// Return true if command is a catastrophic destructive command (e.g., rm -rf /).
    pub fn is_critical_command(cmd: &str) -> bool {
        let trimmed = cmd.trim();
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        if tokens.is_empty() {
            return false;
        }

        if tokens[0] == "rm" {
            let has_recursive = tokens
                .iter()
                .any(|&t| t == "-rf" || t == "-fr" || t == "-r");
            if has_recursive {
                for &t in &tokens[1..] {
                    if t == "/" || t == "/*" || t == "~" || t == "~/" || t == "$HOME" {
                        return true;
                    }
                }
            }
        }

        false
    }

    /// Check if an action can be auto-approved under the current permission mode.
    /// Invariant: Protected paths and critical commands can NEVER be auto-approved,
    /// even in `AcceptEdits` or `BypassPermissions`.
    pub fn can_auto_approve(
        mode: PermissionMode,
        is_edit: bool,
        target_path: Option<&Path>,
        command: Option<&str>,
    ) -> bool {
        if let Some(p) = target_path
            && Self::is_protected_path(p)
        {
            return false;
        }

        if let Some(cmd) = command
            && Self::is_critical_command(cmd)
        {
            return false;
        }

        match mode {
            PermissionMode::Manual => false,
            PermissionMode::Plan => false,
            PermissionMode::AcceptEdits => is_edit,
            PermissionMode::Auto | PermissionMode::DontAsk | PermissionMode::BypassPermissions => {
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_protected_paths_blocked() {
        assert!(Guardrails::is_protected_path(Path::new(".git/HEAD")));
        assert!(Guardrails::is_protected_path(Path::new(
            "submodule/.git/config"
        )));
        assert!(Guardrails::is_protected_path(Path::new(
            ".setucode/config.toml"
        )));
        assert!(!Guardrails::is_protected_path(Path::new("src/main.rs")));

        // Invariant: protected path NEVER auto-approved even in BypassPermissions
        assert!(!Guardrails::can_auto_approve(
            PermissionMode::BypassPermissions,
            true,
            Some(Path::new(".git/hooks/pre-commit")),
            None,
        ));
    }

    #[test]
    fn test_critical_command_blocked() {
        assert!(Guardrails::is_critical_command("rm -rf /"));
        assert!(Guardrails::is_critical_command("rm -rf ~"));
        assert!(Guardrails::is_critical_command("rm -r $HOME"));
        assert!(!Guardrails::is_critical_command("rm -rf target/debug"));

        // Invariant: critical command NEVER auto-approved even in BypassPermissions
        assert!(!Guardrails::can_auto_approve(
            PermissionMode::BypassPermissions,
            false,
            None,
            Some("rm -rf /"),
        ));
    }

    #[test]
    fn test_accept_edits_mode() {
        assert!(Guardrails::can_auto_approve(
            PermissionMode::AcceptEdits,
            true,
            Some(Path::new("src/main.rs")),
            None,
        ));
        assert!(!Guardrails::can_auto_approve(
            PermissionMode::AcceptEdits,
            false,
            None,
            Some("cargo build"),
        ));
    }
}
