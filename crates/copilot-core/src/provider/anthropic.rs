//! The Anthropic Messages API client (Claude).
//!
//! Request: `POST https://api.anthropic.com/v1/messages` with the headers
//! `x-api-key` and `anthropic-version: 2026-10-21`. The system prompt is the
//! top-level `system` field, not a message. Effort is `low`: a copilot needs
//! short, fast answers. No `thinking`, `temperature`, `top_p` or `top_k` is
//! sent (the current models reject the last three, and thinking stays at
//! the model default). Claude Sonnet 5.5 and Claude Opus 5.5 ask for the
//! server-side fallback (`fallbacks: "default"`), so a refused request gets
//! a second model instead of no answer.
//!
//! Reply: the `text` blocks of `content` (thinking blocks are skipped).
//! `stop_reason: "refusal"` is checked before the content. `usage.input_tokens`
//! does not hold cache reads, so the cache read and write counts are added to
//! the input count.
//!
//! Source of the request shape: the `claude-api` skill (cURL reference,
//! models table cached 2026-11-03), read on 2026-12-06.

use std::fmt;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use super::{check_status, ChatReply, ChatRequest, LlmProvider, ProviderId};
use crate::accounting::TokenCounts;
use crate::error::CoreError;
use crate::llm::{KeySource, Transport};

/// The Messages API endpoint.
pub const URL: &str = "https://api.anthropic.com/v1/messages";

/// The API version header value.
pub const API_VERSION: &str = "2026-10-21";

/// `max_tokens` of a request. A non-streaming request can take this many
/// within the HTTP timeout; short copilot answers use far fewer.
pub const MAX_TOKENS: u32 = 16_000;

/// The beta header value of the server-side fallback.
pub const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// Models that ask for the server-side fallback.
const FALLBACK_MODELS: &[&str] = &["claude-sonnet-5-5", "claude-opus-5-5"];

/// The Anthropic client.
pub struct AnthropicClient {
    transport: Arc<dyn Transport>,
    keys: KeySource,
}

impl AnthropicClient {
    /// Creates the client; the key comes from `ANTHROPIC_API_KEY`.
    pub fn new(transport: Arc<dyn Transport>, keys: KeySource) -> Self {
        AnthropicClient { transport, keys }
    }
}

impl fmt::Debug for AnthropicClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicClient")
            .field("url", &URL)
            .field("keys", &self.keys)
            .finish_non_exhaustive()
    }
}

impl LlmProvider for AnthropicClient {
    fn id(&self) -> ProviderId {
        ProviderId::Anthropic
    }

    fn complete(&self, request: &ChatRequest) -> Result<ChatReply, CoreError> {
        let id = ProviderId::Anthropic;
        let key = self.keys.key(id).ok_or(CoreError::MissingApiKey(id))?;
        let mut headers = vec![
            ("x-api-key", key),
            ("anthropic-version", API_VERSION.to_string()),
        ];
        let fallback = FALLBACK_MODELS.contains(&request.model.as_str());
        if fallback {
            headers.push(("anthropic-beta", FALLBACK_BETA.to_string()));
        }
        let reply = self
            .transport
            .post_json(URL, &headers, &request_body(request, fallback))?;
        check_status(id, reply.status)?;
        parse_body(&reply.body)
    }
}

/// The JSON body of a Messages API request.
pub fn request_body(request: &ChatRequest, fallback: bool) -> String {
    let messages: Vec<Value> = request
        .messages
        .iter()
        .map(|m| json!({"role": m.role.as_str(), "content": m.content}))
        .collect();
    let mut body = json!({
        "model": request.model,
        "max_tokens": MAX_TOKENS,
        "system": request.system,
        "messages": messages,
        "output_config": {"effort": "low"},
    });
    if fallback {
        body["fallbacks"] = json!("default");
    }
    body.to_string()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct UsageJson {
    input_tokens: u64,
    output_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation_input_tokens: u64,
}

/// Reads a Messages API reply body: the text and the token counts.
pub fn parse_body(body: &str) -> Result<ChatReply, CoreError> {
    let value: Value =
        serde_json::from_str(body).map_err(|e| CoreError::BadReply(e.to_string()))?;
    if value.get("stop_reason").and_then(Value::as_str) == Some("refusal") {
        return Err(CoreError::BadReply(
            "the model declined this question".to_string(),
        ));
    }
    let text: Vec<&str> = value
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect();
    let text = text.join("\n");
    if text.trim().is_empty() {
        return Err(CoreError::BadReply("the reply has no text".to_string()));
    }
    let usage: UsageJson = value
        .get("usage")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| CoreError::BadReply(e.to_string()))?
        .unwrap_or_default();
    let tokens = TokenCounts {
        input: usage.input_tokens
            + usage.cache_read_input_tokens
            + usage.cache_creation_input_tokens,
        cached_input: usage.cache_read_input_tokens,
        output: usage.output_tokens,
        reasoning: 0,
    };
    Ok(ChatReply { text, tokens })
}
