//! The LLM fallback: one facade over the providers of [`crate::provider`].
//!
//! [`LlmClient`] builds a provider-neutral request (system prompt, the
//! conversation, the question with the compact context JSON), sends it to
//! the chosen provider, splits the highlight line off the reply and prices
//! the tokens. Keys come only from the environment of the core process:
//! `XAI_API_KEY`, `ANTHROPIC_API_KEY` or `OPENAI_API_KEY`, read at call time.
//! They are never stored, logged or put into a request body.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::accounting::{cost_usd, TokenCounts};
use crate::context::ContextSnapshot;
use crate::error::CoreError;
use crate::highlight::Highlight;
use crate::memory::Turn;
use crate::provider::anthropic::AnthropicClient;
use crate::provider::responses::{self, ResponsesClient};
use crate::provider::{ChatMessage, ChatRequest, LlmProvider, ProviderId, Role};

/// The xAI Responses API endpoint.
pub const XAI_RESPONSES_URL: &str = responses::XAI_URL;

/// The xAI default model.
pub const DEFAULT_MODEL: &str = "grok-4.3";

/// The most characters of a model id in a request.
pub const MAX_MODEL_CHARS: usize = 64;

/// The timeout of one LLM call. The addon waits 25 s for a reply.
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

/// The system prompt of every LLM question.
pub fn system_prompt() -> &'static str {
    SYSTEM_PROMPT
}

/// The system prompt of a CLI session: the tutor prompt, plus how the
/// replay and the scene come in a live context.
pub fn cli_system_prompt() -> String {
    format!(
        "{SYSTEM_PROMPT} Earlier turns may come first in a History: block (with an optional \
         Memory: summary); treat them as the conversation so far. Each question comes with a \
         Context: line, the current Blender state."
    )
}

/// An HTTP reply: status and body text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpReply {
    /// The HTTP status code.
    pub status: u16,
    /// The body text.
    pub body: String,
}

/// Sends one JSON POST request. Tests use a fake; [`HttpTransport`] is real.
pub trait Transport: Send + Sync {
    /// Posts `body` to `url` with `Content-Type: application/json` and the
    /// given headers (the key header among them).
    ///
    /// A non-success status is an `Ok` reply; only transport failures are
    /// errors ([`CoreError::Timeout`], [`CoreError::Network`]).
    fn post_json(
        &self,
        url: &str,
        headers: &[(&'static str, String)],
        body: &str,
    ) -> Result<HttpReply, CoreError>;

    /// Posts like [`Transport::post_json`], but gives a success body to
    /// `on_line` one line at a time as it comes (a streaming reply). When
    /// `on_line` returns `false`, the connection is closed. A non-success
    /// reply comes back whole, with no lines.
    ///
    /// The default posts with `post_json` and gives the body's lines.
    fn post_stream(
        &self,
        url: &str,
        headers: &[(&'static str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<HttpReply, CoreError> {
        let reply = self.post_json(url, headers, body)?;
        if (200..300).contains(&reply.status) {
            for line in reply.body.lines() {
                if !on_line(line) {
                    break;
                }
            }
            return Ok(HttpReply {
                status: reply.status,
                body: String::new(),
            });
        }
        Ok(reply)
    }
}

/// The real HTTPS transport (ureq with rustls), with a [`TIMEOUT`]. A
/// streaming reply has its own limits: [`TIMEOUT`] to the reply head and
/// between two reads, and [`STREAM_TOTAL`] for the whole body.
pub struct HttpTransport {
    agent: ureq::Agent,
    stream_agent: ureq::Agent,
}

/// The longest streamed reply body.
pub const STREAM_TOTAL: Duration = Duration::from_secs(120);

impl HttpTransport {
    /// Creates the transport.
    pub fn new() -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        let stream_agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(TIMEOUT))
            .timeout_recv_response(Some(TIMEOUT))
            .timeout_per_read(Some(TIMEOUT))
            .timeout_recv_body(Some(STREAM_TOTAL))
            .http_status_as_error(false)
            .build()
            .into();
        HttpTransport {
            agent,
            stream_agent,
        }
    }
}

impl Default for HttpTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for HttpTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpTransport").finish_non_exhaustive()
    }
}

