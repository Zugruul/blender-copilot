//! The LLM fallback: a client for the xAI Responses API.
//!
//! The API key comes only from the environment variable `XAI_API_KEY`, read at
//! call time. It is never stored in the client, never logged and never put
//! into the request body. Requests send `"store": false`.

use std::fmt;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::accounting::{cost_usd, TokenCounts};
use crate::context::ContextSnapshot;
use crate::error::CoreError;
use crate::highlight::Highlight;
use crate::memory::Turn;

/// The xAI Responses API endpoint.
pub const XAI_RESPONSES_URL: &str = "https://api.x.ai/v1/responses";

/// The model used when `BLENDER_COPILOT_MODEL` is not set.
pub const DEFAULT_MODEL: &str = "grok-4.3";

/// The timeout of one xAI call.
pub const TIMEOUT: Duration = Duration::from_secs(20);

const SYSTEM_PROMPT: &str = "You are a Blender 4.x tutor for a beginner. Answer in short \
numbered steps. Name the editor, the tab and the shortcut keys. Teach; do not write Python \
scripts. Use the context JSON to adapt the answer to the current mode, selection, the area \
under the mouse (hover) and the button the user asks about (button). End with one line of \
JSON and nothing after it: {\"highlight\": H}, where H is one of \
{\"kind\":\"key\",\"keys\":[\"Ctrl\",\"B\"]}, \
{\"kind\":\"viewport_point\",\"keys\":[\"E\"]}, \
{\"kind\":\"properties_tab\",\"tab\":\"MODIFIER\"} (a SpaceProperties.context identifier), \
{\"kind\":\"editor\",\"area_type\":\"VIEW_3D\"}, \
{\"kind\":\"region\",\"area_type\":\"VIEW_3D\",\"region_type\":\"TOOLS\",\"keys\":[\"E\"]} \
(region_type one of HEADER, TOOL_HEADER, TOOLS, UI, WINDOW, NAVIGATION_BAR; keys optional), \
{\"kind\":\"hover_area\"} (the area the user pointed at) or {\"kind\":\"none\"}. When the \
task needs 2 to 8 actions in order, the JSON line may also hold \"steps\": \
{\"highlight\": H, \"steps\": [{\"text\": \"...\", \"highlight\": H, \"done_when\": C}]}, \
where done_when is optional and C is one of {\"mode\":\"EDIT_MESH\"}, \
{\"select_mode\":[\"FACE\"]}, {\"selected_faces\":{\"min\":1,\"max\":1}}, \
{\"selected_verts\":{\"min\":1,\"max\":null}}, {\"operator_ran_since\":[\"MESH_OT_merge\"]}, \
{\"properties_tab\":\"MATERIAL\"} or {\"materials\":{\"min\":1}}.";

/// An HTTP reply: status and body text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpReply {
    /// The HTTP status code.
    pub status: u16,
    /// The body text.
    pub body: String,
}

/// Sends one JSON POST request. Tests use a fake; [`XaiTransport`] is real.
pub trait Transport: Send + Sync {
    /// Posts `body` to `url` with `Authorization: Bearer <api_key>`.
    ///
    /// A non-success status is an `Ok` reply; only transport failures are
    /// errors ([`CoreError::Timeout`], [`CoreError::Network`]).
    fn post_json(&self, url: &str, api_key: &str, body: &str) -> Result<HttpReply, CoreError>;
}

/// The real HTTPS transport (ureq with rustls), with a 20 s timeout.
pub struct XaiTransport {
    agent: ureq::Agent,
}

impl XaiTransport {
    /// Creates the transport.
    pub fn new() -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        XaiTransport { agent }
    }
}

impl Default for XaiTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for XaiTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("XaiTransport").finish_non_exhaustive()
    }
}

impl Transport for XaiTransport {
    fn post_json(&self, url: &str, api_key: &str, body: &str) -> Result<HttpReply, CoreError> {
        let result = self
            .agent
            .post(url)
            .header("Authorization", &format!("Bearer {api_key}"))
            .header("Content-Type", "application/json")
            .send(body);
        let mut response = result.map_err(map_ureq_error)?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(map_ureq_error)?;
        Ok(HttpReply { status, body: text })
    }
}

fn map_ureq_error(error: ureq::Error) -> CoreError {
    match error {
        ureq::Error::Timeout(_) => CoreError::Timeout,
        ureq::Error::StatusCode(status) => CoreError::Http { status },
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => CoreError::Timeout,
        other => CoreError::Network(other.to_string()),
    }
}

/// Where the client gets the API key.
#[derive(Clone)]
pub enum KeySource {
    /// The environment variable `XAI_API_KEY`, read at each call.
    Env,
    /// A fixed value, for tests.
    Fixed(Option<String>),
}

impl KeySource {
    /// `true` when a non-empty key is set. The value is not kept.
    pub fn has_key(&self) -> bool {
        self.key().is_some()
    }

    fn key(&self) -> Option<String> {
        let key = match self {
            KeySource::Env => std::env::var("XAI_API_KEY").ok(),
            KeySource::Fixed(key) => key.clone(),
        };
        key.filter(|k| !k.trim().is_empty())
    }
}

impl fmt::Debug for KeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeySource::Env => write!(f, "Env(XAI_API_KEY, redacted)"),
            KeySource::Fixed(_) => write!(f, "Fixed(redacted)"),
        }
    }
}

/// An LLM answer with its token counts and cost.
#[derive(Debug, Clone, PartialEq)]
pub struct LlmAnswer {
    /// The answer text, without the highlight line.
    pub text: String,
    /// The highlight from the last line, or [`Highlight::None`].
    pub highlight: Highlight,
    /// The model that answered.
    pub model: String,
    /// Token counts from the reply's `usage` field.
    pub tokens: TokenCounts,
    /// The cost in USD, `None` for a model without a price.
    pub cost_usd: Option<f64>,
    /// The guide steps of the last JSON line, if the LLM gave any.
    pub steps: Option<Vec<Value>>,
}

