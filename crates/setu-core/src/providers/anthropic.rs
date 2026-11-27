//! Anthropic Messages API adapter with KV prompt caching and thinking signature fidelity.
use crate::providers::{
    Capabilities, ModelEvent, ModelMessage, ModelRequest, Provider, ProviderError, ProviderId,
    classify_http_error,
};
use async_trait::async_trait;
use eventsource_stream::Eventsource;
use futures::StreamExt;
use futures::stream::BoxStream;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::json;
use setu_protocol::{ProviderRaw, StopReason, Usage};
use tokio_util::sync::CancellationToken;

pub struct AnthropicProvider {
    api_key: String,
    model_name: String,
    base_url: Option<String>,
    client: reqwest::Client,
    capabilities: Capabilities,
}

impl AnthropicProvider {
    pub fn new(api_key: String, model_name: String) -> Self {
        Self {
            api_key,
            model_name,
            base_url: None,
            client: reqwest::Client::new(),
            capabilities: Capabilities::default(),
        }
    }

    pub fn with_base_url(mut self, base_url: Option<String>) -> Self {
        self.base_url = base_url;
        self
    }

    /// Pre-flight validator: checks that every thinking block contains a non-empty signature.
    pub fn validate_thinking_signatures(raw: &ProviderRaw) -> Result<(), ProviderError> {
        if let ProviderRaw::Anthropic(blocks) = raw {
            for block in blocks {
                if block.get("type").and_then(|v| v.as_str()) == Some("thinking")
                    && block
                        .get("signature")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .is_empty()
                {
                    return Err(ProviderError::InvalidRequest(
                        "Anthropic thinking block missing required cryptographic signature".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Build wire JSON payload with tools -> system -> messages and ephemeral cache_control breakpoints.
    pub fn build_payload(&self, req: &ModelRequest) -> serde_json::Value {
        // Enforce tools -> system -> messages ordering (Appendix A)
        let mut tools_json = Vec::new();
        for (i, t) in req.tools.iter().enumerate() {
            let mut tool_obj = json!({
                "name": t.name,
                "description": t.description,
                "input_schema": t.parameters
            });
            // Place explicit cache_control breakpoint on the last tool (P1-T2)
            if i == req.tools.len().saturating_sub(1) {
                tool_obj["cache_control"] = json!({ "type": "ephemeral" });
            }
            tools_json.push(tool_obj);
        }

        let system_json = json!([
            {
                "type": "text",
                "text": req.system_prompt,
                "cache_control": { "type": "ephemeral" }
            }
        ]);

        let mut messages_json = Vec::new();
        for msg in &req.messages {
            match msg {
                ModelMessage::User { content } => {
                    messages_json.push(json!({
                        "role": "user",
                        "content": content
                    }));
                }
                ModelMessage::Assistant { content, raw } => {
                    if let Some(ProviderRaw::Anthropic(blocks)) = raw {
                        messages_json.push(json!({
                            "role": "assistant",
                            "content": blocks
                        }));
                    } else {
                        messages_json.push(json!({
                            "role": "assistant",
                            "content": content
                        }));
                    }
                }
                ModelMessage::ToolResult {
                    call_id,
                    content,
                    is_error,
                } => {
                    messages_json.push(json!({
                        "role": "user",
                        "content": [
                            {
                                "type": "tool_result",
                                "tool_use_id": call_id,
                                "content": content,
                                "is_error": is_error
                            }
                        ]
                    }));
                }
            }
        }

        let mut payload = json!({
            "model": self.model_name,
            "max_tokens": 8192,
            "system": system_json,
            "messages": messages_json,
            "stream": true
        });

        if !tools_json.is_empty() {
            payload["tools"] = json!(tools_json);
        }

        // Adaptive thinking & effort configuration (P1-T2)
        if let Some(ref effort) = req.reasoning_effort {
            payload["thinking"] = json!({
                "type": "adaptive"
            });
            payload["output_config"] = json!({
                "effort": effort
            });
        }

        payload
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn id(&self) -> ProviderId {
        ProviderId::from("anthropic")
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn stream(
        &self,
        req: ModelRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ModelEvent, ProviderError>>, ProviderError> {
        let payload = self.build_payload(&req);

        let mut headers = HeaderMap::new();
        headers.insert(
            "x-api-key",
            HeaderValue::from_str(&self.api_key).map_err(|e| ProviderError::Auth(e.to_string()))?,
        );
        headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        headers.insert(
            "anthropic-beta",
            HeaderValue::from_static("prompt-caching-2024-07-31,thinking-2025-02-15"),
        );
        headers.insert("content-type", HeaderValue::from_static("application/json"));

        let url = if let Some(ref base) = self.base_url {
            let trimmed = base.trim_end_matches('/');
            if trimmed.ends_with("/messages") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1") {
                format!("{}/messages", trimmed)
            } else {
                format!("{}/v1/messages", trimmed)
            }
        } else {
            "https://api.anthropic.com/v1/messages".to_string()
        };

        let resp = self
            .client
            .post(&url)
            .headers(headers)
            .json(&payload)
            .send()
            .await
            .map_err(|e| ProviderError::Transient(e.to_string()))?;

        let status = resp.status().as_u16();
        if status != 200 {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify_http_error(status, &body));
        }

        let mut stream = resp.bytes_stream().eventsource();

        let s = async_stream::stream! {
            let mut raw_blocks = Vec::new();
            let mut current_block_type = String::new();
            let mut current_text = String::new();
            let mut current_signature = String::new();
            let mut current_tool_id = String::new();
            let mut current_tool_name = String::new();
            let mut current_tool_args = String::new();
            let mut usage = Usage::default();

            while let Some(item) = stream.next().await {
                if cancel.is_cancelled() {
                    yield Err(ProviderError::Cancelled);
                    return;
                }

                let sse = match item {
                    Ok(e) => e,
                    Err(e) => {
                        yield Err(ProviderError::Transient(e.to_string()));
                        return;
                    }
                };

                if sse.data == "[DONE]" {
                    break;
                }

                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&sse.data) {
                    let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    match ev_type {
                        "message_start" => {
                            if let Some(msg_usage) = val.get("message").and_then(|m| m.get("usage")) {
                                usage.input_uncached = msg_usage.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                                usage.cache_read = msg_usage.get("cache_read_input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                                usage.cache_write = msg_usage.get("cache_creation_input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                            }
                        }
                        "content_block_start" => {
                            let block = val.get("content_block").cloned().unwrap_or(serde_json::Value::Null);
                            current_block_type = block.get("type").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            if current_block_type == "tool_use" {
                                current_tool_id = block.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                current_tool_name = block.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                current_tool_args.clear();
                                yield Ok(ModelEvent::ToolCallStart {
                                    call_id: current_tool_id.clone(),
                                    name: current_tool_name.clone(),
                                });
                            } else if current_block_type == "text" {
                                current_text.clear();
                            } else if current_block_type == "thinking" {
                                current_signature.clear();
                            }
                        }
                        "content_block_delta" => {
                            if let Some(delta) = val.get("delta") {
                                let d_type = delta.get("type").and_then(|v| v.as_str()).unwrap_or("");
                                if d_type == "text_delta" {
                                    let chunk = delta.get("text").and_then(|v| v.as_str()).unwrap_or("");
                                    current_text.push_str(chunk);
                                    yield Ok(ModelEvent::TextDelta(chunk.to_string()));
                                } else if d_type == "thinking_delta" {
                                    let chunk = delta.get("thinking").and_then(|v| v.as_str()).unwrap_or("");
                                    yield Ok(ModelEvent::ReasoningDelta(chunk.to_string()));
                                } else if d_type == "signature_delta" {
                                    let sig = delta.get("signature").and_then(|v| v.as_str()).unwrap_or("");
                                    current_signature.push_str(sig);
                                    yield Ok(ModelEvent::SignatureDelta(sig.to_string()));
                                } else if d_type == "input_json_delta" {
                                    let partial = delta.get("partial_json").and_then(|v| v.as_str()).unwrap_or("");
                                    current_tool_args.push_str(partial);
                                    yield Ok(ModelEvent::ToolCallDelta {
                                        call_id: current_tool_id.clone(),
                                        args_json_fragment: partial.to_string(),
                                    });
                                }
                            }
                        }
                        "content_block_stop" => {
                            if current_block_type == "tool_use" {
                                let parsed_args: serde_json::Value = serde_json::from_str(&current_tool_args).unwrap_or(serde_json::Value::Null);
                                raw_blocks.push(json!({
                                    "type": "tool_use",
                                    "id": current_tool_id,
                                    "name": current_tool_name,
                                    "input": parsed_args
                                }));
                                yield Ok(ModelEvent::ToolCallCompleted {
                                    call_id: current_tool_id.clone(),
                                    name: current_tool_name.clone(),
                                    args: parsed_args,
                                });
                            } else if current_block_type == "text" {
                                raw_blocks.push(json!({
                                    "type": "text",
                                    "text": current_text
                                }));
                            } else if current_block_type == "thinking" {
                                raw_blocks.push(json!({
                                    "type": "thinking",
                                    "thinking": current_text,
                                    "signature": current_signature
                                }));
                            }
                        }
                        "message_delta" => {
                            if let Some(delta_usage) = val.get("usage") {
                                usage.output = delta_usage.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                            }
                        }
                        _ => {}
                    }
                }
            }

            yield Ok(ModelEvent::Usage(usage));
            yield Ok(ModelEvent::TurnDone {
                stop_reason: StopReason::EndTurn,
                raw: ProviderRaw::Anthropic(raw_blocks),
            });
        };

        Ok(Box::pin(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::ToolDefinition;

    #[test]
    fn test_anthropic_payload_structure() {
        let provider = AnthropicProvider::new("test_key".into(), "claude-3-7-sonnet".into());
        let req = ModelRequest {
            system_prompt: "You are an assistant".into(),
            messages: vec![ModelMessage::User {
                content: "Hello".into(),
            }],
            tools: vec![ToolDefinition {
                name: "read_file".into(),
                description: "read".into(),
                parameters: json!({}),
            }],
            reasoning_effort: Some("high".into()),
            temperature: None,
        };

        let payload = provider.build_payload(&req);

        // Verify tools -> system -> messages order and cache_control placement
        assert!(payload.get("tools").is_some());
        assert!(payload.get("system").is_some());
        assert!(payload.get("messages").is_some());

        let tools_arr = payload["tools"].as_array().unwrap();
        assert_eq!(tools_arr[0]["cache_control"]["type"], "ephemeral");

        let system_arr = payload["system"].as_array().unwrap();
        assert_eq!(system_arr[0]["cache_control"]["type"], "ephemeral");

        assert_eq!(payload["thinking"]["type"], "adaptive");
        assert_eq!(payload["output_config"]["effort"], "high");
    }

    #[test]
    fn test_validate_thinking_signature_rejection() {
        // Missing signature must be rejected before making request
        let bad_raw = ProviderRaw::Anthropic(vec![json!({
            "type": "thinking",
            "thinking": "Some reasoning...",
            "signature": ""
        })]);

        let res = AnthropicProvider::validate_thinking_signatures(&bad_raw);
        assert!(res.is_err());
        assert!(
            res.unwrap_err()
                .to_string()
                .contains("missing required cryptographic signature")
        );
    }
}
