//! The JSON-lines protocol between the Blender addon and the core.
//!
//! One UTF-8 JSON object per line. Requests (`v` is optional; a line without
//! it, or with `v: 1`, is a protocol 1 line and is still answered):
//!
//! - `{"v":2,"id":7,"type":"ask","question":"...","context":{...}}`
//! - `{"type":"ping","id":1}`
//! - `{"type":"reset","id":2}`: clears the conversation and the guide.
//! - `{"type":"progress","id":3,"guide":"g1","context":{...}}`
//! - `{"type":"guide_goto","id":4,"guide":"g1","step":2,"context":{...}}`
//! - `{"type":"guide_cancel","id":5,"guide":"g1"}`
//! - `{"type":"status","id":6}`: the providers with their key state, and
//!   whether voice in and out can run.
//! - Voice: `listen_start`, `listen_stop`, `listen_cancel`, `transcribe`
//!   (a WAV file), `speak`, `speak_stop`, `voices`; see [`crate::voice`].
//!
//! - Sessions (protocol 2, additive; `pong` lists the `features`):
//!   `configure` (the session settings), `session_open`, `session_list`,
//!   `session_clear`, `session_close`, `warm`, `warm_cancel`,
//!   `stop {ask}` and `cli_check {kind}`.
//!
//! The core runs no CLI status call on its main loop. `configure` stores
//! the settings at once; a worker then checks both CLIs and writes a
//! `status` line, then `configured`, both with the request id. `status`
//! with `"cli":true` checks the CLIs again. An ask that a missing CLI
//! status, or a blocking one older than `limits_ms.cli_recheck` (30 s),
//! holds back checks the CLI on a worker, then runs.
//!
//! An ask may name the LLM: `"llm":{"provider":"anthropic","model":"...",
//! "access":"auto"|"api"|"cli"}` (no access: `api`, as before), or a
//! session: `"session":"s2"`. An ask with neither uses the active session.
//! While an LLM answer streams (a CLI session, or an API in its SSE mode),
//! the core writes `answer_delta` lines, then the `answer`; an ask behind a
//! running CLI turn first gets `queued`. `stop {ask}` ends either kind.
//!
//! Replies: `{"type":"answer","v":2,...}`, `{"type":"pong",...}`,
//! `{"type":"reset_done","id":2}`, `{"type":"guide_step",...}` and
//! `{"type":"status",...}`. Answers are
//! always in the protocol 2 shape; the new fields are additive.

use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::accounting::TokenCounts;
use crate::backend::cli::CliStatus;
use crate::backend::CliKind;
use crate::context::ContextSnapshot;
use crate::error::CoreError;
use crate::highlight::Highlight;
use crate::llm::{KeySource, LlmAnswer, LlmChoice};
use crate::memory::Turn;
use crate::provider::ProviderId;
use crate::session::{AccessInfo, Session, SessionInfo, SessionReply, SessionSettings, Target};
use crate::voice::stt::SttOptions;
use crate::voice::tts::TtsOptions;
use crate::voice::{EngineStatus, VoiceJob};

/// The protocol version of this core. The v2 addon accepts only this one.
pub const PROTOCOL_VERSION: u32 = 2;

/// The oldest request version this core still answers.
pub const MIN_PROTOCOL: u32 = 1;

