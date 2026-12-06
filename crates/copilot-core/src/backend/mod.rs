//! Long-lived chat backends: the subscription CLIs (Claude Code, Codex)
//! behind one [`ChatSession`] trait.
//!
//! A CLI session keeps one child process with its own conversation context
//! (a Claude Code process, a Codex app-server thread). The core memory stays
//! the truth: the session pool in [`crate::session`] replays the turns the
//! live context has not seen (the seen mark). API sessions keep the feat/v2
//! request path, which sends the core memory with each request.
//!
//! Billing guard: each CLI child gets an environment without the variables
//! of [`SUBSCRIPTION_ENV_DENY`], and each backend checks positively that the
//! turn runs on the subscription (`apiKeySource`, `account.type`,
//! `model_provider`). The core never reads a CLI credential file.

pub mod claude_code;
pub mod cli;
pub mod codex;
pub mod process;
pub mod stream;

use std::fmt;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::accounting::TokenCounts;
use crate::error::CoreError;
use crate::provider::ProviderId;

/// The variables that move a CLI turn to an API key or another endpoint.
/// Each CLI child starts without them. A deny list cannot be complete, so
/// the positive checks of each backend are the real guard.
pub const SUBSCRIPTION_ENV_DENY: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "OPENAI_BASE_URL",
];

/// The key variables whose values the redactor masks when they are set.
const SECRET_VARS: &[&str] = &[
    "XAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
];

/// A subscription CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CliKind {
    /// Claude Code (`claude`), for Anthropic.
    Claude,
    /// Codex CLI (`codex`), for OpenAI.
    Codex,
}

impl CliKind {
    /// Both CLIs, in the Settings order.
    pub const ALL: [CliKind; 2] = [CliKind::Claude, CliKind::Codex];

    /// The protocol name: `claude` or `codex`.
    pub fn as_str(self) -> &'static str {
        match self {
            CliKind::Claude => "claude",
            CliKind::Codex => "codex",
        }
    }

    /// The name the panel shows.
    pub fn label(self) -> &'static str {
        match self {
            CliKind::Claude => "Claude Code",
            CliKind::Codex => "Codex",
        }
    }

    /// The provider whose subscription this CLI uses.
    pub fn provider(self) -> ProviderId {
        match self {
            CliKind::Claude => ProviderId::Anthropic,
            CliKind::Codex => ProviderId::OpenAi,
        }
    }

    /// The CLI of `provider`; xAI has no official signed-in CLI.
    pub fn for_provider(provider: ProviderId) -> Option<CliKind> {
        match provider {
            ProviderId::Anthropic => Some(CliKind::Claude),
            ProviderId::OpenAi => Some(CliKind::Codex),
            ProviderId::Xai => None,
        }
    }

    /// How to sign in, for the "not signed in" reply.
    pub fn sign_in_help(self) -> &'static str {
        match self {
            CliKind::Claude => "open a terminal, run `claude` once and sign in",
            CliKind::Codex => "open a terminal and run `codex login`",
        }
    }
}

impl fmt::Display for CliKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Which backend a session uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BackendId {
    /// An HTTP API with a key from the environment.
    Api(ProviderId),
    /// A subscription CLI.
    Cli(CliKind),
}

impl BackendId {
    /// The provider of the backend.
    pub fn provider(self) -> ProviderId {
        match self {
            BackendId::Api(p) => p,
            BackendId::Cli(k) => k.provider(),
        }
    }

    /// `api` or `cli`.
    pub fn access(self) -> &'static str {
        match self {
            BackendId::Api(_) => "api",
            BackendId::Cli(_) => "cli",
        }
    }
}

/// The state of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    /// No process runs (never started, closed when idle, or after a crash).
    Cold,
    /// The process starts and runs its handshake.
    Warming,
    /// Ready for a turn.
    Ready,
    /// A turn runs.
    Busy,
    /// A summary runs in a second context; the session stays usable.
    Compacting,
    /// The session cannot answer; the reason says why.
    Dead(String),
}

impl SessionState {
    /// The protocol name.
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionState::Cold => "cold",
            SessionState::Warming => "warming",
            SessionState::Ready => "ready",
            SessionState::Busy => "busy",
            SessionState::Compacting => "compacting",
            SessionState::Dead(_) => "dead",
        }
    }
}