/// The xAI client.
pub struct LlmClient {
    transport: Box<dyn Transport>,
    model: String,
    key_source: KeySource,
}

impl fmt::Debug for LlmClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LlmClient")
            .field("model", &self.model)
            .field("endpoint", &XAI_RESPONSES_URL)
            .field("key_source", &self.key_source)
            .finish_non_exhaustive()
    }
}

impl LlmClient {
    /// Creates a client.
    pub fn new(transport: Box<dyn Transport>, model: &str, key_source: KeySource) -> Self {
        LlmClient {
            transport,
            model: model.to_string(),
            key_source,
        }
    }

    /// Creates the real client: [`XaiTransport`], the model from
    /// `BLENDER_COPILOT_MODEL` (default [`DEFAULT_MODEL`]) and the key from
    /// `XAI_API_KEY`.
    pub fn from_env() -> Self {
        let model = std::env::var("BLENDER_COPILOT_MODEL")
            .ok()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());
        LlmClient::new(Box::new(XaiTransport::new()), &model, KeySource::Env)
    }

    /// The model name.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Asks the LLM one question with the context snapshot.
    pub fn ask(&self, question: &str, context: &ContextSnapshot) -> Result<LlmAnswer, CoreError> {
        self.ask_with_history(question, context, &[])
    }

    /// Asks the LLM one question with the context and the conversation so
    /// far (oldest turn first).
    pub fn ask_with_history(
        &self,
        question: &str,
        context: &ContextSnapshot,
        history: &[Turn],
    ) -> Result<LlmAnswer, CoreError> {
        let key = self.key_source.key().ok_or(CoreError::MissingApiKey)?;
        let body = build_request_body(&self.model, question, context, history)?;
        let reply = self.transport.post_json(XAI_RESPONSES_URL, &key, &body)?;
        if !(200..300).contains(&reply.status) {
            return Err(CoreError::Http {
                status: reply.status,
            });
        }
        parse_reply(&reply.body, &self.model)
    }
}

/// Builds the JSON body of a Responses API request: the system message,
/// one user and one assistant message per turn, then the question with the
/// compact context JSON.
pub fn build_request_body(
    model: &str,
    question: &str,
    context: &ContextSnapshot,
    history: &[Turn],
) -> Result<String, CoreError> {
    let mut input = vec![json!({"role": "system", "content": SYSTEM_PROMPT})];
    for turn in history {
        input.push(json!({"role": "user", "content": turn.question}));
        input.push(json!({"role": "assistant", "content": turn.answer}));
    }
    let context_json = context.prompt_json();
    input.push(json!({
        "role": "user",
        "content": format!("Context: {context_json}\nQuestion: {question}"),
    }));
    let body = json!({"model": model, "store": false, "input": input});
    Ok(body.to_string())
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

/// Parses a Responses API reply body into an answer.
pub fn parse_reply(body: &str, model: &str) -> Result<LlmAnswer, CoreError> {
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
    // The price lookup uses the requested model name: the reply may name a
    // dated alias that is not in the price table.
    let model = model.to_string();
    let (text, highlight, steps) = split_reply(&text);
    Ok(LlmAnswer {
        cost_usd: cost_usd(&model, &tokens),
        text,
        highlight,
        model,
        tokens,
        steps,
    })
}

/// The text of all `output_text` parts of `message` items, or the top-level
/// `output_text` field.
fn reply_text(value: &Value) -> Option<String> {
    let mut parts = Vec::new();
    for item in value
        .get("output")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if item.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        for part in item
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if part.get("type").and_then(Value::as_str) == Some("output_text") {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    parts.push(text.to_string());
                }
            }
        }
    }
    if parts.is_empty() {
        if let Some(text) = value.get("output_text").and_then(Value::as_str) {
            parts.push(text.to_string());
        }
    }
    let text = parts.join("\n");
    (!text.trim().is_empty()).then_some(text)
}

/// Splits the final `{"highlight": ...}` line off an answer.
///
/// Code fence lines around it are dropped too. When the last line is not a
/// highlight line, the text stays as it is and the highlight is
/// [`Highlight::None`].
pub fn split_highlight(text: &str) -> (String, Highlight) {
    let (text, highlight, _) = split_reply(text);
    (text, highlight)
}

/// Splits the final JSON line off an answer: `{"highlight": H}` or
/// `{"highlight": H, "steps": [...]}`.
///
/// The highlight is [`Highlight::None`] when it has an unknown kind or a bad
/// region type; the line is still removed. The steps come back raw, for
/// [`crate::guide`] to validate. When the last line is not such a JSON
/// object, the text stays as it is.
pub fn split_reply(text: &str) -> (String, Highlight, Option<Vec<Value>>) {
    let mut lines: Vec<&str> = text.trim_end().lines().collect();
    while lines.last().is_some_and(|l| l.trim().starts_with("```")) {
        lines.pop();
    }
    let parsed = lines
        .last()
        .and_then(|last| serde_json::from_str::<Value>(last.trim()).ok())
        .filter(|value| value.get("highlight").is_some());
    let Some(line) = parsed else {
        return (text.trim().to_string(), Highlight::None, None);
    };
    lines.pop();
    while lines.last().is_some_and(|l| l.trim().starts_with("```")) {
        lines.pop();
    }
    let highlight = line
        .get("highlight")
        .map(Highlight::from_value)
        .unwrap_or_default();
    let steps = line.get("steps").and_then(Value::as_array).cloned();
    (lines.join("\n").trim().to_string(), highlight, steps)
}
