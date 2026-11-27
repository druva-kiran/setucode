//! Layer 3: Overflow detection and cache-safe compaction fork.
use crate::providers::ModelMessage;
use std::collections::VecDeque;
use std::path::PathBuf;

pub struct Compactor {
    input_limit: usize,
    max_output: usize,
    recently_accessed_files: VecDeque<PathBuf>,
}

impl Compactor {
    pub fn new(input_limit: usize, max_output: usize) -> Self {
        Self {
            input_limit,
            max_output,
            recently_accessed_files: VecDeque::new(),
        }
    }

    pub fn record_file_access(&mut self, path: PathBuf) {
        self.recently_accessed_files.retain(|p| p != &path);
        self.recently_accessed_files.push_back(path);
        if self.recently_accessed_files.len() > 5 {
            self.recently_accessed_files.pop_front();
        }
    }

    pub fn recent_files(&self) -> Vec<PathBuf> {
        self.recently_accessed_files.iter().cloned().collect()
    }

    /// Check if compaction is needed based on prompt_total tokens.
    pub fn should_compact(&self, prompt_total: usize) -> bool {
        let reserve = 20_000.min(self.max_output);
        prompt_total >= self.input_limit.saturating_sub(reserve)
    }

    /// Build prompt for cache-safe summarization fork.
    pub fn create_compaction_fork_request(
        &self,
        mut history: Vec<ModelMessage>,
    ) -> Vec<ModelMessage> {
        let summarization_instruction = "Your context window is near capacity. Summarize the work done so far, including:\n\
            1. High-level goal and current progress\n\
            2. Key architectural decisions and constraints\n\
            3. Exact list of modified and created files\n\
            4. Pending tasks and next immediate step\n\
            Be precise, factual, and concise.";

        history.push(ModelMessage::User {
            content: summarization_instruction.into(),
        });

        history
    }
}
