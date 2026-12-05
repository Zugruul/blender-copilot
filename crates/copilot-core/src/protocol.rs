//! The JSON-lines protocol between the Blender addon and the core.
//!
//! One UTF-8 JSON object per line. Requests:
//! `{"v":1,"id":7,"type":"ask","question":"...","context":{...}}` and
//! `{"type":"ping","id":1}`. Replies: `{"type":"answer",...}` and
//! `{"type":"pong","version":"0.1.0","protocol":1}`.

use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::accounting::TokenCounts;
use crate::context::ContextSnapshot;
use crate::error::CoreError;
use crate::highlight::Highlight;
use crate::llm::LlmAnswer;
use crate::router::Router;

/// The protocol version. The addon refuses a core with another version.
pub const PROTOCOL_VERSION: u32 = 1;

/// A request line from the addon.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// A question.
    Ask {
        /// The request id; the reply carries the same id.
        id: u64,
        /// The question text.
        question: String,
        /// The Blender context snapshot.
        #[serde(default)]
        context: ContextSnapshot,
    },
    /// A start-up check.
    Ping {
        /// An optional id, echoed in the pong.
        #[serde(default)]
        id: Option<u64>,
    },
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
    /// The cost in USD; `null` for a model without a price.
    pub cost_usd: Option<f64>,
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
}

/// A reply line to the addon.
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
    },
}

/// What the core does with a request line.
#[derive(Debug, Clone, PartialEq)]
pub enum Dispatch {
    /// Write this reply at once.
    Reply(Response),
    /// Ask the LLM (on a worker thread), then write [`llm_response`].
    Llm {
        /// The request id.
        id: u64,
        /// The question text.
        question: String,
        /// The Blender context snapshot.
        context: ContextSnapshot,
    },
}

/// Handles one request line: router answers, pongs and errors come back at
/// once; open questions come back as [`Dispatch::Llm`].
pub fn dispatch(router: &Router, line: &str) -> Dispatch {
    let started = Instant::now();
    let request = match serde_json::from_str::<Request>(line) {
        Ok(request) => request,
        Err(e) => {
            let id = serde_json::from_str::<Value>(line)
                .ok()
                .and_then(|v| v.get("id").and_then(Value::as_u64));
            return Dispatch::Reply(error_response(
                id,
                &CoreError::BadRequest(e.to_string()),
                0.0,
            ));
        }
    };
    match request {
        Request::Ping { id } => Dispatch::Reply(Response::Pong {
            id,
            version: env!("CARGO_PKG_VERSION").to_string(),
            protocol: PROTOCOL_VERSION,
        }),
        Request::Ask { id, question, .. } if question.trim().is_empty() => {
            let error = CoreError::BadRequest("type a question first".to_string());
            Dispatch::Reply(error_response(Some(id), &error, 0.0))
        }
        Request::Ask {
            id,
            question,
            context,
        } => match router.route(&question, &context) {
            Some(hit) => Dispatch::Reply(Response::Answer(Answer {
                v: PROTOCOL_VERSION,
                id: Some(id),
                source: Source::Router,
                code: None,
                text: hit.text,
                highlight: hit.highlight,
                usage: Usage {
                    latency_ms: elapsed_ms(started),
                    cost_usd: Some(0.0),
                    ..Usage::default()
                },
            })),
            None => Dispatch::Llm {
                id,
                question,
                context,
            },
        },
    }
}

/// Turns an LLM result into an answer line.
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
                    model: Some(answer.model),
                    input_tokens: input,
                    cached_input_tokens: cached_input,
                    output_tokens: output,
                    reasoning_tokens: reasoning,
                    cost_usd: answer.cost_usd,
                },
            })
        }
        Err(error) => error_response(Some(id), &error, latency_ms),
    }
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
    })
}

/// Milliseconds since `started`.
pub fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}