/// An event of a streaming turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    /// More answer text.
    TextDelta(String),
}

/// What one turn sends to a live context.
#[derive(Clone, PartialEq, Eq)]
pub struct TurnInput {
    /// The `History:` block of the turns the context has not seen.
    pub replay: Option<String>,
    /// The scene summary and the question.
    pub question_block: String,
}

impl TurnInput {
    /// The text of the user message: the replay, then the question block.
    pub fn text(&self) -> String {
        match &self.replay {
            Some(replay) => format!("{replay}\n\n{}", self.question_block),
            None => self.question_block.clone(),
        }
    }
}

impl fmt::Debug for TurnInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnInput")
            .field(
                "replay_chars",
                &self.replay.as_ref().map(|r| r.chars().count()),
            )
            .field("question_chars", &self.question_block.chars().count())
            .finish()
    }
}

/// The cost of a turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cost {
    /// Billed to an API key, in USD.
    Billed(f64),
    /// The value Claude Code reports for a subscription turn, in USD; not
    /// billed.
    Notional(f64),
    /// Included in the plan (Codex subscription); tokens only.
    Included,
}

impl Cost {
    /// `billed`, `notional` or `included`.
    pub fn kind(self) -> &'static str {
        match self {
            Cost::Billed(_) => "billed",
            Cost::Notional(_) => "notional",
            Cost::Included => "included",
        }
    }

    /// The USD value, 0 for an included turn.
    pub fn usd(self) -> f64 {
        match self {
            Cost::Billed(c) | Cost::Notional(c) => c,
            Cost::Included => 0.0,
        }
    }
}

/// The result of one turn.
#[derive(Clone, PartialEq)]
pub struct TurnResult {
    /// The answer text (with the highlight line still in it). For a stopped
    /// turn, the partial text.
    pub text: String,
    /// The token counts of the turn.
    pub tokens: TokenCounts,
    /// The size of the live context after the turn, in tokens.
    pub context_tokens: u64,
    /// The cost.
    pub cost: Cost,
    /// Time from sending the question to the first delta.
    pub ttft_ms: Option<f64>,
    /// Time from sending the question to the end.
    pub total_ms: f64,
    /// `true` when Stop ended the turn.
    pub stopped: bool,
}

impl fmt::Debug for TurnResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnResult")
            .field("chars", &self.text.chars().count())
            .field("tokens", &self.tokens)
            .field("context_tokens", &self.context_tokens)
            .field("cost", &self.cost)
            .field("ttft_ms", &self.ttft_ms)
            .field("total_ms", &self.total_ms)
            .field("stopped", &self.stopped)
            .finish()
    }
}

/// The time limits of streaming turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// From sending the question to the first delta.
    pub first_token: Duration,
    /// The longest gap between two deltas.
    pub gap: Duration,
    /// The longest turn.
    pub total: Duration,
    /// From spawn to Ready.
    pub warm: Duration,
    /// Each status call (`--version`, `auth status`, `features list`, ...).
    pub status: Duration,
    /// The compaction summary.
    pub summary: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            first_token: Duration::from_secs(20),
            gap: Duration::from_secs(15),
            total: Duration::from_secs(120),
            warm: Duration::from_secs(30),
            status: Duration::from_secs(10),
            summary: Duration::from_secs(15),
        }
    }
}

/// Runs a summary in a context of its own (never the session's context).
pub trait Summarize: Send {
    /// One input with the summary prompt as the system prompt; the text.
    fn summarize(&self, system: &str, input: &str) -> Result<String, CoreError>;
}

/// A live conversation with one backend.
pub trait ChatSession: Send {
    /// The backend.
    fn backend(&self) -> BackendId;

    /// The model the session uses (after any fallback).
    fn model(&self) -> &str;

    /// The name the panel shows, for example "Claude Code · haiku".
    fn label(&self) -> String;

    /// Spawns and runs the handshake, with no question.
    fn warm(&mut self) -> Result<(), CoreError>;