/// A request line from the addon.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// A question.
    Ask {
        /// The request id; the reply carries the same id.
        id: u64,
        /// The question text; may be empty when the context holds a button.
        question: String,
        /// The Blender context snapshot.
        #[serde(default)]
        context: ContextSnapshot,
        /// The LLM for a question the router does not answer.
        #[serde(default)]
        llm: Option<LlmField>,
        /// The session to ask, by id.
        #[serde(default)]
        session: Option<String>,
    },
    /// The providers with their key state and the voice engines, for the
    /// Settings panel.
    Status {
        /// The request id.
        #[serde(default)]
        id: Option<u64>,
        /// The STT settings to check.
        #[serde(default)]
        stt: SttOptions,
        /// `true`: check the subscription CLIs again (runs their status
        /// calls on a worker thread).
        #[serde(default)]
        cli: bool,
    },
    /// The session settings from the addon preferences.
    Configure {
        /// The request id.
        #[serde(default)]
        id: Option<u64>,
        /// The settings.
        #[serde(default)]
        sessions: SessionSettings,
    },
    /// Opens a session for a backend and model, or returns the one that
    /// exists for that key.
    SessionOpen {
        /// The request id.
        id: u64,
        /// The provider and access.
        backend: BackendField,
        /// The model; empty means the default of the backend.
        #[serde(default)]
        model: Option<String>,
        /// Warm the session in the background.
        #[serde(default)]
        warm: bool,
    },
    /// Every session with its state and stats.
    SessionList {
        /// The request id.
        id: u64,
    },
    /// Clears one session: memory, summary and live context.
    SessionClear {
        /// The request id.
        id: u64,
        /// The session id.
        session: String,
    },
    /// Closes one session.
    SessionClose {
        /// The request id.
        id: u64,
        /// The session id.
        session: String,
    },
    /// Starts a session's process in the background.
    Warm {
        /// The request id.
        id: u64,
        /// The session id.
        session: String,
    },
    /// Ends a warm-up (or a warm process with no turn running).
    WarmCancel {
        /// The request id.
        id: u64,
        /// The session id.
        session: String,
    },
    /// Stops an ask: interrupts its running turn, or removes it from the
    /// queue.
    Stop {
        /// The request id.
        id: u64,
        /// The id of the ask to stop.
        ask: u64,
    },
    /// "Check" in Settings: one tiny ping turn ("Say OK.") on the CLI, in a
    /// process of its own. Never automatic: it uses a turn of the plan.
    CliCheck {
        /// The request id.
        id: u64,
        /// `claude` or `codex`.
        kind: CliKind,
    },
    /// Start recording the microphone.
    ListenStart {
        /// The request id.
        id: u64,
        /// The STT settings.
        #[serde(default)]
        stt: SttOptions,
    },
    /// Stop recording and transcribe.
    ListenStop {
        /// The request id.
        id: u64,
    },
    /// Stop recording, no transcript.
    ListenCancel {
        /// The request id.
        id: u64,
    },
    /// Transcribe an audio file (file input mode).
    Transcribe {
        /// The request id.
        id: u64,
        /// The audio file path.
        file: String,
        /// The STT settings.
        #[serde(default)]
        stt: SttOptions,
    },
    /// Speak an answer.
    Speak {
        /// The request id.
        id: u64,
        /// The answer text.
        text: String,
        /// The TTS settings.
        #[serde(default)]
        tts: TtsOptions,
    },
    /// Stop the speech.
    SpeakStop {
        /// The request id.
        id: u64,
    },
    /// List the TTS voices.
    Voices {
        /// The request id.
        id: u64,
        /// The TTS settings.
        #[serde(default)]
        tts: TtsOptions,
    },
    /// A start-up check.
    Ping {
        /// An optional id, echoed in the pong.
        #[serde(default)]
        id: Option<u64>,
    },
    /// "New chat": clears the conversation memory and the active guide.
    Reset {
        /// The request id.
        #[serde(default)]
        id: Option<u64>,
    },
    /// A fresh snapshot while a guide is active.
    Progress {
        /// The request id.
        id: u64,
        /// The guide id.
        guide: String,
        /// The Blender context snapshot.
        #[serde(default)]
        context: ContextSnapshot,
    },
    /// Back or Next in the guide panel.
    GuideGoto {
        /// The request id.
        id: u64,
        /// The guide id.
        guide: String,
        /// The step to go to, counted from 1.
        step: u32,
        /// The Blender context snapshot at the click.
        #[serde(default)]
        context: ContextSnapshot,
    },
    /// "Stop guide".
    GuideCancel {
        /// The request id.
        id: u64,
        /// The guide id.
        guide: String,
    },
}

