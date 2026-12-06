//! Errors of the core, with the panel text the addon shows for each.

use std::fmt;

use crate::backend::CliKind;
use crate::provider::ProviderId;

/// An error of the core. `Display` gives the text the addon shows the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// The key variable of the chosen provider is not set or is empty.
    MissingApiKey(ProviderId),
    /// The LLM provider did not answer within the timeout.
    Timeout,
    /// The core could not connect to the LLM provider (DNS, connect or TLS).
    Network(String),
    /// The LLM provider answered with a non-success HTTP status.
    Http {
        /// The provider.
        provider: ProviderId,
        /// The HTTP status code.
        status: u16,
    },
    /// The provider's reply could not be read.
    BadReply(String),
    /// A request line from the addon could not be read.
    BadRequest(String),
    /// A request line names a protocol version newer than this core's.
    BadVersion(u64),
    /// A speech-to-text tool or the model is missing.
    SttUnavailable(String),
    /// No microphone could be recorded.
    NoMicrophone(String),
    /// Speech to text failed.
    SttFailed(String),
    /// whisper-cli ran longer than its time limit.
    SttTimeout,
    /// "Listen" while a recording runs.
    ListenBusy,
    /// The text-to-speech engine is missing.
    TtsUnavailable(String),
    /// Text to speech failed.
    TtsFailed(String),
    /// A subscription CLI was not found.
    CliMissing(CliKind),
    /// A subscription CLI is found but not signed in.
    CliSignedOut(CliKind),
    /// A CLI session cannot answer: not locked down, not on the
    /// subscription, a custom endpoint, or it did not start.
    SessionDead(String),
    /// A streaming limit ran out: `first token`, `gap`, `total`, `summary`
    /// or `status`.
    TurnTimeout(&'static str),
    /// A CLI process failed (it stopped, or it answered with an error).
    Cli(String),
    /// Four asks already wait for this session.
    SessionBusy,
}

impl CoreError {
    /// A short, stable code for the protocol `code` field.
    pub fn code(&self) -> &'static str {
        match self {
            CoreError::MissingApiKey(_) => "missing_key",
            CoreError::Timeout => "timeout",
            CoreError::Network(_) => "network",
            CoreError::Http { .. } => "http",
            CoreError::BadReply(_) => "bad_reply",
            CoreError::BadRequest(_) => "bad_request",
            CoreError::BadVersion(_) => "bad_version",
            CoreError::SttUnavailable(_) => "stt_unavailable",
            CoreError::NoMicrophone(_) => "no_microphone",
            CoreError::SttFailed(_) => "stt_failed",
            CoreError::SttTimeout => "stt_timeout",
            CoreError::ListenBusy => "listen_busy",
            CoreError::TtsUnavailable(_) => "tts_unavailable",
            CoreError::TtsFailed(_) => "tts_failed",
            CoreError::CliMissing(_) => "cli_missing",
            CoreError::CliSignedOut(_) => "cli_signed_out",
            CoreError::SessionDead(_) => "session_dead",
            CoreError::TurnTimeout(_) => "timeout",
            CoreError::Cli(_) => "cli_error",
            CoreError::SessionBusy => "session_busy",
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::MissingApiKey(provider) => write!(
                f,
                "No API key for {label}: set {var} to enable open questions. Shortcut answers \
                 still work. On Windows: setx {var} \"<key>\", then restart Blender.",
                label = provider.label(),
                var = provider.env_var()
            ),
            CoreError::Timeout => write!(
                f,
                "Timeout after 20 s: the LLM provider did not answer. Shortcut answers still work."
            ),
            CoreError::Network(detail) => {
                write!(f, "No network: cannot reach the LLM provider ({detail})")
            }
            CoreError::Http {
                provider,
                status: 401,
            } => write!(
                f,
                "{} API error 401: check {}",
                provider.label(),
                provider.env_var()
            ),
            CoreError::Http {
                provider,
                status: 429,
            } => write!(
                f,
                "{} API error 429: rate limit, wait and retry",
                provider.label()
            ),
            CoreError::Http { provider, status } if (500..600).contains(status) => {
                write!(f, "{} API error {status}: service error", provider.label())
            }
            CoreError::Http { provider, status } => {
                write!(f, "{} API error {status}", provider.label())
            }
            CoreError::BadReply(detail) => write!(f, "The LLM reply could not be read: {detail}"),
            CoreError::BadRequest(detail) => write!(f, "Bad request: {detail}"),
            CoreError::BadVersion(v) => write!(
                f,
                "The addon speaks protocol {v}, this core only up to {}: rebuild copilot-cli.",
                crate::protocol::PROTOCOL_VERSION
            ),
            CoreError::SttUnavailable(detail) => {
                write!(f, "Voice input is not ready: {detail} You can still type.")
            }
            CoreError::NoMicrophone(detail) => write!(
                f,
                "No microphone: {detail}. Check the device in Copilot Settings. You can still type."
            ),
            CoreError::SttFailed(detail) => {
                write!(f, "Voice input failed: {detail}. You can still type.")
            }
            CoreError::SttTimeout => write!(
                f,
                "Voice input took over 60 s and was stopped. Try a shorter question or the \
                 tiny.en model."
            ),
            CoreError::ListenBusy => write!(f, "Already listening: press Listen again to stop."),
            CoreError::TtsUnavailable(detail) => write!(
                f,
                "Speech output is not ready: {detail}. Answers still show as text."
            ),
            CoreError::TtsFailed(detail) => {
                write!(
                    f,
                    "Speech output failed: {detail}. Answers still show as text."
                )
            }
            CoreError::CliMissing(kind) => write!(
                f,
                "{kind} was not found: set its path in Settings. Shortcut answers still work."
            ),
            CoreError::CliSignedOut(kind) => write!(
                f,
                "{kind} is not signed in: {}. Shortcut answers still work.",
                kind.sign_in_help()
            ),
            CoreError::SessionDead(reason) => write!(
                f,
                "The session cannot answer: {reason}. Fix it, or use API key access in Settings."
            ),
            CoreError::TurnTimeout(which) => write!(
                f,
                "Timeout ({which} limit): the answer stopped. Shortcut answers still work."
            ),
            CoreError::Cli(detail) => write!(f, "{detail}"),
            CoreError::SessionBusy => write!(f, "Copilot is still answering; wait or press Stop."),
        }
    }
}

impl std::error::Error for CoreError {}
