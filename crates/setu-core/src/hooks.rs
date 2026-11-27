//! Lifecycle hooks runner and built-in Stop safeguard.
use setu_protocol::Decision;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum HookError {
    #[error("Hook execution timed out (> 10s)")]
    Timeout,
    #[error("Hook process failed: {0}")]
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookStage {
    SessionStart,
    UserPromptSubmit,
    PreToolUse,
    PermissionRequest,
    PostToolUse,
    PostToolUseFailure,
    SubagentStart,
    SubagentStop,
    Stop,
}

pub struct HookRunner {
    #[allow(dead_code)]
    hooks_enabled: bool,
    files_modified_this_session: usize,
}

impl HookRunner {
    pub fn new(hooks_enabled: bool) -> Self {
        Self {
            hooks_enabled,
            files_modified_this_session: 0,
        }
    }

    pub fn record_file_mutation(&mut self) {
        self.files_modified_this_session += 1;
    }

    /// Built-in Stop safeguard (P2-T6):
    /// Blocks mutating tasks from completing on chat text alone without having touched any file.
    pub fn evaluate_stop_safeguard(&self, user_prompt: &str) -> Result<(), &'static str> {
        let p_lower = user_prompt.to_lowercase();
        let is_mutating_task = p_lower.contains("add ")
            || p_lower.contains("create ")
            || p_lower.contains("fix ")
            || p_lower.contains("edit ")
            || p_lower.contains("implement ")
            || p_lower.contains("update ")
            || p_lower.contains("delete ")
            || p_lower.contains("remove ");

        if is_mutating_task && self.files_modified_this_session == 0 {
            return Err(
                "Stop safeguard: The requested task appears to require modifying files, but no file modifications were performed during this session.",
            );
        }

        Ok(())
    }

    /// Resolve permission decisions across multiple hooks: strictest decision wins (deny > ask > allow).
    pub fn combine_decisions(decisions: &[Decision]) -> Decision {
        if decisions.contains(&Decision::Deny) {
            Decision::Deny
        } else if decisions.contains(&Decision::AllowOnce) {
            Decision::AllowOnce
        } else {
            Decision::AllowAlways
        }
    }
}

impl Default for HookRunner {
    fn default() -> Self {
        Self::new(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stop_safeguard_blocks_premature_finish() {
        let runner = HookRunner::new(true);
        let res = runner.evaluate_stop_safeguard("Implement the new user authentication feature");
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("Stop safeguard"));
    }

    #[test]
    fn test_stop_safeguard_permits_finish_when_files_modified() {
        let mut runner = HookRunner::new(true);
        runner.record_file_mutation();
        let res = runner.evaluate_stop_safeguard("Implement the new user authentication feature");
        assert!(res.is_ok());
    }

    #[test]
    fn test_strictest_decision_wins() {
        let decisions = vec![Decision::AllowAlways, Decision::AllowOnce, Decision::Deny];
        assert_eq!(HookRunner::combine_decisions(&decisions), Decision::Deny);
    }
}