    /// Sends one turn and streams its answer to `sink`. Spawns first when
    /// no process runs. Errors: [`CoreError::TurnTimeout`],
    /// [`CoreError::SessionDead`] and [`CoreError::Cli`].
    fn send(
        &mut self,
        turn: &TurnInput,
        sink: &mut dyn FnMut(StreamEvent),
    ) -> Result<TurnResult, CoreError>;

    /// The Stop flag: setting it while a turn runs interrupts the turn; the
    /// session stays usable.
    fn stop_flag(&self) -> Arc<AtomicBool>;

    /// Empties the live context: the next turn gets a new process (Claude)
    /// or a new thread (Codex).
    fn restart(&mut self);

    /// Ends the process (idle close, pool limit, session close).
    fn shutdown(&mut self);

    /// The state.
    fn state(&self) -> SessionState;

    /// `true` when the live context has had no turn yet (a new process, a
    /// new thread, or no live context at all).
    fn context_is_new(&self) -> bool;

    /// `true` while a process runs.
    fn is_live(&self) -> bool;

    /// A summary runner with a context of its own.
    fn summarizer(&self) -> Box<dyn Summarize>;

    /// A note for Settings, for example a model fallback.
    fn note(&self) -> Option<String> {
        None
    }

    /// The models this CLI offers on this machine, when it reported them.
    fn models(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The values of the key variables set in the core's environment, for the
/// redactor (short values are left out, they would mask common words).
pub fn env_secret_values() -> Vec<String> {
    SECRET_VARS
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .filter(|v| v.trim().chars().count() >= 8)
        .collect()
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn starts_with_at(chars: &[char], at: usize, prefix: &str) -> bool {
    let p: Vec<char> = prefix.chars().collect();
    chars.len() >= at + p.len() && chars[at..at + p.len()] == p[..]
}

/// Masks secrets in a text that goes into a summary, a replay block or a
/// CLI stdin line: `sk-…`, `sk-ant-…`, `xai-…`, `Bearer …`, `NAME_KEY=…`,
/// `NAME_TOKEN=…`, `NAME_SECRET=…`, and each value of `values`.
pub fn redact(text: &str, values: &[String]) -> String {
    const MASK: &str = "[redacted]";
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    'scan: while i < chars.len() {
        let boundary = i == 0 || !is_token_char(chars[i - 1]);
        if boundary {
            for prefix in ["sk-", "xai-"] {
                if starts_with_at(&chars, i, prefix) {
                    let start = i + prefix.chars().count();
                    let mut j = start;
                    while j < chars.len() && is_token_char(chars[j]) {
                        j += 1;
                    }
                    if j - start >= 8 {
                        out.push_str(MASK);
                        i = j;
                        continue 'scan;
                    }
                }
            }
            if starts_with_at(&chars, i, "Bearer ") {
                let start = i + 7;
                let mut j = start;
                while j < chars.len() && (is_token_char(chars[j]) || "./+=~".contains(chars[j])) {
                    j += 1;
                }
                if j - start >= 8 {
                    out.push_str("Bearer ");
                    out.push_str(MASK);
                    i = j;
                    continue 'scan;
                }
            }
            if chars[i].is_ascii_uppercase() {
                let mut j = i;
                while j < chars.len()
                    && (chars[j].is_ascii_uppercase()
                        || chars[j].is_ascii_digit()
                        || chars[j] == '_')
                {
                    j += 1;
                }
                let name: String = chars[i..j].iter().collect();
                let named = ["_KEY", "_TOKEN", "_SECRET"]
                    .iter()
                    .any(|s| name.ends_with(s));
                if named && j < chars.len() && chars[j] == '=' {
                    let mut k = j + 1;
                    while k < chars.len()
                        && !chars[k].is_whitespace()
                        && !"\"'`,;".contains(chars[k])
                    {
                        k += 1;
                    }
                    if k > j + 1 {
                        out.push_str(&name);
                        out.push('=');
                        out.push_str(MASK);
                        i = k;
                        continue 'scan;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    for value in values {
        let value = value.trim();
        if value.chars().count() >= 8 {
            out = out.replace(value, MASK);
        }
    }
    out
}

/// [`redact`] with the key values of the core's environment.
pub fn redact_env(text: &str) -> String {
    redact(text, &env_secret_values())
}
