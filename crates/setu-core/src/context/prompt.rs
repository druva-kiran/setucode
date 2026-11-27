//! Static-first PromptAssembler and prefix-diff tracker for KV cache stability.
use crate::providers::{ModelMessage, ModelRequest, ToolDefinition};
use sha2::{Digest, Sha256};

/// Sections of the prompt prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PrefixSection {
    Tools = 1,
    SystemPrompt = 2,
    LayeredAgentsMd = 3,
    FrozenMemoryMd = 4,
    History = 5,
}

/// Hashes of the prefix sections for prefix-diff debugging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixHashes {
    pub tools_hash: String,
    pub system_hash: String,
    pub agents_md_hash: String,
    pub memory_md_hash: String,
    pub history_hash: String,
}

impl PrefixHashes {
    pub fn first_changed_section(&self, other: &PrefixHashes) -> Option<PrefixSection> {
        if self.tools_hash != other.tools_hash {
            return Some(PrefixSection::Tools);
        }
        if self.system_hash != other.system_hash {
            return Some(PrefixSection::SystemPrompt);
        }
        if self.agents_md_hash != other.agents_md_hash {
            return Some(PrefixSection::LayeredAgentsMd);
        }
        if self.memory_md_hash != other.memory_md_hash {
            return Some(PrefixSection::FrozenMemoryMd);
        }
        if self.history_hash != other.history_hash {
            return Some(PrefixSection::History);
        }
        None
    }
}

/// Environment context appended ONLY to volatile tail (final user turn).
#[derive(Debug, Clone)]
pub struct EnvironmentContext {
    pub cwd: String,
    pub git_branch: Option<String>,
    pub utc_date: String,
}

impl EnvironmentContext {
    pub fn to_xml(&self) -> String {
        let branch = self.git_branch.as_deref().unwrap_or("unknown");
        format!(
            "\n<environment_context>\n  <cwd>{}</cwd>\n  <git_branch>{}</git_branch>\n  <utc_date>{}</utc_date>\n</environment_context>",
            self.cwd, branch, self.utc_date
        )
    }
}

/// Static-first Prompt Assembler.
pub struct PromptAssembler {
    tools: Vec<ToolDefinition>,
    static_system_prompt: String,
    agents_md: String,
    frozen_memory_md: String,
}

impl PromptAssembler {
    pub fn new(
        mut tools: Vec<ToolDefinition>,
        static_system_prompt: String,
        agents_md: String,
        frozen_memory_md: String,
    ) -> Self {
        // Enforce sorted tool names in BTreeMap order (Convention 2)
        tools.sort_by(|a, b| a.name.cmp(&b.name));

        Self {
            tools,
            static_system_prompt,
            agents_md,
            frozen_memory_md,
        }
    }

    /// Assemble full system prompt combining Section 2, 3, 4.
    pub fn assemble_system_prompt(&self) -> String {
        let mut full = self.static_system_prompt.clone();
        if !self.agents_md.is_empty() {
            full.push_str("\n\n# Project Instructions\n");
            full.push_str(&self.agents_md);
        }
        if !self.frozen_memory_md.is_empty() {
            full.push_str("\n\n# Project Memory\n");
            full.push_str(&self.frozen_memory_md);
        }
        full
    }

    /// Compute hashes of sections 1..5.
    pub fn compute_prefix_hashes(&self, history: &[ModelMessage]) -> PrefixHashes {
        // Section 1: Tools
        let tools_json = serde_json::to_string(&self.tools).unwrap_or_default();
        let tools_hash = sha256_hex(tools_json.as_bytes());

        // Section 2: Static System Prompt
        let system_hash = sha256_hex(self.static_system_prompt.as_bytes());

        // Section 3: Layered AGENTS.md
        let agents_md_hash = sha256_hex(self.agents_md.as_bytes());

        // Section 4: Frozen MEMORY.md
        let memory_md_hash = sha256_hex(self.frozen_memory_md.as_bytes());

        // Section 5: History (without volatile tail)
        let history_json = serde_json::to_string(history).unwrap_or_default();
        let history_hash = sha256_hex(history_json.as_bytes());

        PrefixHashes {
            tools_hash,
            system_hash,
            agents_md_hash,
            memory_md_hash,
            history_hash,
        }
    }

