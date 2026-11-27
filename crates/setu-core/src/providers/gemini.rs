//! Google Gemini adapter with implicit caching and parallel thoughtSignature preservation.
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

pub struct GeminiProvider {
    api_key: String,
    model_name: String,
    base_url: Option<String>,
    client: reqwest::Client,
    capabilities: Capabilities,
}

impl GeminiProvider {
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

    /// Pre-flight validator: checks that parallel tool calls never interleave functionCall and functionResponse
    /// and that thoughtSignature is preserved on the first functionCall (P1-T4).
    pub fn validate_gemini_turns(raw_parts: &[serde_json::Value]) -> Result<(), ProviderError> {
        let mut seen_response = false;
        let mut first_fc = true;

        for part in raw_parts {
            if part.get("functionCall").is_some() {
                if seen_response {
                    return Err(ProviderError::InvalidRequest(
                        "Interleaved functionCall and functionResponse detected. Gemini requires all functionCall parts followed by all functionResponse parts.".into(),
                    ));
                }
                if first_fc {
                    first_fc = false;
                    // First functionCall should retain thoughtSignature if reasoning was emitted
                    if let Some(sig) = part.get("thoughtSignature")
                        && sig.as_str().unwrap_or("").is_empty()
                    {
                        return Err(ProviderError::InvalidRequest(
                            "thoughtSignature is empty on first functionCall".into(),
                        ));
                    }
                }
            } else if part.get("functionResponse").is_some() {
                seen_response = true;
            }
        }
        Ok(())
    }

    /// Build wire JSON payload for Gemini generateContent / streamGenerateContent.
    pub fn build_payload(&self, req: &ModelRequest) -> serde_json::Value {
        let mut contents = Vec::new();

        // Convert messages to Gemini contents structure
        for msg in &req.messages {
            match msg {
                ModelMessage::User { content } => {
                    contents.push(json!({
                        "role": "user",
                        "parts": [{ "text": content }]
                    }));
                }
                ModelMessage::Assistant { content, raw } => {
                    if let Some(ProviderRaw::Gemini(parts)) = raw {
                        contents.push(json!({
                            "role": "model",
                            "parts": parts
                        }));
                    } else {
                        contents.push(json!({
                            "role": "model",
                            "parts": [{ "text": content }]
                        }));
                    }
                }
                ModelMessage::ToolResult {
                    call_id: _,
                    content,
                    is_error: _,
                } => {
                    contents.push(json!({
                        "role": "user",
                        "parts": [{
                            "functionResponse": {
                                "name": "tool",
                                "response": { "result": content }
                            }
                        }]
                    }));
                }
            }
        }

        let mut payload = json!({
            "contents": contents,
            "systemInstruction": {
                "parts": [{ "text": req.system_prompt }]
            }
        });

        if !req.tools.is_empty() {
            let func_decls: Vec<_> = req
                .tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters
                    })
                })
                .collect();

            payload["tools"] = json!([{
                "functionDeclarations": func_decls
            }]);
        }

        payload
    }
}

#[async_trait]
impl Provider for GeminiProvider {
    fn id(&self) -> ProviderId {
        ProviderId::from("gemini")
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
        let url = if let Some(ref base) = self.base_url {
            let trimmed = base.trim_end_matches('/');
            format!(
                "{}/models/{}:streamGenerateContent?alt=sse&key={}",
                trimmed, self.model_name, self.api_key
            )
        } else {
            format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{}:streamGenerateContent?alt=sse&key={}",
                self.model_name, self.api_key
            )
        };

        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static("application/json"));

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
            let mut raw_parts = Vec::new();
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

                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&sse.data) {
                    if let Some(candidates) = val.get("candidates").and_then(|c| c.as_array())
                        && let Some(candidate) = candidates.first()
                            && let Some(parts) = candidate.get("content").and_then(|c| c.get("parts")).and_then(|p| p.as_array()) {
                                for part in parts {
                                    raw_parts.push(part.clone());
                                    if let Some(text) = part.get("text").and_then(|t| t.as_str()) {
                                        yield Ok(ModelEvent::TextDelta(text.to_string()));
                                    }
                                    if let Some(thought) = part.get("thought").and_then(|t| t.as_str()) {
                                        yield Ok(ModelEvent::ReasoningDelta(thought.to_string()));
                                    }
                                    if let Some(fc) = part.get("functionCall") {
                                        let name = fc.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
                                        let args = fc.get("args").cloned().unwrap_or(serde_json::Value::Null);
                                        yield Ok(ModelEvent::ToolCallCompleted {
                                            call_id: format!("gemini_{}", name),
                                            name,
                                            args,
                                        });
                                    }
                                }
                            }

                    if let Some(meta) = val.get("usageMetadata") {
                        let prompt_count = meta.get("promptTokenCount").and_then(|v| v.as_u64()).unwrap_or(0);
                        let cached_count = meta.get("cachedContentTokenCount").and_then(|v| v.as_u64()).unwrap_or(0);
                        let cand_count = meta.get("candidatesTokenCount").and_then(|v| v.as_u64()).unwrap_or(0);

                        usage.cache_read = cached_count;
                        usage.input_uncached = prompt_count.saturating_sub(cached_count);
                        usage.output = cand_count;
                    }
                }
            }

            yield Ok(ModelEvent::Usage(usage));
            yield Ok(ModelEvent::TurnDone {
                stop_reason: StopReason::EndTurn,
                raw: ProviderRaw::Gemini(raw_parts),
            });
        };

        Ok(Box::pin(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gemini_payload_structure() {
        let provider = GeminiProvider::new("test_key".into(), "gemini-2.5-pro".into());
        let req = ModelRequest {
            system_prompt: "System instruction".into(),
            messages: vec![ModelMessage::User {
                content: "Hello Gemini".into(),
            }],
            tools: vec![],
            reasoning_effort: None,
            temperature: None,
        };

        let payload = provider.build_payload(&req);
        assert_eq!(
            payload["systemInstruction"]["parts"][0]["text"],
            "System instruction"
        );
        assert_eq!(payload["contents"][0]["parts"][0]["text"], "Hello Gemini");
    }

    #[test]
    fn test_reject_interleaved_tool_calls() {
        let interleaved_parts = vec![
            json!({ "functionCall": { "name": "read_file" } }),
            json!({ "functionResponse": { "name": "read_file" } }),
            json!({ "functionCall": { "name": "edit_file" } }), // Interleaved!
        ];

        let res = GeminiProvider::validate_gemini_turns(&interleaved_parts);
        assert!(res.is_err());
        assert!(
            res.unwrap_err()
                .to_string()
                .contains("Interleaved functionCall and functionResponse")
        );
    }
}