/// The `llm` field of an ask.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LlmField {
    /// `xai`, `anthropic` or `openai`.
    #[serde(default)]
    pub provider: Option<String>,
    /// The model id; empty or missing means the provider's default.
    #[serde(default)]
    pub model: Option<String>,
    /// `auto`, `api` or `cli`; missing means `api`.
    #[serde(default)]
    pub access: Option<String>,
}

/// The `backend` field of `session_open`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BackendField {
    /// `xai`, `anthropic` or `openai`.
    pub provider: String,
    /// `auto`, `api` or `cli`; missing means `auto`.
    #[serde(default)]
    pub access: Option<String>,
}

/// One provider in a status reply. It says whether a key is set, never the
/// key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderStatus {
    /// `xai`, `anthropic` or `openai`.
    pub id: ProviderId,
    /// The name the panel shows.
    pub label: &'static str,
    /// The key variable.
    pub env_var: &'static str,
    /// `true` when the key variable is set in the core's environment.
    pub key: bool,
    /// The default model.
    pub default_model: &'static str,
    /// The models of the picker.
    pub models: &'static [&'static str],
}

/// The status of every provider, in [`ProviderId::ALL`] order.
pub fn provider_status(keys: &KeySource) -> Vec<ProviderStatus> {
    ProviderId::ALL
        .into_iter()
        .map(|id| ProviderStatus {
            id,
            label: id.label(),
            env_var: id.env_var(),
            key: keys.has_key(id),
            default_model: id.default_model(),
            models: id.models(),
        })
        .collect()
}

/// The LLM answers of one provider and access in this core session.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProviderTotal {
    /// The provider.
    pub provider: ProviderId,
    /// `api` or `cli`: a subscription (cli) answer has no charge.
    pub access: &'static str,
    /// LLM answers so far.
    pub answers: u64,
    /// Their summed cost in USD (answers without a price count as 0).
    pub cost_usd: f64,
    /// Their summed latency in milliseconds.
    pub latency_ms: f64,
}

/// Where an answer comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The System 1 router.
    Router,
    /// The LLM.
    Llm,
    /// An error; `code` says which.
    Error,
}

/// Latency, tokens and cost of one answer.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Usage {
    /// Time from request to answer in the core, in milliseconds.
    pub latency_ms: f64,
    /// The provider, for LLM answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderId>,
    /// The model, for LLM answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// All input tokens.
    pub input_tokens: u64,
    /// The cached part of the input tokens.
    pub cached_input_tokens: u64,
    /// All output tokens, reasoning included.
    pub output_tokens: u64,
    /// The reasoning part of the output tokens.
    pub reasoning_tokens: u64,
    /// The cost in USD; `null` for a model without a price. For a
    /// subscription turn see `cost_kind`.
    pub cost_usd: Option<f64>,
    /// Time from sending the question to the first token, for CLI turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<f64>,
    /// `api` or `cli`, for LLM answers of a session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<&'static str>,
    /// `billed`, `notional` (Claude subscription) or `included` (Codex
    /// subscription).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_kind: Option<&'static str>,
}

/// The conversation memory after an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MemoryInfo {
    /// Stored turns.
    pub turns: usize,
    /// Estimated tokens of the stored turns.
    pub tokens: usize,
    /// The token budget.
    pub budget: usize,
    /// How many times the memory was compacted.
    pub compacted: u32,
    /// Estimated tokens of the compact summary.
    pub summary_tokens: usize,
}

/// One step of a guide, as the panel shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GuideStepInfo {
    /// The step text.
    pub text: String,
    /// What the addon highlights for this step.
    pub highlight: Highlight,
}

/// A guide that an answer starts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GuideInfo {
    /// The guide id, for `progress`, `guide_goto` and `guide_cancel`.
    pub id: String,
    /// The guide title.
    pub title: String,
    /// The current step, counted from 1.
    pub step: u32,
    /// The number of steps.
    pub total: u32,
    /// All steps.
    pub steps: Vec<GuideStepInfo>,
}

