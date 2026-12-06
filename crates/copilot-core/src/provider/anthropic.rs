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
//! Streaming (`"stream": true`): `message_start` holds the input usage,
//! `content_block_delta` with a `text_delta` holds a text piece (thinking
//! deltas are skipped), `message_delta` holds the stop reason and the output
//! usage, `message_stop` ends the reply, and an `error` event ends it with
//! an error.
//!
//! Source of the request shape: the `claude-api` skill (cURL reference,
//! models table cached 2026-11-03), read on 2026-12-06.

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
        let (headers, fallback) = self.headers(request)?;
        let reply = self
            .transport
            .post_json(URL, &headers, &request_body(request, fallback))?;
        check_status(ProviderId::Anthropic, reply.status)?;
        parse_body(&reply.body)
    }

    fn stream(
        &self,
        request: &ChatRequest,
        on_delta: &mut dyn FnMut(&str),
        stop: &AtomicBool,
    ) -> Result<StreamReply, CoreError> {
        let (headers, fallback) = self.headers(request)?;
        let mut body: Value = serde_json::from_str(&request_body(request, fallback))
            .map_err(|e| CoreError::BadReply(e.to_string()))?;
        body["stream"] = json!(true);
        let mut text = String::new();
        let mut usage = UsageJson::default();
        let stopped = run_sse(
            self.transport.as_ref(),
            ProviderId::Anthropic,
            URL,
            &headers,
            &body.to_string(),
            stop,
            &mut |event| {
                let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
                    return Ok(Flow::More);
                };
                match value["type"].as_str().unwrap_or(event.event.as_str()) {
                    "message_start" => {
                        if let Ok(u) =
                            serde_json::from_value::<UsageJson>(value["message"]["usage"].clone())
                        {
                            usage = u;
                        }
                    }
                    "content_block_delta" if value["delta"]["type"] == "text_delta" => {
                        if let Some(piece) = value["delta"]["text"].as_str() {
                            text.push_str(piece);
                            on_delta(piece);
                        }
                    }
                    "message_delta" => {
                        if value["delta"]["stop_reason"] == "refusal" {
                            return Err(CoreError::BadReply(
                                "the model declined this question".to_string(),
                            ));
                        }
                        if let Some(out) = value["usage"]["output_tokens"].as_u64() {
                            usage.output_tokens = out;
                        }
                    }
                    "message_stop" => return Ok(Flow::Done),
                    "error" => {
                        let error = &value["error"];
                        return Err(CoreError::BadReply(error_text(
                            error["type"].as_str().unwrap_or("error"),
                            error["message"].as_str().unwrap_or(""),
                        )));
                    }
                    _ => {}
                }
                Ok(Flow::More)
            },
        )?;
        if !stopped && text.trim().is_empty() {
            return Err(CoreError::BadReply("the reply has no text".to_string()));
        }
        Ok(StreamReply {
            reply: ChatReply {
                text,
                tokens: tokens(&usage),
            },
            stopped,
        })
    }
}

/// The request headers: (name, value).
type Headers = Vec<(&'static str, String)>;

impl AnthropicClient {
    /// The key, version and fallback headers; whether the model asks for
    /// the server-side fallback.
    fn headers(&self, request: &ChatRequest) -> Result<(Headers, bool), CoreError> {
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
        Ok((headers, fallback))
    }
}

fn tokens(usage: &UsageJson) -> TokenCounts {
    TokenCounts {
        input: usage.input_tokens
            + usage.cache_read_input_tokens
            + usage.cache_creation_input_tokens,
        cached_input: usage.cache_read_input_tokens,
        output: usage.output_tokens,
        reasoning: 0,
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
    Ok(ChatReply {
        text,
        tokens: tokens(&usage),
    })
}