impl Transport for HttpTransport {
    fn post_json(
        &self,
        url: &str,
        headers: &[(&'static str, String)],
        body: &str,
    ) -> Result<HttpReply, CoreError> {
        let mut request = self
            .agent
            .post(url)
            .header("Content-Type", "application/json");
        for (name, value) in headers {
            request = request.header(*name, value.as_str());
        }
        let mut response = request.send(body).map_err(map_ureq_error)?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(map_ureq_error)?;
        Ok(HttpReply { status, body: text })
    }

    fn post_stream(
        &self,
        url: &str,
        headers: &[(&'static str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<HttpReply, CoreError> {
        use std::io::BufRead;
        let mut request = self
            .stream_agent
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream");
        for (name, value) in headers {
            request = request.header(*name, value.as_str());
        }
        let response = request.send(body).map_err(map_ureq_error)?;
        let status = response.status().as_u16();
        let mut body = response.into_body();
        if !(200..300).contains(&status) {
            let text = body.read_to_string().map_err(map_ureq_error)?;
            return Ok(HttpReply { status, body: text });
        }
        let reader = std::io::BufReader::new(body.into_reader());
        for line in reader.lines() {
            let line = line.map_err(map_io_error)?;
            if !on_line(&line) {
                // Dropping the reader closes the connection.
                break;
            }
        }
        Ok(HttpReply {
            status,
            body: String::new(),
        })
    }
}

fn map_io_error(error: std::io::Error) -> CoreError {
    if error.kind() == std::io::ErrorKind::TimedOut {
        return CoreError::Timeout;
    }
    // ureq wraps its own errors (a timeout among them) in io::Error.
    match error
        .into_inner()
        .map(|inner| inner.downcast::<ureq::Error>())
    {
        Some(Ok(inner)) => map_ureq_error(*inner),
        Some(Err(other)) => CoreError::Network(other.to_string()),
        None => CoreError::Network("the stream broke".to_string()),
    }
}

fn map_ureq_error(error: ureq::Error) -> CoreError {
    match error {
        ureq::Error::Timeout(_) => CoreError::Timeout,
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => CoreError::Timeout,
        // ureq's own errors name the host, never a header value.
        other => CoreError::Network(other.to_string()),
    }
}

/// Where the clients get the API keys.
#[derive(Clone)]
pub enum KeySource {
    /// The environment variable of each provider, read at each call.
    Env,
    /// One fixed value for every provider, for tests.
    Fixed(Option<String>),
    /// Fixed values for some providers only, for tests.
    Only(Vec<(ProviderId, String)>),
}

impl KeySource {
    /// `true` when a non-empty key is set for `provider`. The value is not kept.
    pub fn has_key(&self, provider: ProviderId) -> bool {
        self.key(provider).is_some()
    }

    /// The key of `provider`, if set and not blank.
    pub(crate) fn key(&self, provider: ProviderId) -> Option<String> {
        let key = match self {
            KeySource::Env => std::env::var(provider.env_var()).ok(),
            KeySource::Fixed(key) => key.clone(),
            KeySource::Only(keys) => keys
                .iter()
                .find(|(id, _)| *id == provider)
                .map(|(_, key)| key.clone()),
        };
        key.filter(|k| !k.trim().is_empty())
    }
}

impl fmt::Debug for KeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeySource::Env => write!(f, "Env(redacted)"),
            KeySource::Fixed(_) => write!(f, "Fixed(redacted)"),
            KeySource::Only(keys) => {
                let ids: Vec<&str> = keys.iter().map(|(id, _)| id.as_str()).collect();
                write!(f, "Only({ids:?}, redacted)")
            }
        }
    }
}

/// The provider and model of an LLM question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmChoice {
    /// The provider.
    pub provider: ProviderId,
    /// The model id.
    pub model: String,
}

