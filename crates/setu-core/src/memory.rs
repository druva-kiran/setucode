//! Four-tier memory, frozen MEMORY.md snapshot, and offline consolidation (P4-T7).
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MemoryError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Memory exceeds size limit (<= 200 lines / 25 KB)")]
    LimitExceeded,
}

pub struct MemoryManager {
    memory_dir: PathBuf,
    frozen_snapshot: String,
}

impl MemoryManager {
    /// Initialize MemoryManager, loading root MEMORY.md as a frozen snapshot at session start (P4-T7).
    pub fn new(repo_root: &Path) -> Result<Self, MemoryError> {
        let memory_dir = repo_root.join(".setucode").join("memory");
        fs::create_dir_all(&memory_dir)?;

        let root_memory = memory_dir.join("MEMORY.md");
        let frozen_snapshot = if root_memory.exists() {
            let content = fs::read_to_string(&root_memory)?;
            // Check limits: <= 200 lines / 25 KB
            if content.lines().count() > 200 || content.len() > 25 * 1024 {
                // Gracefully truncate to limit
                let lines: Vec<&str> = content.lines().take(200).collect();
                lines.join("\n")
            } else {
                content
            }
        } else {
            String::new()
        };

        Ok(Self {
            memory_dir,
            frozen_snapshot,
        })
    }

    /// Read the frozen snapshot loaded at session start.
    /// Invariant: Mid-session memory writes NEVER alter this snapshot (P4-T7 DoD).
    pub fn get_frozen_snapshot(&self) -> &str {
        &self.frozen_snapshot
    }

    /// Record a verified note to disk (topic wiki page) without altering frozen snapshot.
    pub fn write_topic_note(&self, topic: &str, note: &str) -> Result<(), MemoryError> {
        let safe_topic = topic.replace(|c: char| !c.is_alphanumeric() && c != '_' && c != '-', "_");
        let topic_file = self.memory_dir.join(format!("{}.md", safe_topic));
        fs::write(topic_file, note)?;
        Ok(())
    }

    /// Consolidate topic notes into root MEMORY.md (offline consolidation).
    pub fn consolidate(&mut self) -> Result<String, MemoryError> {
        let mut consolidated = String::from("# Consolidated Memory\n\n");

        if let Ok(entries) = fs::read_dir(&self.memory_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("md")
                    && path.file_name().and_then(|n| n.to_str()) != Some("MEMORY.md")
                    && let Ok(content) = fs::read_to_string(&path)
                {
                    let topic_name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("topic");
                    consolidated.push_str(&format!("## {}\n{}\n\n", topic_name, content.trim()));
                }
            }
        }

        // Cap to 200 lines
        let lines: Vec<&str> = consolidated.lines().take(200).collect();
        let final_memory = lines.join("\n");

        fs::write(self.memory_dir.join("MEMORY.md"), &final_memory)?;
        Ok(final_memory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_frozen_snapshot_immutability() {
        let dir = tempdir().unwrap();
        let repo = dir.path();

        let mem_dir = repo.join(".setucode").join("memory");
        fs::create_dir_all(&mem_dir).unwrap();
        fs::write(mem_dir.join("MEMORY.md"), "Initial Memory Content\n").unwrap();

        let mut manager = MemoryManager::new(repo).unwrap();
        assert_eq!(manager.get_frozen_snapshot(), "Initial Memory Content\n");

        // Write new topic note mid-session
        manager
            .write_topic_note("architecture", "New microservices design")
            .unwrap();

        // Invariant: frozen snapshot remains byte-identical!
        assert_eq!(manager.get_frozen_snapshot(), "Initial Memory Content\n");

        // Run consolidation
        let consolidated = manager.consolidate().unwrap();
        assert!(consolidated.contains("New microservices design"));
    }
}
