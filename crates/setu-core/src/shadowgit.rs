//! Isolated Shadow Git step snapshots and rollback.
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ShadowGitError {
    #[error("Git execution failed: {0}")]
    Git(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub struct ShadowGit {
    repo_work_tree: PathBuf,
    git_dir: PathBuf,
}

impl ShadowGit {
    pub fn new(repo_work_tree: PathBuf, shadow_base: &Path) -> Result<Self, ShadowGitError> {
        let mut hasher = Sha256::new();
        hasher.update(repo_work_tree.to_string_lossy().as_bytes());
        let project_id = format!("{:x}", hasher.finalize())[..16].to_string();

        let git_dir = shadow_base.join("snapshot").join(project_id);
        fs::create_dir_all(&git_dir)?;

        let shadow = Self {
            repo_work_tree,
            git_dir,
        };

        shadow.init_if_needed()?;
        Ok(shadow)
    }

    fn run_git(&self, args: &[&str]) -> Result<String, ShadowGitError> {
        let git_dir_str = self.git_dir.to_string_lossy().to_string();
        let work_tree_str = self.repo_work_tree.to_string_lossy().to_string();

        let mut cmd = Command::new("git");
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .arg(format!("--git-dir={}", git_dir_str))
            .arg(format!("--work-tree={}", work_tree_str))
            .args(args)
            .current_dir(&self.repo_work_tree);

        let output = cmd.output().map_err(ShadowGitError::Io)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(ShadowGitError::Git(format!(
                "git {} failed: {}",
                args.join(" "),
                stderr
            )));
        }

        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    fn init_if_needed(&self) -> Result<(), ShadowGitError> {
        if !self.git_dir.join("config").exists() {
            self.run_git(&["init", "-q"])?;
            self.run_git(&["config", "core.bare", "false"])?;
            self.run_git(&["config", "core.autocrlf", "false"])?;
            self.run_git(&["config", "core.quotepath", "false"])?;

            // Populate info/exclude
            let info_exclude = self.git_dir.join("info").join("exclude");
            fs::create_dir_all(self.git_dir.join("info"))?;

            let mut exclude_file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(info_exclude)?;

            writeln!(exclude_file, ".git/")?;
            writeln!(exclude_file, ".setucode/")?;
            writeln!(exclude_file, "target/")?;
            writeln!(exclude_file, "node_modules/")?;
            writeln!(exclude_file, ".venv/")?;

            // Copy repo's .gitignore if present
            let repo_gitignore = self.repo_work_tree.join(".gitignore");
            if repo_gitignore.exists()
                && let Ok(content) = fs::read_to_string(repo_gitignore)
            {
                writeln!(exclude_file, "{}", content)?;
            }
        }
        Ok(())
    }

    /// Track current workspace state by adding all files and writing a tree object.
    /// Does NOT create commits or touch repo/.git/HEAD.
    pub fn track(&self) -> Result<String, ShadowGitError> {
        self.run_git(&["add", "-A", "."])?;
        self.run_git(&["write-tree"])
    }

    /// Restore workspace state to given tree hash, removing files created since then.
    pub fn restore(&self, tree_hash: &str) -> Result<(), ShadowGitError> {
        // Find newly created files not in tree_hash (both tracked and untracked)
        let current_files_str = self.run_git(&["ls-files", "-c", "-o", "--exclude-standard"])?;
        let tree_files_str = self.run_git(&["ls-tree", "-r", "--name-only", tree_hash])?;

        let tree_files: std::collections::HashSet<&str> = tree_files_str.lines().collect();

        for current_file in current_files_str.lines() {
            if !tree_files.contains(current_file) {
                let full = self.repo_work_tree.join(current_file);
                if full.exists() {
                    let _ = fs::remove_file(full);
                }
            }
        }

        // Checkout tree files
        self.run_git(&["read-tree", tree_hash])?;
        self.run_git(&["checkout-index", "-a", "-f"])?;
        Ok(())
    }

    /// Revert a single file to its state at tree_hash.
    pub fn revert_file(&self, tree_hash: &str, rel_path: &str) -> Result<(), ShadowGitError> {
        let tree_check = self.run_git(&["ls-tree", tree_hash, "--", rel_path])?;
        if tree_check.is_empty() {
            let full = self.repo_work_tree.join(rel_path);
            if full.exists() {
                fs::remove_file(full)?;
            }
        } else {
            self.run_git(&["checkout", tree_hash, "--", rel_path])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_shadow_git_track_and_restore() {
        let repo_dir = tempdir().unwrap();
        let shadow_dir = tempdir().unwrap();

        let file1 = repo_dir.path().join("src/lib.rs");
        fs::create_dir_all(file1.parent().unwrap()).unwrap();
        fs::write(&file1, "pub fn original() {}\n").unwrap();

        let shadow = ShadowGit::new(repo_dir.path().to_path_buf(), shadow_dir.path()).unwrap();
        let initial_hash = shadow.track().unwrap();
        assert!(!initial_hash.is_empty());

        // Modify file1 and create file2
        fs::write(&file1, "pub fn corrupted() {}\n").unwrap();
        let file2 = repo_dir.path().join("created.txt");
        fs::write(&file2, "garbage\n").unwrap();

        // Restore to initial_hash
        shadow.restore(&initial_hash).unwrap();

        assert_eq!(
            fs::read_to_string(&file1).unwrap(),
            "pub fn original() {}\n"
        );
        assert!(!file2.exists());
    }
}
