//! Protocol types for SetuCode.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ---------- Strongly-Typed Identifiers ----------

/// Unique identifier for an agent conversation thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ThreadId(pub Uuid);

impl ThreadId {
    /// Create a new random UUID v7 ThreadId.
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for ThreadId {
    fn default() -> Self {
        Self::new()
    }
}

/// Unique identifier for an interaction turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TurnId(pub Uuid);

impl TurnId {
    /// Create a new random UUID v7 TurnId.
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for TurnId {
    fn default() -> Self {
        Self::new()
    }
}

/// Unique identifier for an atomic event item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemId(pub Uuid);

impl ItemId {
    /// Create a new random UUID v7 ItemId.
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for ItemId {
    fn default() -> Self {
        Self::new()
    }
}

/// Unique identifier for a tool call invocation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CallId(pub String);

impl CallId {
    /// Create a new CallId from a string or uuid.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

// ---------- Atomic Items ----------

/// Kinds of items produced during a turn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemKind {
    /// User message input.
    UserMessage {
        text: String,
        attachments: Vec<Attachment>,
    },
    /// Model text response.
    AgentMessage { text: String },
    /// Summary of model reasoning.
    Reasoning { summary: Option<String> },
    /// Invocation of a tool.
    ToolCall {
        call_id: CallId,
        name: String,
        args: serde_json::Value,
    },
    /// Execution of an OS command.
    CommandExecution {
        call_id: CallId,
        command: String,
        process_id: Option<u32>,
    },
    /// Mutation or modification of a file.
    FileChange {
        path: String,
        diff: String,
        added: u32,
        removed: u32,
    },
    /// MCP tool call.
    McpToolCall {
        server: String,
        tool: String,
        args: serde_json::Value,
    },
    /// Updated task plan.
    Plan { markdown: String },
    /// High-risk approval request.
    ApprovalRequest {
        request_id: Uuid,
        summary: String,
        risk: Risk,
    },
    /// Summary pointer for context compaction.
    ContextCompaction { summary_ref: ItemId },
    /// Retry attempt notification.
    Retry {
        attempt: u32,
        reason: String,
        delay_ms: u64,
    },
    /// Tail steering instruction.
    Steering { text: String },
}

/// Streamable incremental deltas.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Delta {
    /// Partial text token.
    Text { chunk: String },
    /// Partial reasoning token.
    Reasoning { chunk: String },
    /// Partial JSON fragment for tool arguments.
    ToolArgs { json_fragment: String },
    /// Partial stdout/stderr chunk.
    CommandOutput { chunk: String },
}

/// Final completion status of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Completed,
    Failed,
    Cancelled,
    Denied,
}

/// Reason why an agent turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    Interrupted,
    MaxTurns,
    DoomLoopAborted,
    PolicyDenied,
}

/// Typed event emitted onto the event bus.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    ThreadStarted {
        thread: ThreadId,
    },
    TurnStarted {
        turn: TurnId,
    },
    ItemStarted {
        turn: TurnId,
        item: ItemId,
        kind: ItemKind,
    },
    ItemDelta {
        item: ItemId,
        delta: Delta,
    },
    ItemCompleted {
        item: ItemId,
        kind: ItemKind,
        status: ItemStatus,
    },
    StepFinished {
        turn: TurnId,
        snapshot_hash: Option<String>,
        usage: Usage,
    },
    TurnCompleted {
        turn: TurnId,
        reason: StopReason,
    },
    Error {
        fatal: bool,
        message: String,
    },
}

// ---------- Operations (Client -> Core) ----------

/// Client operations dispatched to the agent core.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    UserTurn {
        text: String,
        attachments: Vec<Attachment>,
    },
    Interrupt {
        turn: TurnId,
    },
    Steer {
        text: String,
    },
    ApprovalDecision {
        request_id: Uuid,
        decision: Decision,
    },
    SetPermissionMode(PermissionMode),
    Rewind {
        to_step: u32,
        scope: RewindScope,
    },
    Compact,
    Shutdown,
}

/// Security permission execution modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum PermissionMode {
    #[default]
    Manual,
    AcceptEdits,
    Plan,
    Auto,
    DontAsk,
    BypassPermissions,
}

/// User approval decision response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    AllowOnce,
    AllowAlways,
    Deny,
}

/// Scope of rewind operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RewindScope {
    FilesOnly,
    ConversationOnly,
    Both,
}

/// Risk level classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    Medium,
    High,
}

/// User attachment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    pub path: String,
    pub mime: Option<String>,
}

// ---------- Normalized Usage ----------

/// Token usage tracking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_uncached: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub reasoning: u64,
}

impl Usage {
    /// Compute total prompt tokens across uncached and cached.
    pub fn prompt_total(&self) -> u64 {
        self.input_uncached + self.cache_read + self.cache_write
    }

    /// Compute fraction of prompt tokens served from cache.
    pub fn cache_hit_ratio(&self) -> f64 {
        let total = self.prompt_total();
        if total == 0 {
            0.0
        } else {
            self.cache_read as f64 / total as f64
        }
    }
}

// ---------- Provider Wire Fidelity ----------

/// Raw provider items preserved for KV cache reproducibility.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "provider", content = "blocks", rename_all = "snake_case")]
pub enum ProviderRaw {
    Anthropic(Vec<serde_json::Value>),
    OpenAi(Vec<serde_json::Value>),
    Gemini(Vec<serde_json::Value>),
}

/// Stored assistant turn.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AssistantTurn {
    pub items: Vec<ItemKind>,
    pub raw: ProviderRaw,
    pub usage: Usage,
}
