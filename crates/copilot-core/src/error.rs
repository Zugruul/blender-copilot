//! Errors of the core, with the panel text the addon shows for each.

use std::fmt;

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
        }
    }
}

impl std::error::Error for CoreError {}
