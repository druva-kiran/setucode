//! Least-privilege subagents, role separation, and nesting limits (P4-T4).
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SubagentError {
    #[error("Maximum nesting depth exceeded (max 3)")]
    MaxDepthExceeded,
    #[error("Tool disallowed for role: {0}")]
    DisallowedTool(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentRole {
    Explore,
    Plan,
    Coder,
    Evaluator,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentConfig {
    pub role: SubagentRole,
    pub depth: usize,
    #[serde(default)]
    pub disallowed_tools: HashSet<String>,
}

pub struct SubagentManager;

impl SubagentManager {
    /// Validate subagent creation and compute permitted tools.
    /// Invariant: Max depth is 3. At depth 3, spawn_subagent is omitted.
    pub fn configure_subagent(
        role: SubagentRole,
        current_depth: usize,
        user_disallowed: HashSet<String>,
    ) -> Result<SubagentConfig, SubagentError> {
        let new_depth = current_depth + 1;
        if new_depth > 3 {
            return Err(SubagentError::MaxDepthExceeded);
        }

        let mut disallowed = user_disallowed;

        // Role-based restrictions
        match role {
            SubagentRole::Explore | SubagentRole::Plan => {
                // Read-only roles deny file mutation tools
                disallowed.insert("edit_file".into());
                disallowed.insert("write_file".into());
                disallowed.insert("move_file".into());
                disallowed.insert("apply_patch".into());
            }
            SubagentRole::Coder | SubagentRole::Evaluator => {}
        }

        // At depth 3, spawn_subagent is strictly prohibited
        if new_depth >= 3 {
            disallowed.insert("spawn_subagent".into());
        }

        Ok(SubagentConfig {
            role,
            depth: new_depth,
            disallowed_tools: disallowed,
        })
    }

    /// Check if a tool can be called by this subagent.
    pub fn is_tool_allowed(config: &SubagentConfig, tool_name: &str) -> bool {
        !config.disallowed_tools.contains(tool_name)
    }

    /// Truncate returned summary to ~2,000 tokens (~8,000 characters).
    pub fn truncate_summary(summary: &str) -> String {
        const MAX_CHARS: usize = 8_000;
        if summary.len() <= MAX_CHARS {
            summary.to_string()
        } else {
            let mut truncated = summary[..MAX_CHARS].to_string();
            truncated.push_str("\n\n[Subagent summary truncated to budget]");
            truncated
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_explore_role_disallows_mutation_tools() {
        let cfg =
            SubagentManager::configure_subagent(SubagentRole::Explore, 0, HashSet::new()).unwrap();
        assert_eq!(cfg.depth, 1);
        assert!(!SubagentManager::is_tool_allowed(&cfg, "edit_file"));
        assert!(!SubagentManager::is_tool_allowed(&cfg, "write_file"));
        assert!(SubagentManager::is_tool_allowed(&cfg, "read_file"));
        assert!(SubagentManager::is_tool_allowed(&cfg, "grep"));
    }

    #[test]
    fn test_nesting_depth_cap_and_omit_spawn() {
        // Depth 0 -> 1
        let cfg1 =
            SubagentManager::configure_subagent(SubagentRole::Coder, 0, HashSet::new()).unwrap();
        assert!(SubagentManager::is_tool_allowed(&cfg1, "spawn_subagent"));

        // Depth 1 -> 2
        let cfg2 =
            SubagentManager::configure_subagent(SubagentRole::Coder, 1, HashSet::new()).unwrap();
        assert!(SubagentManager::is_tool_allowed(&cfg2, "spawn_subagent"));

        // Depth 2 -> 3 (max depth reached, spawn_subagent disallowed)
        let cfg3 =
            SubagentManager::configure_subagent(SubagentRole::Coder, 2, HashSet::new()).unwrap();
        assert!(!SubagentManager::is_tool_allowed(&cfg3, "spawn_subagent"));

        // Depth 3 -> 4 (must be rejected)
        let err = SubagentManager::configure_subagent(SubagentRole::Coder, 3, HashSet::new());
        assert!(matches!(err, Err(SubagentError::MaxDepthExceeded)));
    }
}
