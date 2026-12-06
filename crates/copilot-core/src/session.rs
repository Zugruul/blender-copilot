//! One addon session: the router, the conversation memory and the active
//! guide, with the rules that keep late LLM replies from changing a newer
//! state.
//!
//! - `reset` starts a new epoch. An LLM reply of an older epoch is still
//!   answered, but its turn is not stored.
//! - Every ask gets an `ask_seq`. Turns are stored in `ask_seq` order, so the
//!   memory keeps the question order in any completion order.
//! - A follow-up ("and in Edit Mode?") with memory and an API key skips the
//!   router, so the LLM sees the history. Without a key the router answers.

use std::fmt;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use crate::context::ContextSnapshot;
use crate::error::CoreError;
use crate::llm::{KeySource, LlmAnswer};
use crate::memory::{Conversation, Turn, TOKEN_BUDGET};
use crate::protocol::{
    llm_response, router_response, Dispatch, GuideStep, LlmJob, MemoryInfo, Response, Source,
};
use crate::router::Router;

/// Words that mark a follow-up when they start the question.
const FOLLOW_UP_WORDS: &[&str] = &["and", "but", "then", "also", "instead", "so"];

/// Two-word starts that mark a follow-up.
const FOLLOW_UP_STARTS: &[[&str; 2]] = &[["what", "about"], ["how", "about"]];

/// `true` when the question starts with a follow-up marker.
pub fn is_follow_up(question: &str) -> bool {
    let lower = question.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    match words.as_slice() {
        [first, rest @ ..] => {
            FOLLOW_UP_WORDS.contains(first)
                || rest
                    .first()
                    .is_some_and(|second| FOLLOW_UP_STARTS.contains(&[*first, *second]))
        }
        [] => false,
    }
}

/// The mutable state of a session, under one lock.
#[derive(Debug, Default)]
struct State {
    memory: Conversation,
    epoch: u64,
    ask_seq: u64,
}

impl State {
    fn memory_info(&self) -> MemoryInfo {
        MemoryInfo {
            turns: self.memory.len(),
            tokens: self.memory.tokens(),
            budget: TOKEN_BUDGET,
        }
    }
}

/// One addon session.
pub struct Session {
    router: Router,
    keys: KeySource,
    state: Mutex<State>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock();
        f.debug_struct("Session")
            .field("keys", &self.keys)
            .field("memory", &state.memory)
            .field("epoch", &state.epoch)
            .field("ask_seq", &state.ask_seq)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Creates a session. `keys` tells whether an API key is set; the key
    /// value is never kept here.
    pub fn new(keys: KeySource) -> Self {
        Session {
            router: Router::new(),
            keys,
            state: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A poisoned lock only means another thread panicked; every change
        // of the state is complete before the lock is released.
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Handles an ask: a router answer at once, or an LLM job.
    pub fn ask(
        &self,
        id: u64,
        question: String,
        context: ContextSnapshot,
        started: Instant,
    ) -> Dispatch {
        let mut state = self.lock();
        state.ask_seq += 1;
        let seq = state.ask_seq;
        let follow_up = !state.memory.is_empty() && is_follow_up(&question) && self.keys.has_key();
        if !follow_up {
            if let Some(hit) = self.router.route(&question, &context) {
                state.memory.insert(
                    seq,
                    Turn {
                        question: question.clone(),
                        answer: hit.text.clone(),
                    },
                );
                let mut response =
                    router_response(id, hit.intent_id, hit.text, hit.highlight, started);
                if let Response::Answer(answer) = &mut response {
                    answer.memory = Some(state.memory_info());
                }
                return Dispatch::Reply(response);
            }
        }
        Dispatch::Llm(LlmJob {
            id,
            question,
            context,
            history: state.memory.turns(),
            epoch: state.epoch,
            ask_seq: seq,
        })
    }

    /// Builds the answer line of a finished LLM job. The turn is stored only
    /// when no reset came in between.
    pub fn finish_llm(
        &self,
        job: LlmJob,
        result: Result<LlmAnswer, CoreError>,
        latency_ms: f64,
    ) -> Response {
        let mut response = llm_response(job.id, result, latency_ms);
        if let Response::Answer(answer) = &mut response {
            if answer.source == Source::Llm {
                let mut state = self.lock();
                if job.epoch == state.epoch {
                    state.memory.insert(
                        job.ask_seq,
                        Turn {
                            question: job.question,
                            answer: answer.text.clone(),
                        },
                    );
                }
                answer.memory = Some(state.memory_info());
            }
        }
        response
    }

    /// "New chat": a new epoch, no memory, no guide.
    pub fn reset(&self) {
        let mut state = self.lock();
        state.epoch += 1;
        state.memory.clear();
    }

    /// A progress snapshot for guide `guide`.
    pub fn progress(&self, id: u64, guide: &str, _context: &ContextSnapshot) -> GuideStep {
        stale(id, guide)
    }

    /// Back or Next to step `step` of guide `guide`.
    pub fn goto(&self, id: u64, guide: &str, _step: u32, _context: &ContextSnapshot) -> GuideStep {
        stale(id, guide)
    }

    /// Stops guide `guide`.
    pub fn cancel(&self, id: u64, guide: &str) -> GuideStep {
        stale(id, guide)
    }
}

fn stale(id: u64, guide: &str) -> GuideStep {
    GuideStep {
        id,
        guide: guide.to_string(),
        step: 0,
        total: 0,
        done: false,
        cancelled: false,
        stale: true,
    }
}