impl LlmChoice {
    /// Reads the `llm` field of an ask. With no provider: the environment
    /// (`BLENDER_COPILOT_PROVIDER`, `BLENDER_COPILOT_MODEL`), else xAI. With
    /// no or an empty model: the provider's default model.
    ///
    /// Errors: an unknown provider or a model id over [`MAX_MODEL_CHARS`].
    pub fn new(provider: Option<&str>, model: Option<&str>) -> Result<LlmChoice, CoreError> {
        let env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let (provider, env_model) = match provider {
            Some(name) => (name.to_string(), None),
            None => (
                env("BLENDER_COPILOT_PROVIDER").unwrap_or_else(|| "xai".to_string()),
                env("BLENDER_COPILOT_MODEL"),
            ),
        };
        let provider = ProviderId::parse(provider.trim()).ok_or_else(|| {
            CoreError::BadRequest(format!(
                "unknown provider {provider:?}; use xai, anthropic or openai"
            ))
        })?;
        let model = model
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .or(env_model)
            .unwrap_or_else(|| provider.default_model().to_string());
        if model.chars().count() > MAX_MODEL_CHARS {
            return Err(CoreError::BadRequest(format!(
                "a model id has at most {MAX_MODEL_CHARS} characters"
            )));
        }
        Ok(LlmChoice { provider, model })
    }
}

impl Default for LlmChoice {
    fn default() -> Self {
        LlmChoice {
            provider: ProviderId::Xai,
            model: DEFAULT_MODEL.to_string(),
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
    /// The provider that answered.
    pub provider: ProviderId,
    /// The model that answered.
    pub model: String,
    /// Token counts from the reply's usage field.
    pub tokens: TokenCounts,
    /// The cost in USD, `None` for a model without a price.
    pub cost_usd: Option<f64>,
    /// The guide steps of the last JSON line, if the LLM gave any.
    pub steps: Option<Vec<Value>>,
}

/// The LLM facade: one client per provider.
pub struct LlmClient {
    providers: Vec<Box<dyn LlmProvider>>,
}

impl fmt::Debug for LlmClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LlmClient")
            .field("providers", &self.providers)
            .finish()
    }
}

impl LlmClient {
    /// The three providers over one transport.
    pub fn with_transport(transport: Arc<dyn Transport>, keys: KeySource) -> Self {
        LlmClient {
            providers: vec![
                Box::new(ResponsesClient::xai(Arc::clone(&transport), keys.clone())),
                Box::new(AnthropicClient::new(Arc::clone(&transport), keys.clone())),
                Box::new(ResponsesClient::openai(transport, keys)),
            ],
        }
    }

    /// The real client: [`HttpTransport`], keys from the environment.
    pub fn from_env() -> Self {
        LlmClient::with_transport(Arc::new(HttpTransport::new()), KeySource::Env)
    }

    /// Asks the chosen provider one question with the context snapshot and
    /// the conversation so far (oldest turn first).
    pub fn ask(
        &self,
        choice: &LlmChoice,
        question: &str,
        context: &ContextSnapshot,
        history: &[Turn],
    ) -> Result<LlmAnswer, CoreError> {
        let provider = self
            .providers
            .iter()
            .find(|p| p.id() == choice.provider)
            .ok_or_else(|| CoreError::BadRequest("no client for this provider".to_string()))?;
        let reply = provider.complete(&chat_request(&choice.model, question, context, history))?;
        let (text, highlight, steps) = split_reply(&reply.text);
        Ok(LlmAnswer {
            cost_usd: cost_usd(choice.provider, &choice.model, &reply.tokens),
            text,
            highlight,
            provider: choice.provider,
            // The price lookup uses the requested model name: a reply may
            // name a dated alias that is not in the price table.
            model: choice.model.clone(),
            tokens: reply.tokens,
            steps,
        })
    }
}

/// A streamed answer: the answer, whether Stop ended it, and the time from
/// the call to the first text piece.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamAnswer {
    /// The answer (the text so far when stopped).
    pub answer: LlmAnswer,
    /// `true` when Stop closed the stream.
    pub stopped: bool,
    /// Milliseconds from the call to the first text piece.
    pub ttft_ms: Option<f64>,
}

