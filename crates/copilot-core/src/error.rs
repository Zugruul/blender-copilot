//! Errors of the core, with the panel text the addon shows for each.

use std::fmt;

/// An error of the core. `Display` gives the text the addon shows the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// `XAI_API_KEY` is not set or is empty.
    MissingApiKey,
    /// The xAI API did not answer within the timeout.
    Timeout,
    /// The core could not connect to the xAI API (DNS, connect or TLS).
    Network(String),
    /// The xAI API answered with a non-success HTTP status.
    Http {
        /// The HTTP status code.
        status: u16,
    },
    /// The xAI reply could not be read.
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
            CoreError::MissingApiKey => "missing_key",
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
            CoreError::MissingApiKey => write!(
                f,
                "Set XAI_API_KEY to enable open questions. Shortcut answers still work. \
                 On Windows: setx XAI_API_KEY \"<key>\", then restart Blender."
            ),
            CoreError::Timeout => write!(
                f,
                "Timeout after 20 s: the xAI API did not answer. Shortcut answers still work."
            ),
            CoreError::Network(detail) => {
                write!(f, "No network: cannot reach api.x.ai ({detail})")
            }
            CoreError::Http { status: 401 } => write!(f, "xAI API error 401: check XAI_API_KEY"),
            CoreError::Http { status: 429 } => {
                write!(f, "xAI API error 429: rate limit, wait and retry")
            }
            CoreError::Http { status } if (500..600).contains(status) => {
                write!(f, "xAI API error {status}: xAI service error")
            }
            CoreError::Http { status } => write!(f, "xAI API error {status}"),
            CoreError::BadReply(detail) => write!(f, "The xAI reply could not be read: {detail}"),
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
