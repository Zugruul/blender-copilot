//! The Responses API client, for xAI and OpenAI.
//!
//! Both providers accept the same request (`model`, `store`, `input` with
//! role messages) and give the same reply (`output` items with
//! `output_text` parts, `usage` with cached and reasoning details). So one
//! client serves both; only the URL, the key variable and the price table
//! differ. OpenAI's Responses API is chosen over Chat Completions for this
//! reason, and because it has `"store": false`.

use std::fmt;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use super::{check_status, ChatReply, ChatRequest, LlmProvider, ProviderId};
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
    let usage: UsageJson = value
        .get("usage")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| CoreError::BadReply(e.to_string()))?
        .unwrap_or_default();
    let tokens = TokenCounts {
        input: usage.input_tokens,
        cached_input: usage.input_tokens_details.map_or(0, |d| d.cached_tokens),
        output: usage.output_tokens,
        reasoning: usage
            .output_tokens_details
            .map_or(0, |d| d.reasoning_tokens),
    };
    Ok(ChatReply { text, tokens })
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