    /// Build final ModelRequest:
    /// Injects volatile tail context into the LAST user turn only.
    pub fn assemble_request(
        &self,
        history: Vec<ModelMessage>,
        env: Option<&EnvironmentContext>,
        reasoning_effort: Option<String>,
    ) -> ModelRequest {
        let mut messages = history;

        if let Some(env_ctx) = env
            && let Some(last_msg) = messages.last_mut()
            && let ModelMessage::User { content } = last_msg
        {
            content.push_str(&env_ctx.to_xml());
        }

        ModelRequest {
            system_prompt: self.assemble_system_prompt(),
            messages,
            tools: self.tools.clone(),
            reasoning_effort,
            temperature: None,
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_prefix_stability_across_turns() {
        let tools = vec![
            ToolDefinition {
                name: "read_file".into(),
                description: "read".into(),
                parameters: serde_json::json!({}),
            },
            ToolDefinition {
                name: "edit_file".into(),
                description: "edit".into(),
                parameters: serde_json::json!({}),
            },
        ];

        let assembler = PromptAssembler::new(
            tools,
            "You are SetuCode.".into(),
            "Follow project rules.".into(),
            "Architecture uses 5 crates.".into(),
        );

        let turn1_history = vec![ModelMessage::User {
            content: "First turn".into(),
        }];

        let turn2_history = vec![
            ModelMessage::User {
                content: "First turn".into(),
            },
            ModelMessage::Assistant {
                content: "Done first turn".into(),
                raw: None,
            },
            ModelMessage::User {
                content: "Second turn".into(),
            },
        ];

        let hashes1 = assembler.compute_prefix_hashes(&turn1_history);
        let hashes2 = assembler.compute_prefix_hashes(&turn2_history);

        // Sections 1..4 MUST be byte-identical
        assert_eq!(hashes1.tools_hash, hashes2.tools_hash);
        assert_eq!(hashes1.system_hash, hashes2.system_hash);
        assert_eq!(hashes1.agents_md_hash, hashes2.agents_md_hash);
        assert_eq!(hashes1.memory_md_hash, hashes2.memory_md_hash);

        // Section 5 history differs
        assert_ne!(hashes1.history_hash, hashes2.history_hash);
        assert_eq!(
            hashes1.first_changed_section(&hashes2),
            Some(PrefixSection::History)
        );
    }

    #[test]
    fn test_volatile_tail_only_on_last_turn() {
        let assembler = PromptAssembler::new(vec![], "System prompt".into(), "".into(), "".into());

        let history = vec![
            ModelMessage::User {
                content: "User 1".into(),
            },
            ModelMessage::Assistant {
                content: "Agent 1".into(),
                raw: None,
            },
            ModelMessage::User {
                content: "User 2".into(),
            },
        ];

        let env = EnvironmentContext {
            cwd: "/home/user/project".into(),
            git_branch: Some("main".into()),
            utc_date: "2026-11-27".into(),
        };

        let req = assembler.assemble_request(history, Some(&env), None);

        // Verify User 1 did NOT get the environment context
        match &req.messages[0] {
            ModelMessage::User { content } => {
                assert!(!content.contains("<environment_context>"));
            }
            _ => panic!("Expected user message"),
        }

        // Verify User 2 (last message) DID get environment context
        match &req.messages[2] {
            ModelMessage::User { content } => {
                assert!(content.contains("<environment_context>"));
                assert!(content.contains("<git_branch>main</git_branch>"));
            }
            _ => panic!("Expected user message"),
        }
    }
}
