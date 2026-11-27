//! Tool registry, classifications, and parallel dispatch engine.
pub mod edit;
pub mod read;
pub mod search;
pub mod shell;

use crate::edit::EditEngine;
use crate::edit::state::ReadStateManager;
use crate::providers::ToolDefinition;
use async_trait::async_trait;
use dashmap::DashMap;
use futures::future::join_all;
use serde_json::json;
use setu_protocol::CallId;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::{Mutex as TokioMutex, Semaphore};

#[derive(Debug, Error)]
pub enum ToolExecutionError {
    #[error("Unknown tool: {0}")]
    UnknownTool(String),
    #[error("Invalid arguments for tool {0}: {1}")]
    InvalidArgs(String, String),
    #[error("Tool execution failed: {0}")]
    Failed(String),
}

/// Tool concurrency classification (P2-T3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolClassification {
    ReadOnly,
    Mutating(PathBuf),
    Shell,
}

/// SubagentRunner trait to break cycles between tools and subagents/loop.
#[async_trait]
pub trait SubagentRunner: Send + Sync {
    async fn spawn(&self, role: &str, prompt: &str) -> Result<String, ToolExecutionError>;
}

/// Tool Call Request.
#[derive(Debug, Clone)]
pub struct ToolCallRequest {
    pub call_id: CallId,
    pub name: String,
    pub args: serde_json::Value,
}

/// Tool Call Result.
#[derive(Debug, Clone)]
pub struct ToolCallResponse {
    pub call_id: CallId,
    pub name: String,
    pub output: String,
    pub is_error: bool,
}

pub struct ToolRegistry {
    workspace_root: PathBuf,
    edit_engine: Arc<EditEngine>,
    subagent_runner: Option<Arc<dyn SubagentRunner>>,
    path_locks: DashMap<PathBuf, Arc<TokioMutex<()>>>,
    concurrency_limit: Arc<Semaphore>,
    max_lines: usize,
    max_bytes: usize,
}

impl ToolRegistry {
    pub fn new(workspace_root: PathBuf, read_state: ReadStateManager) -> Self {
        let edit_engine = Arc::new(EditEngine::new(read_state));
        Self {
            workspace_root,
            edit_engine,
            subagent_runner: None,
            path_locks: DashMap::new(),
            concurrency_limit: Arc::new(Semaphore::new(5)),
            max_lines: 2000,
            max_bytes: 51200,
        }
    }

    pub fn set_subagent_runner(&mut self, runner: Arc<dyn SubagentRunner>) {
        self.subagent_runner = Some(runner);
    }