/// An answer line.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Answer {
    /// The protocol version.
    pub v: u32,
    /// The request id, `null` when the request line could not be read.
    pub id: Option<u64>,
    /// Where the answer comes from.
    pub source: Source,
    /// The error code, only for errors.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The text for the panel.
    pub text: String,
    /// What the addon highlights.
    pub highlight: Highlight,
    /// Latency, tokens and cost.
    pub usage: Usage,
    /// The conversation memory after this answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryInfo>,
    /// The guide this answer starts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guide: Option<GuideInfo>,
    /// The router intent, for router answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intent: Option<String>,
    /// The LLM answers per provider in this core session, on LLM answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totals: Option<Vec<ProviderTotal>>,
    /// The session that answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// `true` when Stop, Clear or a session close ended the ask.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// Why a stopped ask ended: `stopped`, `context cleared`, `session
    /// closed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The state of the active guide after a guide request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuideStep {
    /// The request id.
    pub id: u64,
    /// The guide id of the request.
    pub guide: String,
    /// The current step, counted from 1.
    pub step: u32,
    /// The number of steps.
    pub total: u32,
    /// `true` when the guide is over (finished or cancelled).
    pub done: bool,
    /// `true` when the guide was cancelled.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cancelled: bool,
    /// `true` when the guide id is not the active guide; the addon ignores it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
}

/// A reply line to the addon. One reply is built and written per line, so
/// the size gap between the variants does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    /// An answer or an error.
    Answer(Answer),
    /// The reply to a ping.
    Pong {
        /// The ping id.
        id: Option<u64>,
        /// The core version.
        version: String,
        /// The protocol version.
        protocol: u32,
        /// The oldest request version this core answers.
        min_protocol: u32,
        /// The additive features: `stream`, `sessions`, `cli`.
        features: Vec<&'static str>,
    },
    /// The reply to a reset.
    ResetDone {
        /// The reset id.
        id: Option<u64>,
    },
    /// The reply to a guide request.
    GuideStep(GuideStep),
    /// The reply to a status request.
    Status {
        /// The request id.
        id: Option<u64>,
        /// Every provider with its key state and models.
        providers: Vec<ProviderStatus>,
        /// Whether voice input can run.
        stt: EngineStatus,
        /// Whether speech output can run.
        tts: EngineStatus,
        /// The subscription CLIs, once checked.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        cli: Vec<CliStatus>,
        /// How each provider's access setting resolves.
        access: Vec<AccessInfo>,
    },
    /// The reply to `configure`.
    Configured {
        /// The request id.
        id: Option<u64>,
        /// How each provider's access setting resolves.
        access: Vec<AccessInfo>,
    },
    /// A session: the reply to `session_open`, `warm` and `warm_cancel`.
    Session(SessionReply),
    /// The reply to `session_list`.
    Sessions {
        /// The request id.
        id: u64,
        /// Every session.
        sessions: Vec<SessionInfo>,
    },
    /// The reply to `session_clear`.
    SessionCleared {
        /// The request id.
        id: u64,
        /// The session id.
        session: String,
    },
    /// The reply to `session_close`.
    SessionClosed {
        /// The request id.
        id: u64,
        /// The session id.
        session: String,
    },
    /// An ask waits behind a running turn (or a warm-up) of its session.
    Queued {
        /// The ask id.
        id: u64,
        /// The session id.
        session: String,
        /// How many asks are in front of it.
        position: usize,
    },
    /// More text of a streaming answer.
    AnswerDelta {
        /// The ask id.
        id: u64,
        /// The session id.
        session: String,
        /// The new text (the highlight line never comes here).
        text: String,
    },
    /// The reply to `stop`.
    Stopping {
        /// The request id.
        id: u64,
        /// The ask that is stopped.
        ask: u64,
        /// `false` when no running or queued ask has this id.
        found: bool,
    },
    /// The reply to `cli_check`.
    CliCheck {
        /// The request id.
        id: u64,
        /// The CLI.
        kind: CliKind,
        /// The ping turn answered.
        ok: bool,
        /// The answer, or what failed.
        text: String,
        /// Time to the first token of the ping.
        ttft_ms: Option<f64>,
    },
    /// Recording started.
    Listening {
        /// The request id.
        id: u64,
    },
    /// The text of a recording or a file.
    Transcript {
        /// The request id.
        id: u64,
        /// The text; empty when nothing was heard.
        text: String,
        /// The recording length, for a recording.
        #[serde(skip_serializing_if = "Option::is_none")]
        audio_ms: Option<f64>,
        /// Time from the request to the text.
        latency_ms: f64,
    },
    /// The recording was dropped.
    ListenCancelled {
        /// The request id.
        id: u64,
    },
    /// Speech started.
    Speaking {
        /// The request id.
        id: u64,
    },
    /// Speech ended.
    Spoken {
        /// The speak request id.
        id: u64,
        /// `true` when a stop or a new speak ended it.
        cancelled: bool,
    },
    /// The reply to a speak stop.
    SpeakStopped {
        /// The request id.
        id: u64,
    },
    /// The TTS voices.
    Voices {
        /// The request id.
        id: u64,
        /// The voice names.
        voices: Vec<String>,
    },
}

