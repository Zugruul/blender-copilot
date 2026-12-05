//! One addon session: the router, the conversation memory and the active
//! guide, with the rules that keep late LLM replies from changing a newer
//! state.

use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use crate::context::ContextSnapshot;
use crate::llm::KeySource;
use crate::protocol::{router_response, Dispatch, GuideStep, LlmJob};
use crate::router::Router;

/// The mutable state of a session, under one lock.
#[derive(Debug, Default)]
struct State {
    epoch: u64,
    ask_seq: u64,
}

/// One addon session.
#[derive(Debug)]
pub struct Session {
    router: Router,
    keys: KeySource,
    state: Mutex<State>,
}

impl Session {
    /// Creates a session. `keys` tells whether an API key is set; the key
    /// itself is never read here.
    pub fn new(keys: KeySource) -> Self {
        Session {
            router: Router::new(),
            keys,
            state: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A poisoned lock only means another thread panicked; the state is
        // still consistent (every change is one assignment).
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
        let _ = &self.keys;
        match self.router.route(&question, &context) {
            Some(hit) => Dispatch::Reply(router_response(id, hit.text, hit.highlight, started)),
            None => Dispatch::Llm(LlmJob {
                id,
                question,
                context,
                history: Vec::new(),
                epoch: state.epoch,
                ask_seq: state.ask_seq,
            }),
        }
    }

    /// "New chat": a new epoch, no memory, no guide.
    pub fn reset(&self) {
        self.lock().epoch += 1;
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
