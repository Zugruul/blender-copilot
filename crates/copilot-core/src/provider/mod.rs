//! LLM providers behind one trait: xAI (Grok), Anthropic (Claude) and OpenAI.
//!
//! The request and reply types here are provider-neutral: the system prompt,
//! the conversation turns and the token counts. Each client turns them into
//! its own HTTP request and reads its own reply. Keys come only from the
//! environment of the core process (one variable per provider), are read at
//! call time and are never stored, logged or put into a request body.

pub mod anthropic;
pub mod responses;
pub mod sse;

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::accounting::TokenCounts;
use crate::error::CoreError;

/// An LLM provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    /// xAI (Grok), Responses API.
    Xai,
    /// Anthropic (Claude), Messages API.
    Anthropic,
    /// OpenAI, Responses API.
    #[serde(rename = "openai")]
    OpenAi,
}

impl ProviderId {
    /// All providers, in the order the Settings panel lists them.
    pub const ALL: [ProviderId; 3] = [ProviderId::Xai, ProviderId::Anthropic, ProviderId::OpenAi];

    /// The protocol name: `xai`, `anthropic` or `openai`.
    pub fn as_str(self) -> &'static str {
        match self {
            ProviderId::Xai => "xai",
            ProviderId::Anthropic => "anthropic",
            ProviderId::OpenAi => "openai",
        }
    }

    /// The provider with this protocol name.
    pub fn parse(name: &str) -> Option<ProviderId> {
        ProviderId::ALL.into_iter().find(|id| id.as_str() == name)
    }

    /// The name the panel shows.
    pub fn label(self) -> &'static str {
        match self {
            ProviderId::Xai => "xAI (Grok)",
            ProviderId::Anthropic => "Anthropic (Claude)",
            ProviderId::OpenAi => "OpenAI",
        }
    }

    /// The environment variable that holds the key.
    pub fn env_var(self) -> &'static str {
        match self {
            ProviderId::Xai => "XAI_API_KEY",
            ProviderId::Anthropic => "ANTHROPIC_API_KEY",
            ProviderId::OpenAi => "OPENAI_API_KEY",
        }
    }

    /// The default model: fast and cheap, as a copilot needs.
    pub fn default_model(self) -> &'static str {
        self.models()[0]
    }

    /// The models of the Settings picker; the first one is the default.
    /// Each has a price in [`crate::accounting`].
    pub fn models(self) -> &'static [&'static str] {
        match self {
            ProviderId::Xai => &["grok-4.3", "grok-4.7"],
            ProviderId::Anthropic => &["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"],
            ProviderId::OpenAi => &["gpt-6-luna", "gpt-6.1-terra", "gpt-6.2-sol"],
        }
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Who wrote a message of the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The learner.
    User,
    /// The copilot.
    Assistant,
}

impl Role {
    /// The role name both APIs use.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// One message of the conversation.
#[derive(Clone, PartialEq, Eq)]
pub struct ChatMessage {
    /// Who wrote it.
    pub role: Role,
    /// The text.
    pub content: String,
}

impl fmt::Debug for ChatMessage {
    // Counts only: the text may hold what the learner typed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatMessage")
            .field("role", &self.role)
            .field("chars", &self.content.chars().count())
            .finish()
    }
}

/// A provider-neutral request: the model, the system prompt and the
/// messages (the last one is the new question).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRequest {
    /// The model id.
    pub model: String,
    /// The system prompt.
    pub system: String,
    /// The conversation, oldest first; the last message is from the user.
    pub messages: Vec<ChatMessage>,
}

/// A provider-neutral reply: the text and the token counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatReply {
    /// The answer text, with the highlight line still in it.
    pub text: String,
    /// The token counts from the reply's usage field.
    pub tokens: TokenCounts,
}

/// One LLM provider's client.
pub trait LlmProvider: Send + Sync + fmt::Debug {
    /// Which provider this client calls.
    fn id(&self) -> ProviderId;

    /// Sends one request and reads the reply.
    ///
    /// Errors: [`CoreError::MissingApiKey`] (no request is sent),
    /// [`CoreError::Http`], [`CoreError::Timeout`], [`CoreError::Network`]
    /// and [`CoreError::BadReply`].
    fn complete(&self, request: &ChatRequest) -> Result<ChatReply, CoreError>;

    /// Sends one request in the provider's streaming mode: each text piece
    /// goes to `on_delta` as it comes; the usage comes at the end. When
    /// `stop` turns `true`, the stream is closed and the reply holds the
    /// text so far, with `stopped` set.
    ///
    /// The default sends [`LlmProvider::complete`] and gives the whole text
    /// as one piece.
    fn stream(
        &self,
        request: &ChatRequest,
        on_delta: &mut dyn FnMut(&str),
        stop: &AtomicBool,
    ) -> Result<StreamReply, CoreError> {
        let reply = self.complete(request)?;
        if !stop.load(Ordering::SeqCst) {
            on_delta(&reply.text);
        }
        Ok(StreamReply {
            reply,
            stopped: false,
        })
    }
}

/// The reply of a streamed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamReply {
    /// The text (all pieces) and the token counts (zero when stopped before
    /// the usage came).
    pub reply: ChatReply,
    /// `true` when Stop closed the stream.
    pub stopped: bool,
}

/// Runs a streaming request: posts `body`, parses the SSE lines and gives
/// each event to `handle`, which returns [`Flow`]. Stop is checked at each
/// line. Returns `true` when Stop closed the stream.
pub(crate) fn run_sse(
    transport: &dyn crate::llm::Transport,
    provider: ProviderId,
    url: &str,
    headers: &[(&'static str, String)],
    body: &str,
    stop: &AtomicBool,
    handle: &mut dyn FnMut(&sse::SseEvent) -> Result<Flow, CoreError>,
) -> Result<bool, CoreError> {
    let mut parser = sse::SseParser::default();
    let mut failure: Option<CoreError> = None;
    let mut stopped = false;
    let mut done = false;
    let reply = transport.post_stream(url, headers, body, &mut |line| {
        if stop.load(Ordering::SeqCst) {
            stopped = true;
            return false;
        }
        if let Some(event) = parser.push(line) {
            match handle(&event) {
                Ok(Flow::More) => {}
                Ok(Flow::Done) => {
                    done = true;
                    return false;
                }
                Err(error) => {
                    failure = Some(error);
                    return false;
                }
            }
            if stop.load(Ordering::SeqCst) {
                stopped = true;
                return false;
            }
        }
        true
    })?;
    check_status(provider, reply.status)?;
    if let Some(error) = failure {
        return Err(error);
    }
    if stopped {
        return Ok(true);
    }
    if !done {
        // A last event without its blank line.
        if let Some(event) = parser.push("") {
            if let Flow::Done = handle(&event)? {
                return Ok(false);
            }
        }
        return Err(CoreError::BadReply(
            "the stream ended early (no end event)".to_string(),
        ));
    }
    Ok(false)
}

/// What a stream handler wants next.
pub(crate) enum Flow {
    /// More events.
    More,
    /// The end event came.
    Done,
}

/// The text of a provider error event: its type or code, and its message
/// (cut to 200 characters).
pub(crate) fn error_text(kind: &str, message: &str) -> String {
    let message: String = message.chars().take(200).collect();
    format!("the stream ended with an error: {kind}: {message}")
}

/// Maps a non-success HTTP status to [`CoreError::Http`].
pub(crate) fn check_status(provider: ProviderId, status: u16) -> Result<(), CoreError> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(CoreError::Http { provider, status })
    }
}