/// An open question for the LLM, with what [`Session::finish_llm`] needs.
#[derive(Debug, Clone, PartialEq)]
pub struct LlmJob {
    /// The request id.
    pub id: u64,
    /// The question text.
    pub question: String,
    /// The Blender context snapshot.
    pub context: ContextSnapshot,
    /// The conversation so far, oldest first.
    pub history: Vec<Turn>,
    /// The session epoch at dispatch; a reset in between changes it.
    pub epoch: u64,
    /// The ask sequence number of this question.
    pub ask_seq: u64,
    /// The provider and model to ask.
    pub choice: LlmChoice,
    /// The session id.
    pub chat: String,
    /// The session's own epoch at dispatch; a Clear changes it.
    pub chat_epoch: u64,
    /// `true`: run it with [`Session::run_cli`] (a CLI session, one turn at
    /// a time); else with the API client.
    pub cli: bool,
    /// For a CLI ask: how many asks are in front of it at dispatch.
    pub position: usize,
}

/// Work that runs on a worker thread and writes its own reply.
#[derive(Debug, Clone, PartialEq)]
pub enum Task {
    /// A status reply with the CLIs checked again.
    Status {
        /// The request id.
        id: Option<u64>,
        /// The STT settings to check.
        stt: SttOptions,
    },
    /// A ping turn on a CLI.
    CliCheck {
        /// The request id.
        id: u64,
        /// The CLI.
        kind: CliKind,
    },
    /// The CLI status calls of a configure (the settings are stored at
    /// dispatch): a status line, then the configured line.
    Configure {
        /// The request id.
        id: Option<u64>,
    },
    /// An ask that waits for a CLI status check: the CLI is checked again,
    /// then the ask runs.
    Ask {
        /// The request id.
        id: u64,
        /// The question.
        question: String,
        /// The Blender context.
        context: Box<ContextSnapshot>,
        /// Where the ask goes.
        target: Target,
        /// When the ask came.
        started: Instant,
        /// The CLI to check.
        kind: CliKind,
    },
}

/// What the core does with a request line.
/// One value per request line, so the size gap does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Dispatch {
    /// Write this reply at once.
    Reply(Response),
    /// Ask the LLM (on a worker thread), then write
    /// [`Session::finish_llm`]'s reply.
    Llm(LlmJob),
    /// Run a voice job on a worker thread with
    /// [`crate::voice::Voice::run`]; it writes one or more replies.
    Voice(VoiceJob),
    /// Run a task on a worker thread with [`Session::run_task`].
    Task(Task),
}

