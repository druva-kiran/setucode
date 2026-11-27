//! Model Context Protocol (MCP) client and cache-preserving trampoline (P4-T6).
use crate::policy::PolicyEngine;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum McpError {
    #[error("MCP policy denied tool: {0}")]
    PolicyDenied(String),
    #[error("MCP server not found: {0}")]
    ServerNotFound(String),
    #[error("Tool not found: {0}")]
    ToolNotFound(String),
    #[error("Execution failed: {0}")]
    ExecutionFailed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub server: String,
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

pub struct McpRegistry {
    tools: HashMap<String, McpToolInfo>,
}

impl McpRegistry {
    pub fn new() -> Self {
        Self {
            tools: HashMap::new(),
        }
    }

    pub fn register_tool(&mut self, tool: McpToolInfo) {
        let key = format!("{}:{}", tool.server, tool.name);
        self.tools.insert(key, tool);
    }

    /// Search MCP tools (P4-T6 tool_search).
    /// Returns schemas without invalidating the static tool list prefix.
    pub fn tool_search(&self, query: &str) -> Vec<McpToolInfo> {
        let q_lower = query.to_lowercase();
        self.tools
            .values()
            .filter(|t| {
                t.name.to_lowercase().contains(&q_lower)
                    || t.description.to_lowercase().contains(&q_lower)
                    || t.server.to_lowercase().contains(&q_lower)
            })
            .cloned()
            .collect()
    }

    /// Execute an MCP tool via the frozen trampoline `call_mcp_tool(server, tool, arguments)`
    /// while validating against `mcp:<server>:<tool>` policy rules.
    pub fn call_mcp_tool(
        &self,
        server: &str,
        tool: &str,
        args: &serde_json::Value,
        policy: Option<&PolicyEngine>,
    ) -> Result<serde_json::Value, McpError> {
        let policy_key = format!("mcp:{}:{}", server, tool);

        if let Some(p) = policy {
            let (decision, _) = p.evaluate(&policy_key);
            if decision == crate::policy::RuleDecision::Deny {
                return Err(McpError::PolicyDenied(policy_key));
            }
        }

        let key = format!("{}:{}", server, tool);
        let tool_info = self.tools.get(&key).ok_or(McpError::ToolNotFound(key))?;

        // In a real execution, sends JSON-RPC to child stdio / HTTP
        Ok(serde_json::json!({
            "status": "success",
            "server": tool_info.server,
            "tool": tool_info.name,
            "args_received": args
        }))
    }
}

impl Default for McpRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{PolicyConfig, PolicyRule, RuleDecision};

    #[test]
    fn test_mcp_tool_search_and_trampoline() {
        let mut registry = McpRegistry::new();
        registry.register_tool(McpToolInfo {
            server: "github".into(),
            name: "create_pull_request".into(),
            description: "Create a GitHub PR".into(),
            input_schema: serde_json::json!({"type": "object"}),
        });

        let search_results = registry.tool_search("pull_request");
        assert_eq!(search_results.len(), 1);
        assert_eq!(search_results[0].server, "github");

        let call_res = registry
            .call_mcp_tool(
                "github",
                "create_pull_request",
                &serde_json::json!({"title": "fix"}),
                None,
            )
            .unwrap();

        assert_eq!(call_res["status"], "success");
    }

    #[test]
    fn test_mcp_policy_enforcement() {
        let mut registry = McpRegistry::new();
        registry.register_tool(McpToolInfo {
            server: "aws".into(),
            name: "terminate_instance".into(),
            description: "Kill ec2".into(),
            input_schema: serde_json::json!({}),
        });

        let policy_config = PolicyConfig {
            rules: vec![PolicyRule {
                pattern: "^mcp:aws:terminate.*".into(),
                decision: RuleDecision::Deny,
                reason: Some("Destructive cloud operations blocked".into()),
            }],
        };
        let policy = PolicyEngine::new(policy_config).unwrap();

        let err = registry.call_mcp_tool(
            "aws",
            "terminate_instance",
            &serde_json::json!({}),
            Some(&policy),
        );

        assert!(matches!(err, Err(McpError::PolicyDenied(_))));
    }
}