impl LlmClient {
    /// Like [`LlmClient::ask`], in the provider's streaming mode: each raw
    /// text piece goes to `on_delta` (the highlight line too; the caller
    /// filters it). Stop closes the stream.
    pub fn ask_stream(
        &self,
        choice: &LlmChoice,
        question: &str,
        context: &ContextSnapshot,
        history: &[Turn],
        on_delta: &mut dyn FnMut(&str),
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<StreamAnswer, CoreError> {
        let provider = self
            .providers
            .iter()
            .find(|p| p.id() == choice.provider)
            .ok_or_else(|| CoreError::BadRequest("no client for this provider".to_string()))?;
        let started = std::time::Instant::now();
        let mut ttft_ms = None;
        let streamed = provider.stream(
            &chat_request(&choice.model, question, context, history),
            &mut |piece: &str| {
                if ttft_ms.is_none() && !piece.is_empty() {
                    ttft_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                }
                on_delta(piece);
            },
            stop,
        )?;
        let (text, highlight, steps) = split_reply(&streamed.reply.text);
        Ok(StreamAnswer {
            answer: LlmAnswer {
                cost_usd: cost_usd(choice.provider, &choice.model, &streamed.reply.tokens),
                text,
                highlight,
                provider: choice.provider,
                model: choice.model.clone(),
                tokens: streamed.reply.tokens,
                steps,
            },
            stopped: streamed.stopped,
            ttft_ms,
        })
    }

    /// One request with its own system prompt and one user text (for a
    /// compaction summary); the reply text.
    pub fn complete_text(
        &self,
        provider: ProviderId,
        model: &str,
        system: &str,
        text: &str,
    ) -> Result<String, CoreError> {
        let client = self
            .providers
            .iter()
            .find(|p| p.id() == provider)
            .ok_or_else(|| CoreError::BadRequest("no client for this provider".to_string()))?;
        let request = ChatRequest {
            model: model.to_string(),
            system: system.to_string(),
            messages: vec![ChatMessage {
                role: Role::User,
                content: text.to_string(),
            }],
        };
        Ok(client.complete(&request)?.text)
    }
}

/// The provider-neutral request: the system prompt, one user and one
/// assistant message per turn, then the question with the context JSON.
pub fn chat_request(
    model: &str,
    question: &str,
    context: &ContextSnapshot,
    history: &[Turn],
) -> ChatRequest {
    let mut messages = Vec::with_capacity(history.len() * 2 + 1);
    // A blank question or answer would be an empty message, which some
    // providers reject (Anthropic: HTTP 400); such a turn is left out.
    for turn in history
        .iter()
        .filter(|t| !t.question.trim().is_empty() && !t.answer.trim().is_empty())
    {
        messages.push(ChatMessage {
            role: Role::User,
            content: turn.question.clone(),
        });
        messages.push(ChatMessage {
            role: Role::Assistant,
            content: turn.answer.clone(),
        });
    }
    messages.push(ChatMessage {
        role: Role::User,
        content: format!("Context: {}\nQuestion: {question}", context.prompt_json()),
    });
    ChatRequest {
        model: model.to_string(),
        system: SYSTEM_PROMPT.to_string(),
        messages,
    }
}

/// Builds the JSON body of an xAI Responses API request (see
/// [`chat_request`]).
pub fn build_request_body(
    model: &str,
    question: &str,
    context: &ContextSnapshot,
    history: &[Turn],
) -> Result<String, CoreError> {
    Ok(responses::request_body(&chat_request(
        model, question, context, history,
    )))
}

/// Parses an xAI Responses API reply body into an answer.
pub fn parse_reply(body: &str, model: &str) -> Result<LlmAnswer, CoreError> {
    let reply = responses::parse_body(body)?;
    let (text, highlight, steps) = split_reply(&reply.text);
    Ok(LlmAnswer {
        cost_usd: cost_usd(ProviderId::Xai, model, &reply.tokens),
        text,
        highlight,
        provider: ProviderId::Xai,
        model: model.to_string(),
        tokens: reply.tokens,
        steps,
    })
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