/// Handles one request line: router answers, pongs, guide steps and errors
/// come back at once; open questions come back as [`Dispatch::Llm`].
pub fn dispatch(session: &Session, line: &str) -> Dispatch {
    let started = Instant::now();
    let value: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(e) => {
            let error = CoreError::BadRequest(e.to_string());
            return Dispatch::Reply(error_response(None, &error, 0.0));
        }
    };
    let id = value.get("id").and_then(Value::as_u64);
    if let Some(v) = value.get("v").and_then(Value::as_u64) {
        if v > u64::from(PROTOCOL_VERSION) {
            return Dispatch::Reply(error_response(id, &CoreError::BadVersion(v), 0.0));
        }
    }
    let request = match serde_json::from_value::<Request>(value) {
        Ok(request) => request,
        Err(e) => {
            let error = CoreError::BadRequest(e.to_string());
            return Dispatch::Reply(error_response(id, &error, 0.0));
        }
    };
    match request {
        Request::Ping { id } => Dispatch::Reply(Response::Pong {
            id,
            version: env!("CARGO_PKG_VERSION").to_string(),
            protocol: PROTOCOL_VERSION,
            min_protocol: MIN_PROTOCOL,
            features: vec!["stream", "sessions", "cli"],
        }),
        Request::Status { id, stt, cli: true } => Dispatch::Task(Task::Status { id, stt }),
        Request::Status {
            id,
            stt,
            cli: false,
        } => Dispatch::Reply(session.status_reply(id, &stt, false)),
        Request::Configure { id, sessions } => {
            session.store_settings(sessions);
            Dispatch::Task(Task::Configure { id })
        }
        Request::SessionOpen {
            id,
            backend,
            model,
            warm,
        } => Dispatch::Reply(match session.open(id, &backend, model.as_deref(), warm) {
            Ok(reply) => Response::Session(reply),
            Err(error) => error_response(Some(id), &error, 0.0),
        }),
        Request::SessionList { id } => Dispatch::Reply(Response::Sessions {
            id,
            sessions: session.list(),
        }),
        Request::SessionClear { id, session: chat } => {
            Dispatch::Reply(match session.clear(&chat) {
                Ok(()) => Response::SessionCleared { id, session: chat },
                Err(error) => error_response(Some(id), &error, 0.0),
            })
        }
        Request::SessionClose { id, session: chat } => {
            Dispatch::Reply(match session.close(&chat) {
                Ok(()) => Response::SessionClosed { id, session: chat },
                Err(error) => error_response(Some(id), &error, 0.0),
            })
        }
        Request::Warm { id, session: chat } => Dispatch::Reply(match session.warm(id, &chat) {
            Ok(reply) => Response::Session(reply),
            Err(error) => error_response(Some(id), &error, 0.0),
        }),
        Request::WarmCancel { id, session: chat } => {
            Dispatch::Reply(match session.warm_cancel(id, &chat) {
                Ok(reply) => Response::Session(reply),
                Err(error) => error_response(Some(id), &error, 0.0),
            })
        }
        Request::Stop { id, ask } => Dispatch::Reply(Response::Stopping {
            id,
            ask,
            found: session.stop(ask),
        }),
        Request::CliCheck { id, kind } => Dispatch::Task(Task::CliCheck { id, kind }),
        Request::ListenStart { id, stt } => Dispatch::Voice(VoiceJob::ListenStart { id, stt }),
        Request::ListenStop { id } => Dispatch::Voice(VoiceJob::ListenStop { id }),
        Request::ListenCancel { id } => {
            session.voice().listen_cancel();
            Dispatch::Reply(Response::ListenCancelled { id })
        }
        Request::Transcribe { id, file, stt } => {
            Dispatch::Voice(VoiceJob::Transcribe { id, file, stt })
        }
        Request::Speak { id, text, tts } => Dispatch::Voice(VoiceJob::Speak { id, text, tts }),
        Request::SpeakStop { id } => {
            session.voice().speak_stop();
            Dispatch::Reply(Response::SpeakStopped { id })
        }
        Request::Voices { id, tts } => Dispatch::Voice(VoiceJob::Voices { id, tts }),
        Request::Reset { id } => {
            session.reset();
            Dispatch::Reply(Response::ResetDone { id })
        }
        Request::Progress {
            id,
            guide,
            mut context,
        } => {
            context.cap();
            Dispatch::Reply(Response::GuideStep(session.progress(id, &guide, &context)))
        }
        Request::GuideGoto {
            id,
            guide,
            step,
            mut context,
        } => {
            context.cap();
            Dispatch::Reply(Response::GuideStep(
                session.goto(id, &guide, step, &context),
            ))
        }
        Request::GuideCancel { id, guide } => {
            Dispatch::Reply(Response::GuideStep(session.cancel(id, &guide)))
        }
        Request::Ask {
            id,
            question,
            mut context,
            llm,
            session: chat,
        } => {
            context.cap();
            if question.trim().is_empty() && !context.has_button() {
                let error = CoreError::BadRequest("type a question first".to_string());
                return Dispatch::Reply(error_response(Some(id), &error, 0.0));
            }
            let target = match (chat, llm) {
                (Some(chat), _) => Target::Session(chat),
                (None, Some(llm)) => {
                    let access = llm.access.clone().unwrap_or_else(|| "api".to_string());
                    let choice = match LlmChoice::new(llm.provider.as_deref(), llm.model.as_deref())
                    {
                        Ok(choice) => choice,
                        Err(error) => {
                            return Dispatch::Reply(error_response(Some(id), &error, 0.0))
                        }
                    };
                    let explicit_model = llm
                        .model
                        .as_deref()
                        .map(str::trim)
                        .filter(|m| !m.is_empty())
                        .map(str::to_string);
                    Target::Llm {
                        choice,
                        access,
                        explicit_model,
                    }
                }
                (None, None) => Target::Active,
            };
            session.ask(id, question, context, target, started)
        }
    }
}