    pub fn edit_engine(&self) -> Arc<EditEngine> {
        self.edit_engine.clone()
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let mut defs = vec![
            ToolDefinition {
                name: "read_file".into(),
                description: "Read a text file with line numbers and pagination.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Path to file" },
                        "offset": { "type": "integer", "description": "1-indexed line offset" },
                        "limit": { "type": "integer", "description": "Number of lines to read" },
                        "allow_large": { "type": "boolean", "description": "Allow reading large file" }
                    },
                    "required": ["path"]
                }),
            },
            ToolDefinition {
                name: "edit_file".into(),
                description:
                    "Perform safe, bounded find-and-replace edit on a previously read file.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Path to file" },
                        "old_str": { "type": "string", "description": "Exact text to find" },
                        "new_str": { "type": "string", "description": "Replacement text" },
                        "replace_all": { "type": "boolean", "description": "Replace all occurrences" }
                    },
                    "required": ["path", "old_str", "new_str"]
                }),
            },
            ToolDefinition {
                name: "write_file".into(),
                description: "Create or overwrite a file with full content.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Path to file" },
                        "content": { "type": "string", "description": "Full file content" }
                    },
                    "required": ["path", "content"]
                }),
            },
            ToolDefinition {
                name: "move_file".into(),
                description: "Move or rename a file or directory.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "source": { "type": "string", "description": "Source path" },
                        "destination": { "type": "string", "description": "Destination path" }
                    },
                    "required": ["source", "destination"]
                }),
            },
            ToolDefinition {
                name: "list_directory".into(),
                description: "List files and subdirectories in a directory.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Directory path" }
                    }
                }),
            },
            ToolDefinition {
                name: "glob".into(),
                description: "Find files by glob pattern.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "pattern": { "type": "string", "description": "Glob pattern" },
                        "path": { "type": "string", "description": "Base directory" }
                    },
                    "required": ["pattern"]
                }),
            },
            ToolDefinition {
                name: "grep".into(),
                description: "Search file contents by regex pattern.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "pattern": { "type": "string", "description": "Regex pattern" },
                        "path": { "type": "string", "description": "Base directory" },
                        "file_glob": { "type": "string", "description": "Optional file filter pattern" }
                    },
                    "required": ["pattern"]
                }),
            },
            ToolDefinition {
                name: "shell".into(),
                description: "Execute a bash shell command in the workspace.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "command": { "type": "string", "description": "Shell command to run" },
                        "cwd": { "type": "string", "description": "Working directory" },
                        "timeout_s": { "type": "integer", "description": "Timeout in seconds" }
                    },
                    "required": ["command"]
                }),
            },
            ToolDefinition {
                name: "apply_patch".into(),
                description: "Apply atomic V4A multi-file patch.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "patch": { "type": "string", "description": "V4A formatted patch text" }
                    },
                    "required": ["patch"]
                }),
            },
        ];

        // Sort in deterministic alphabetical order for KV cache stability (Section 2)
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        defs
    }

    pub fn classify(&self, call: &ToolCallRequest) -> ToolClassification {
        match call.name.as_str() {
            "read_file" | "list_directory" | "glob" | "grep" => ToolClassification::ReadOnly,
            "shell" => ToolClassification::Shell,
            "edit_file" | "write_file" => {
                if let Some(path_val) = call.args.get("path").and_then(|v| v.as_str()) {
                    let path = if Path::new(path_val).is_absolute() {
                        PathBuf::from(path_val)
                    } else {
                        self.workspace_root.join(path_val)
                    };
                    ToolClassification::Mutating(path)
                } else {
                    ToolClassification::ReadOnly
                }
            }
            "move_file" => {
                if let Some(dest_val) = call.args.get("destination").and_then(|v| v.as_str()) {
                    let path = self.workspace_root.join(dest_val);
                    ToolClassification::Mutating(path)
                } else {
                    ToolClassification::ReadOnly
                }
            }
            _ => ToolClassification::ReadOnly,
        }
    }

    /// Parallel dispatch: executes independent calls concurrently behind Semaphore(5),
    /// serializes mutations on identical canonical paths, and preserves call order.
    pub async fn dispatch_all(&self, calls: Vec<ToolCallRequest>) -> Vec<ToolCallResponse> {
        let mut futures = Vec::new();

        for call in calls {
            let classification = self.classify(&call);
            let sem = self.concurrency_limit.clone();
            let root = self.workspace_root.clone();
            let engine = self.edit_engine.clone();
            let max_lines = self.max_lines;
            let max_bytes = self.max_bytes;
            let subagent = self.subagent_runner.clone();

            let maybe_lock = match classification {
                ToolClassification::Mutating(ref path) => {
                    let lock = self
                        .path_locks
                        .entry(path.clone())
                        .or_insert_with(|| Arc::new(TokioMutex::new(())))
                        .clone();
                    Some(lock)
                }
                _ => None,
            };

            futures.push(async move {
                let _permit = sem.acquire().await.unwrap();
                let _path_guard = if let Some(ref lock) = maybe_lock {
                    Some(lock.lock().await)
                } else {
                    None
                };

                execute_single_tool(call, &root, &engine, max_lines, max_bytes, subagent).await
            });
        }

        join_all(futures).await
    }
}

