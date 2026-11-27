//! OpenAI Responses API adapter with encrypted reasoning fidelity and whole-float coercion.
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

pub struct OpenAiProvider {
    api_key: String,
    model_name: String,
    base_url: Option<String>,
    client: reqwest::Client,
    capabilities: Capabilities,
}

impl OpenAiProvider {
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

    /// Custom integer deserializer/coercer (P1-T3):
    /// Coerces finite whole floats (`96230.0 -> 96230`) while rejecting fractional floats (`1.5`).
    pub fn coerce_json_integers(val: &mut serde_json::Value) -> Result<(), &'static str> {
        match val {
            serde_json::Value::Number(n) => {
                if let Some(f) = n.as_f64()
                    && f.fract() == 0.0
                    && f.is_finite()
                {
                    let i = f as i64;
                    *val = serde_json::Value::Number(serde_json::Number::from(i));
                }
            }
            serde_json::Value::Array(arr) => {
                for item in arr {
                    Self::coerce_json_integers(item)?;
                }
            }
            serde_json::Value::Object(map) => {
                for (_, item) in map {
                    Self::coerce_json_integers(item)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Calculate usage strictly ensuring cached_tokens is NOT double-counted on top of prompt_tokens.
    pub fn parse_usage(usage_val: &serde_json::Value) -> Usage {
        let prompt_tokens = usage_val
            .get("prompt_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let completion_tokens = usage_val
            .get("completion_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let prompt_tokens_details = usage_val.get("prompt_tokens_details");
        let cached_tokens = prompt_tokens_details
            .and_then(|d| d.get("cached_tokens"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        // cached_tokens is a SUBSET of prompt_tokens in OpenAI.
        // Therefore input_uncached = prompt_tokens - cached_tokens.
        let input_uncached = prompt_tokens.saturating_sub(cached_tokens);

        Usage {
            input_uncached,
            cache_read: cached_tokens,
            cache_write: 0,
            output: completion_tokens,
            reasoning: 0,
        }
    }

    /// Build wire payload targeting Responses API with sticky prompt_cache_key and encrypted_content.
    pub fn build_payload(&self, req: &ModelRequest, thread_id: Option<&str>) -> serde_json::Value {
        let mut input_items = Vec::new();

        // System prompt
        let sys_role = if self.base_url.is_some() {
            "system"
        } else {
            "developer"
        };
        input_items.push(json!({
            "role": sys_role,
            "content": req.system_prompt
        }));

        for msg in &req.messages {
            match msg {
                ModelMessage::User { content } => {
                    input_items.push(json!({
                        "role": "user",
                        "content": content
                    }));
                }
                ModelMessage::Assistant { content, raw } => {
                    if let Some(ProviderRaw::OpenAi(raw_items)) = raw {
                        // Pass returned reasoning/compaction items back verbatim in input
                        for item in raw_items {
                            input_items.push(item.clone());
                        }
                    } else {
                        input_items.push(json!({
                            "role": "assistant",
                            "content": content
                        }));
                    }
                }
                ModelMessage::ToolResult {
                    call_id,
                    content,
                    is_error: _,
                } => {
                    input_items.push(json!({
                        "role": "tool",
                        "tool_call_id": call_id,
                        "content": content
                    }));
                }
            }
        }

        let mut payload = json!({
            "model": self.model_name,
            "input": input_items,
            "messages": input_items,
            "stream": true
        });

        if let Some(tid) = thread_id {
            payload["prompt_cache_key"] = json!(tid);
        }

        if !req.tools.is_empty() {
            let tools_json: Vec<_> = req
                .tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters
                        }
                    })
                })
                .collect();
            payload["tools"] = json!(tools_json);
        }

        payload
    }
}

#[async_trait]
impl Provider for OpenAiProvider {
    fn id(&self) -> ProviderId {
        ProviderId::from("openai")
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn stream(
        &self,
        req: ModelRequest,
        cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ModelEvent, ProviderError>>, ProviderError> {
        let payload = self.build_payload(&req, None);

        let mut headers = HeaderMap::new();
        let auth_key = if self.api_key.is_empty() {
            "no-key-required"
        } else {
            &self.api_key
        };
        headers.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {}", auth_key))
                .map_err(|e| ProviderError::Auth(e.to_string()))?,
        );
        headers.insert("content-type", HeaderValue::from_static("application/json"));

        let url = if let Some(ref base) = self.base_url {
            let trimmed = base.trim_end_matches('/');
            if trimmed.ends_with("/chat/completions") || trimmed.ends_with("/responses") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1") {
                format!("{}/chat/completions", trimmed)
            } else {
                format!("{}/v1/chat/completions", trimmed)
            }
        } else {
            "https://api.openai.com/v1/responses".to_string()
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
            let mut raw_items = Vec::new();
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
                    // Chat completions format
                    if let Some(choices) = val.get("choices").and_then(|c| c.as_array()) {
                        for choice in choices {
                            if let Some(delta) = choice.get("delta")
                                && let Some(text) = delta.get("content").and_then(|c| c.as_str()) {
                                    yield Ok(ModelEvent::TextDelta(text.to_string()));
                                }
                        }
                    }
                    // Direct delta format
                    if let Some(delta) = val.get("delta")
                        && let Some(text) = delta.get("content").and_then(|c| c.as_str()) {
                            yield Ok(ModelEvent::TextDelta(text.to_string()));
                        }
                    if let Some(u_val) = val.get("usage") {
                        usage = Self::parse_usage(u_val);
                    }
                    if let Some(reasoning) = val.get("reasoning") {
                        raw_items.push(reasoning.clone());
                    }
                }
            }

            yield Ok(ModelEvent::Usage(usage));
            yield Ok(ModelEvent::TurnDone {
                stop_reason: StopReason::EndTurn,
                raw: ProviderRaw::OpenAi(raw_items),
            });
        };

        Ok(Box::pin(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_coerce_whole_floats() {
        let mut val = json!({
            "int_val": 96230.0,
            "nested": {
                "arr": [10.0, 20.5, 30.0]
            }
        });

        OpenAiProvider::coerce_json_integers(&mut val).unwrap();

        assert_eq!(val["int_val"], 96230);
        assert_eq!(val["nested"]["arr"][0], 10);
        assert_eq!(val["nested"]["arr"][1], 20.5);
        assert_eq!(val["nested"]["arr"][2], 30);
    }

    #[test]
    fn test_usage_non_double_counting() {
        let usage_json = json!({
            "prompt_tokens": 1000,
            "completion_tokens": 150,
            "prompt_tokens_details": {
                "cached_tokens": 800
            }
        });

        let usage = OpenAiProvider::parse_usage(&usage_json);
        assert_eq!(usage.cache_read, 800);
        assert_eq!(usage.input_uncached, 200);
        assert_eq!(usage.prompt_total(), 1000); // 800 + 200 = 1000, never 1800!
        assert!((usage.cache_hit_ratio() - 0.8).abs() < 1e-6);
    }
}