/// Turns an LLM result into an answer line, without memory or guide.
pub fn llm_response(id: u64, result: Result<LlmAnswer, CoreError>, latency_ms: f64) -> Response {
    match result {
        Ok(answer) => {
            let TokenCounts {
                input,
                cached_input,
                output,
                reasoning,
            } = answer.tokens;
            Response::Answer(Answer {
                v: PROTOCOL_VERSION,
                id: Some(id),
                source: Source::Llm,
                code: None,
                text: answer.text,
                highlight: answer.highlight,
                usage: Usage {
                    latency_ms,
                    provider: Some(answer.provider),
                    model: Some(answer.model),
                    input_tokens: input,
                    cached_input_tokens: cached_input,
                    output_tokens: output,
                    reasoning_tokens: reasoning,
                    cost_usd: answer.cost_usd,
                    ..Usage::default()
                },
                memory: None,
                guide: None,
                intent: None,
                totals: None,
                session: None,
                stopped: false,
                reason: None,
            })
        }
        Err(error) => error_response(Some(id), &error, latency_ms),
    }
}

/// A router answer line.
pub fn router_response(
    id: u64,
    intent: &str,
    text: String,
    highlight: Highlight,
    started: Instant,
) -> Response {
    Response::Answer(Answer {
        v: PROTOCOL_VERSION,
        id: Some(id),
        source: Source::Router,
        code: None,
        text,
        highlight,
        usage: Usage {
            latency_ms: elapsed_ms(started),
            cost_usd: Some(0.0),
            ..Usage::default()
        },
        memory: None,
        guide: None,
        intent: Some(intent.to_string()),
        totals: None,
        session: None,
        stopped: false,
        reason: None,
    })
}

/// An error answer line.
pub fn error_response(id: Option<u64>, error: &CoreError, latency_ms: f64) -> Response {
    Response::Answer(Answer {
        v: PROTOCOL_VERSION,
        id,
        source: Source::Error,
        code: Some(error.code().to_string()),
        text: error.to_string(),
        highlight: Highlight::None,
        usage: Usage {
            latency_ms,
            cost_usd: Some(0.0),
            ..Usage::default()
        },
        memory: None,
        guide: None,
        intent: None,
        totals: None,
        session: None,
        stopped: false,
        reason: None,
    })
}

/// Milliseconds since `started`.
pub fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}
