//! Linux bwrap and landlock sandbox isolation (P3-T4).
use crate::{SandboxConfig, SandboxStatus};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct LinuxSandbox {
    config: SandboxConfig,
}

impl LinuxSandbox {
    pub fn new(config: SandboxConfig) -> Self {
        Self { config }
    }

    /// Check if bubblewrap is available and unprivileged user namespaces are functional.
    pub fn check_status(&self) -> SandboxStatus {
        if !self.config.enabled {
            return SandboxStatus::Unavailable("Sandbox disabled in config".into());
        }

        let bwrap_path = Path::new("/usr/bin/bwrap");
        if !bwrap_path.exists() {
            return SandboxStatus::Unavailable("bwrap binary not found in /usr/bin/bwrap".into());
        }

        // Test probe execution
        let mut probe = Command::new(bwrap_path);
        probe.args([
            "--unshare-user",
            "--unshare-pid",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "true",
        ]);
        match probe.output() {
            Ok(output) => {
                if output.status.success() {
                    SandboxStatus::Available
                } else {
                    let err = String::from_utf8_lossy(&output.stderr);
                    SandboxStatus::Degraded(format!("bwrap user namespace test failed: {}", err))
                }
            }
            Err(e) => SandboxStatus::Unavailable(format!("Failed to probe bwrap: {}", e)),
        }
    }

    /// Build the bwrap argument vector according to P3-T4 defense-in-depth specification.
    pub fn build_bwrap_args(&self, command: &[String]) -> Vec<String> {
        let ws_str = self.config.workspace_root.to_string_lossy().to_string();
        let mut args = vec![
            "--die-with-parent".into(),
            "--unshare-pid".into(),
            "--unshare-ipc".into(),
        ];

        if !self.config.allow_network {
            args.push("--unshare-net".into());
        }

        args.extend([
            "--ro-bind".into(),
            "/".into(),
            "/".into(),
            "--dev".into(),
            "/dev".into(),
            "--proc".into(),
            "/proc".into(),
            "--tmpfs".into(),
            "/tmp".into(),
            "--bind".into(),
            ws_str.clone(),
            ws_str.clone(),
        ]);

        // Protect internal metadata (.git and .setucode) by remounting read-only
        let git_dir = self.config.workspace_root.join(".git");
        if git_dir.exists() {
            let git_str = git_dir.to_string_lossy().to_string();
            args.extend(["--ro-bind".into(), git_str.clone(), git_str]);
        }

        let setu_dir = self.config.workspace_root.join(".setucode");
        if setu_dir.exists() {
            let setu_str = setu_dir.to_string_lossy().to_string();
            args.extend(["--ro-bind".into(), setu_str.clone(), setu_str]);
        }

        // Mask user secrets directories (~/.ssh, ~/.aws, ~/.gnupg)
        if let Ok(home) = std::env::var("HOME") {
            let home_path = PathBuf::from(home);
            for secret_subdir in &[".ssh", ".aws", ".gnupg"] {
                let s_path = home_path.join(secret_subdir);
                if s_path.exists() {
                    let s_str = s_path.to_string_lossy().to_string();
                    args.extend([
                        "--tmpfs".into(),
                        s_str.clone(),
                        "--perms".into(),
                        "000".into(),
                    ]);
                }
            }
        }

        // Target command
        args.push("--".into());
        args.extend(command.iter().cloned());

        args
    }

    /// Wrap a standard Command to execute inside bwrap.
    pub fn wrap_command(&self, original_cmd: &str, original_args: &[String]) -> Command {
        let mut full_target = vec![original_cmd.to_string()];
        full_target.extend_from_slice(original_args);

        let bwrap_args = self.build_bwrap_args(&full_target);
        let mut cmd = Command::new("/usr/bin/bwrap");
        cmd.args(bwrap_args);
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_bwrap_args_containment() {
        let dir = tempdir().unwrap();
        let ws = dir.path().to_path_buf();
        let git_dir = ws.join(".git");
        std::fs::create_dir_all(&git_dir).unwrap();

        let config = SandboxConfig {
            enabled: true,
            workspace_root: ws.clone(),
            allow_network: false,
            allowed_domains: vec![],
        };

        let sandbox = LinuxSandbox::new(config);
        let args = sandbox.build_bwrap_args(&["echo".into(), "test".into()]);

        assert!(args.contains(&"--unshare-net".to_string()));
        assert!(args.contains(&"--unshare-pid".to_string()));
        assert!(args.contains(&"--die-with-parent".to_string()));

        // Check that .git is ro-bind
        let git_str = git_dir.to_string_lossy().to_string();
        let ro_bind_indices: Vec<_> = args
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[0] == "--ro-bind" && w[1] == git_str)
            .map(|(i, _)| i)
            .collect();
        assert!(!ro_bind_indices.is_empty(), ".git must be ro-bound");
    }

    #[test]
    fn test_bwrap_live_execution() {
        let dir = tempdir().unwrap();
        let ws = dir.path().to_path_buf();

        let config = SandboxConfig {
            enabled: true,
            workspace_root: ws.clone(),
            allow_network: false,
            allowed_domains: vec![],
        };

        let sandbox = LinuxSandbox::new(config);
        if let SandboxStatus::Available = sandbox.check_status() {
            let mut cmd = sandbox.wrap_command("true", &[]);
            let status = cmd.status().unwrap();
            assert!(status.success());
        }
    }
}
