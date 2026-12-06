//! The Responses API client, for xAI and OpenAI.
//!
//! Both providers accept the same request (`model`, `store`, `input` with
//! role messages) and give the same reply (`output` items with
//! `output_text` parts, `usage` with cached and reasoning details). So one
//! client serves both; only the URL, the key variable and the price table
//! differ. OpenAI's Responses API is chosen over Chat Completions for this
//! reason, and because it has `"store": false`.
//!
//! Streaming (`"stream": true`): `response.output_text.delta` holds a text
//! piece, `response.completed` (or `response.incomplete`) holds the whole
//! response with its usage and ends the reply, and `response.failed` or an
//! `error` event ends it with an error.

use std::fmt;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    check_status, error_text, run_sse, ChatReply, ChatRequest, Flow, LlmProvider, ProviderId,
    StreamReply,
};
use crate::accounting::TokenCounts;
use crate::error::CoreError;
use crate::llm::{KeySource, Transport};

/// The xAI Responses API endpoint.
pub const XAI_URL: &str = "https://api.x.ai/v1/responses";

/// The OpenAI Responses API endpoint.
pub const OPENAI_URL: &str = "https://api.openai.com/v1/responses";

/// A Responses API client for one provider.
pub struct ResponsesClient {
    id: ProviderId,
    url: &'static str,
    transport: Arc<dyn Transport>,
    keys: KeySource,
}

impl ResponsesClient {
    /// The xAI client: [`XAI_URL`], key from `XAI_API_KEY`.
    pub fn xai(transport: Arc<dyn Transport>, keys: KeySource) -> Self {
        ResponsesClient {
            id: ProviderId::Xai,
            url: XAI_URL,
            transport,
            keys,
        }
    }

    /// The OpenAI client: [`OPENAI_URL`], key from `OPENAI_API_KEY`.
    pub fn openai(transport: Arc<dyn Transport>, keys: KeySource) -> Self {
        ResponsesClient {
            id: ProviderId::OpenAi,
            url: OPENAI_URL,
            transport,
            keys,
        }
    }
}

impl fmt::Debug for ResponsesClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponsesClient")
            .field("provider", &self.id)
            .field("url", &self.url)
            .field("keys", &self.keys)
            .finish_non_exhaustive()
    }
}

impl LlmProvider for ResponsesClient {
    fn id(&self) -> ProviderId {
        self.id
    }

    fn complete(&self, request: &ChatRequest) -> Result<ChatReply, CoreError> {
        let key = self
            .keys
            .key(self.id)
            .ok_or(CoreError::MissingApiKey(self.id))?;
        let headers = [("Authorization", format!("Bearer {key}"))];
        let reply = self
            .transport
            .post_json(self.url, &headers, &request_body(request))?;
        check_status(self.id, reply.status)?;
        parse_body(&reply.body)
    }

