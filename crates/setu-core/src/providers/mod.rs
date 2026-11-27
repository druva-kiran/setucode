//! Multi-provider abstractions and normalization layer.
use async_trait::async_trait;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use setu_protocol::{ProviderRaw, StopReason, Usage};
use std::fmt;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

pub mod anthropic;
pub mod gemini;
pub mod openai;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProviderId(pub String);

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<&str> for ProviderId {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capabilities {
    pub supports_thinking: bool,
    pub supports_parallel_tools: bool,
    pub max_context_tokens: usize,
    pub max_output_tokens: usize,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            supports_thinking: true,
            supports_parallel_tools: true,
            max_context_tokens: 200_000,
            max_output_tokens: 8_192,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum ModelMessage {
    User {
        content: String,
    },
    Assistant {
        content: String,
        #[serde(default)]
        raw: Option<ProviderRaw>,
    },
    ToolResult {
        call_id: String,
        content: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRequest {
    pub system_prompt: String,
    pub messages: Vec<ModelMessage>,
    pub tools: Vec<ToolDefinition>,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ModelEvent {
    TextDelta(String),
    ReasoningDelta(String),
    SignatureDelta(String),
    ToolCallStart {
        call_id: String,
        name: String,
    },
    ToolCallDelta {
        call_id: String,
        args_json_fragment: String,
    },
    ToolCallCompleted {
        call_id: String,
        name: String,
        args: serde_json::Value,
    },
    Usage(Usage),
    TurnDone {
        stop_reason: StopReason,
        raw: ProviderRaw,
    },
}

#[derive(Debug, Error, Clone)]
pub enum ProviderError {
    #[error("Rate limited (retry after {retry_after_ms:?} ms)")]
    RateLimited { retry_after_ms: Option<u64> },
    #[error("Transient provider error: {0}")]
    Transient(String),
    #[error("Context window overflow: {0}")]
    ContextOverflow(String),
    #[error("Authentication failure: {0}")]
    Auth(String),
    #[error("Invalid request: {0}")]
    InvalidRequest(String),
    #[error("Request cancelled")]
    Cancelled,
}

/// Pure error classifier from HTTP status and response body.
pub fn classify_http_error(status: u16, body: &str) -> ProviderError {
    if status == 401 || status == 403 {
        return ProviderError::Auth(format!("Status {status}: {body}"));
    }
    if status == 429 {
        return ProviderError::RateLimited {
            retry_after_ms: None,
        };
    }
    if (500..600).contains(&status) {
        return ProviderError::Transient(format!("Status {status}: {body}"));
    }
    let body_lower = body.to_lowercase();
    if body_lower.contains("context_length_exceeded")
        || body_lower.contains("maximum context length")
        || body_lower.contains("prompt is too long")
        || body_lower.contains("too many tokens")
    {
        return ProviderError::ContextOverflow(body.to_string());
    }
    ProviderError::InvalidRequest(format!("Status {status}: {body}"))
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> ProviderId;
    fn capabilities(&self) -> &Capabilities;
    async fn stream(
        &self,
        req: ModelRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ModelEvent, ProviderError>>, ProviderError>;
}

/// Cross-Provider History Guard (P1-T5):
/// Tags turns with ProviderRaw. If switching providers, check compatibility.
pub fn is_compatible_history(raw: &ProviderRaw, current_provider: &str) -> bool {
    matches!(
        (raw, current_provider),
        (ProviderRaw::Anthropic(_), "anthropic")
            | (ProviderRaw::OpenAi(_), "openai")
            | (ProviderRaw::Gemini(_), "gemini")
    )
}

/// Normalize history when switching providers mid-thread by stripping incompatible foreign raw blocks (P1-T5).
pub fn sanitize_cross_provider_history(
    messages: &[ModelMessage],
    target_provider: &str,
) -> Vec<ModelMessage> {
    messages
        .iter()
        .map(|msg| match msg {
            ModelMessage::Assistant { content, raw } => {
                if let Some(r) = raw {
                    if is_compatible_history(r, target_provider) {
                        ModelMessage::Assistant {
                            content: content.clone(),
                            raw: Some(r.clone()),
                        }
                    } else {
                        ModelMessage::Assistant {
                            content: content.clone(),
                            raw: None,
                        }
                    }
                } else {
                    msg.clone()
                }
            }
            other => other.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cross_provider_sanitization() {
        let anthropic_raw = ProviderRaw::Anthropic(vec![serde_json::json!({"thinking": "secret"})]);
        let messages = vec![
            ModelMessage::User {
                content: "hi".into(),
            },
            ModelMessage::Assistant {
                content: "response".into(),
                raw: Some(anthropic_raw.clone()),
            },
        ];

        // Compatible target
        let preserved = sanitize_cross_provider_history(&messages, "anthropic");
        if let ModelMessage::Assistant { raw, .. } = &preserved[1] {
            assert!(raw.is_some());
        }

        // Incompatible target
        let sanitized = sanitize_cross_provider_history(&messages, "openai");
        if let ModelMessage::Assistant { raw, .. } = &sanitized[1] {
            assert!(raw.is_none());
        }
    }
}