async fn execute_single_tool(
    call: ToolCallRequest,
    root: &Path,
    engine: &EditEngine,
    max_lines: usize,
    max_bytes: usize,
    subagent_runner: Option<Arc<dyn SubagentRunner>>,
) -> ToolCallResponse {
    let call_id = call.call_id.clone();
    let name = call.name.clone();

    let result: Result<String, String> = match call.name.as_str() {
        "read_file" => match serde_json::from_value::<read::ReadFileInput>(call.args) {
            Ok(input) => {
                match read::execute_read_file(
                    root,
                    input,
                    engine.read_state(),
                    max_lines,
                    max_bytes,
                ) {
                    Ok(out) => Ok(out.content),
                    Err(e) => Err(e.to_string()),
                }
            }
            Err(e) => Err(format!("Invalid read_file args: {e}")),
        },
        "edit_file" => match serde_json::from_value::<edit::EditFileInput>(call.args) {
            Ok(input) => match edit::execute_edit_file(root, input, engine).await {
                Ok(out) => Ok(format!(
                    "Successfully replaced {} occurrences in {}",
                    out.replacements, out.path
                )),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(format!("Invalid edit_file args: {e}")),
        },
        "write_file" => match serde_json::from_value::<edit::WriteFileInput>(call.args) {
            Ok(input) => match edit::execute_write_file(root, input, engine) {
                Ok(out) => Ok(format!(
                    "Successfully wrote {} bytes to {}",
                    out.bytes_written, out.path
                )),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(format!("Invalid write_file args: {e}")),
        },
        "move_file" => match serde_json::from_value::<edit::MoveFileInput>(call.args) {
            Ok(input) => match edit::execute_move_file(root, input) {
                Ok(out) => Ok(format!("Successfully moved {} to {}", out.from, out.to)),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(format!("Invalid move_file args: {e}")),
        },
        "list_directory" => match serde_json::from_value::<read::ListDirectoryInput>(call.args) {
            Ok(input) => match read::execute_list_directory(root, input) {
                Ok(out) => serde_json::to_string_pretty(&out.entries).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(format!("Invalid list_directory args: {e}")),
        },
        "glob" => match serde_json::from_value::<search::GlobInput>(call.args) {
            Ok(input) => match search::execute_glob(root, input) {
                Ok(out) => serde_json::to_string_pretty(&out.matches).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(format!("Invalid glob args: {e}")),
        },
        "grep" => match serde_json::from_value::<search::GrepInput>(call.args) {
            Ok(input) => match search::execute_grep(root, input) {
                Ok(out) => serde_json::to_string_pretty(&out.matches).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(format!("Invalid grep args: {e}")),
        },
        "shell" => match serde_json::from_value::<shell::ShellInput>(call.args) {
            Ok(input) => match shell::execute_shell(root, input).await {
                Ok(out) => Ok(out.stdout),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(format!("Invalid shell args: {e}")),
        },
        "apply_patch" => match serde_json::from_value::<edit::ApplyPatchInput>(call.args) {
            Ok(input) => match edit::execute_apply_patch(root, input) {
                Ok(out) => Ok(format!(
                    "Applied {} patch actions successfully",
                    out.actions_applied
                )),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(format!("Invalid apply_patch args: {e}")),
        },
        "spawn_subagent" => {
            if let Some(runner) = subagent_runner {
                let role = call
                    .args
                    .get("role")
                    .and_then(|v| v.as_str())
                    .unwrap_or("explore");
                let prompt = call
                    .args
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                match runner.spawn(role, prompt).await {
                    Ok(summary) => Ok(summary),
                    Err(e) => Err(e.to_string()),
                }
            } else {
                Err("Subagents not configured".into())
            }
        }
        other => Err(format!("Unknown tool: {other}")),
    };

    match result {
        Ok(output) => ToolCallResponse {
            call_id,
            name,
            output,
            is_error: false,
        },
        Err(err) => ToolCallResponse {
            call_id,
            name,
            output: format!("Error: {err}"),
            is_error: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_tool_definitions_sorted() {
        let dir = tempdir().unwrap();
        let registry = ToolRegistry::new(dir.path().to_path_buf(), ReadStateManager::new(10));
        let defs = registry.definitions();
        for i in 0..defs.len() - 1 {
            assert!(defs[i].name <= defs[i + 1].name);
        }
    }

    #[tokio::test]
    async fn test_parallel_tool_dispatch_order() {
        let dir = tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::write(root.join("a.txt"), "hello a\n").unwrap();
        std::fs::write(root.join("b.txt"), "hello b\n").unwrap();

        let registry = ToolRegistry::new(root, ReadStateManager::new(10));

        let calls = vec![
            ToolCallRequest {
                call_id: CallId::new("1"),
                name: "read_file".into(),
                args: json!({ "path": "a.txt" }),
            },
            ToolCallRequest {
                call_id: CallId::new("2"),
                name: "read_file".into(),
                args: json!({ "path": "b.txt" }),
            },
        ];

        let responses = registry.dispatch_all(calls).await;
        assert_eq!(responses.len(), 2);
        assert_eq!(responses[0].call_id.0, "1");
        assert_eq!(responses[1].call_id.0, "2");
        assert!(responses[0].output.contains("hello a"));
        assert!(responses[1].output.contains("hello b"));
    }
}