    fn stream(
        &self,
        request: &ChatRequest,
        on_delta: &mut dyn FnMut(&str),
        stop: &AtomicBool,
    ) -> Result<StreamReply, CoreError> {
        let key = self
            .keys
            .key(self.id)
            .ok_or(CoreError::MissingApiKey(self.id))?;
        let headers = [("Authorization", format!("Bearer {key}"))];
        let mut body: Value = serde_json::from_str(&request_body(request))
            .map_err(|e| CoreError::BadReply(e.to_string()))?;
        body["stream"] = json!(true);
        let mut text = String::new();
        let mut tokens = TokenCounts::default();
        let stopped = run_sse(
            self.transport.as_ref(),
            self.id,
            self.url,
            &headers,
            &body.to_string(),
            stop,
            &mut |event| {
                if event.data.trim() == "[DONE]" {
                    return Ok(Flow::Done);
                }
                let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
                    return Ok(Flow::More);
                };
                match value["type"].as_str().unwrap_or(event.event.as_str()) {
                    "response.output_text.delta" => {
                        if let Some(piece) = value["delta"].as_str() {
                            text.push_str(piece);
                            on_delta(piece);
                        }
                    }
                    "response.completed" | "response.incomplete" => {
                        let response = &value["response"];
                        tokens = usage_tokens(response)?;
                        if text.is_empty() {
                            // No deltas came: the whole text is in the response.
                            if let Some(whole) = reply_text(response) {
                                on_delta(&whole);
                                text = whole;
                            }
                        }
                        return Ok(Flow::Done);
                    }
                    "response.failed" => {
                        let error = &value["response"]["error"];
                        return Err(CoreError::BadReply(error_text(
                            error["code"].as_str().unwrap_or("failed"),
                            error["message"].as_str().unwrap_or(""),
                        )));
                    }
                    "error" => {
                        let error = if value["error"].is_object() {
                            &value["error"]
                        } else {
                            &value
                        };
                        return Err(CoreError::BadReply(error_text(
                            error["code"]
                                .as_str()
                                .or_else(|| error["type"].as_str())
                                .unwrap_or("error"),
                            error["message"].as_str().unwrap_or(""),
                        )));
                    }
                    _ => {}
                }
                Ok(Flow::More)
            },
        )?;
        if !stopped && text.trim().is_empty() {
            return Err(CoreError::BadReply(
                "the reply has no output text".to_string(),
            ));
        }
        Ok(StreamReply {
            reply: ChatReply { text, tokens },
            stopped,
        })
    }
}

/// The JSON body: the system message, the conversation, `"store": false`.
pub fn request_body(request: &ChatRequest) -> String {
    let mut input = vec![json!({"role": "system", "content": request.system})];
    input.extend(
        request
            .messages
            .iter()
            .map(|m| json!({"role": m.role.as_str(), "content": m.content})),
    );
    json!({"model": request.model, "store": false, "input": input}).to_string()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct UsageJson {
    input_tokens: u64,
    output_tokens: u64,
    input_tokens_details: Option<InputDetails>,
    output_tokens_details: Option<OutputDetails>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct InputDetails {
    cached_tokens: u64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OutputDetails {
    reasoning_tokens: u64,
}

/// Reads a Responses API reply body: the text and the token counts.
pub fn parse_body(body: &str) -> Result<ChatReply, CoreError> {
    let value: Value =
        serde_json::from_str(body).map_err(|e| CoreError::BadReply(e.to_string()))?;
    let text = reply_text(&value)
        .ok_or_else(|| CoreError::BadReply("the reply has no output text".to_string()))?;
    Ok(ChatReply {
        text,
        tokens: usage_tokens(&value)?,
    })
}

/// The token counts of the `usage` field of a response.
fn usage_tokens(value: &Value) -> Result<TokenCounts, CoreError> {
    let usage: UsageJson = value
        .get("usage")
        .filter(|u| !u.is_null())
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| CoreError::BadReply(e.to_string()))?
        .unwrap_or_default();
    Ok(TokenCounts {
        input: usage.input_tokens,
        cached_input: usage.input_tokens_details.map_or(0, |d| d.cached_tokens),
        output: usage.output_tokens,
        reasoning: usage
            .output_tokens_details
            .map_or(0, |d| d.reasoning_tokens),
    })
}

/// The text of all `output_text` parts of `message` items, or the top-level
/// `output_text` field.
fn reply_text(value: &Value) -> Option<String> {
    let mut parts = Vec::new();
    let messages = value
        .get("output")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("message"));
    for item in messages {
        let texts = item
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|part| part.get("type").and_then(Value::as_str) == Some("output_text"))
            .filter_map(|part| part.get("text").and_then(Value::as_str));
        parts.extend(texts.map(str::to_string));
    }
    if parts.is_empty() {
        if let Some(text) = value.get("output_text").and_then(Value::as_str) {
            parts.push(text.to_string());
        }
    }
    let text = parts.join("\n");
    (!text.trim().is_empty()).then_some(text)
}
