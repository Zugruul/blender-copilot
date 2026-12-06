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

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use crate::context::ContextSnapshot;
use crate::error::CoreError;
use crate::guide::{from_llm, recipe, ActiveGuide, Guide};
use crate::llm::{KeySource, LlmAnswer, LlmChoice};
use crate::memory::{Conversation, Turn, TOKEN_BUDGET};
use crate::protocol::{
    elapsed_ms, error_response, llm_response, provider_status, router_response, Dispatch,
    GuideInfo, GuideStep, LlmJob, MemoryInfo, ProviderStatus, ProviderTotal, Response, Source,
};
use crate::provider::ProviderId;
use crate::router::Router;
use crate::voice::{Voice, VoiceEnv};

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
    /// The `ask_seq` of the active guide, or the highest `ask_seq`
    /// dispatched at the last cancel or reset. An LLM guide installs only
    /// with a higher `ask_seq`.
    installed_seq: u64,
    guide: Option<ActiveGuide>,
    guides_started: u64,
    /// LLM answers per provider in this core session; a reset keeps them.
    totals: BTreeMap<ProviderId, ProviderTotal>,
}

impl State {
    /// Adds one LLM answer to its provider's total.
    fn count(&mut self, provider: ProviderId, cost_usd: Option<f64>, latency_ms: f64) {
        let total = self.totals.entry(provider).or_insert(ProviderTotal {
            provider,
            answers: 0,
            cost_usd: 0.0,
            latency_ms: 0.0,
        });
        total.answers += 1;
        total.cost_usd += cost_usd.unwrap_or(0.0);
        total.latency_ms += latency_ms;
    }

    fn memory_info(&self) -> MemoryInfo {
        MemoryInfo {
            turns: self.memory.len(),
            tokens: self.memory.tokens(),
            budget: TOKEN_BUDGET,
        }
    }

    /// Starts `guide` for the ask `seq`; returns what the answer carries.
    fn install(&mut self, guide: Guide, seq: u64, context: &ContextSnapshot) -> GuideInfo {
        self.guides_started += 1;
        let active = ActiveGuide::start(format!("g{}", self.guides_started), guide, context);
        let info = active.info();
        self.guide = Some(active);
        self.installed_seq = seq;
        info
    }

    /// The active guide when its id is `id`.
    fn guide_named(&mut self, id: &str) -> Option<&mut ActiveGuide> {
        self.guide.as_mut().filter(|g| g.id() == id)
    }

    /// Ends the active guide; guides asked before now cannot install.
    fn drop_guide(&mut self) {
        self.guide = None;
        self.installed_seq = self.ask_seq;
    }
}

/// One addon session.
pub struct Session {
    router: Router,
    keys: KeySource,
    state: Mutex<State>,
    voice: Voice,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock();
        f.debug_struct("Session")
            .field("keys", &self.keys)
            .field("memory", &state.memory)
            .field("epoch", &state.epoch)
            .field("ask_seq", &state.ask_seq)
            .field("installed_seq", &state.installed_seq)
            .field("guide", &state.guide.as_ref().map(ActiveGuide::id))
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Creates a session. `keys` tells whether an API key is set; the key
    /// value is never kept here.
    pub fn new(keys: KeySource) -> Self {
        Session::with_voice(keys, VoiceEnv::from_env())
    }

    /// Creates a session whose voice tools are looked up in `voice`.
    pub fn with_voice(keys: KeySource, voice: VoiceEnv) -> Self {
        Session {
            router: Router::new(),
            keys,
            state: Mutex::new(State::default()),
            voice: Voice::new(voice),
        }
    }

    /// The voice engine.
    pub fn voice(&self) -> &Voice {
        &self.voice
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A poisoned lock only means another thread panicked; every change
        // of the state is complete before the lock is released.
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Handles an ask: a router answer at once (with a guide for a recipe
    /// intent), or an LLM job.
    pub fn ask(
        &self,
        id: u64,
        question: String,
        context: ContextSnapshot,
        choice: LlmChoice,
        started: Instant,
    ) -> Dispatch {
        let mut state = self.lock();
        state.ask_seq += 1;
        let seq = state.ask_seq;
        let has_key = self.keys.has_key(choice.provider);
        let follow_up = !state.memory.is_empty() && is_follow_up(&question) && has_key;
        if !follow_up {
            if let Some(hit) = self.router.route(&question, &context) {
                let guide = recipe(hit.intent_id).map(|g| state.install(g, seq, &context));
                let remembered = match &state.guide {
                    Some(active) if guide.is_some() => active.memory_text(),
                    _ => hit.text.clone(),
                };
                state.memory.insert(
                    seq,
                    Turn {
                        question: remembered_question(&question, &context),
                        answer: remembered,
                    },
                );
                let mut response =
                    router_response(id, hit.intent_id, hit.text, hit.highlight, started);
                if let Response::Answer(answer) = &mut response {
                    answer.memory = Some(state.memory_info());
                    answer.guide = guide;
                }
                return Dispatch::Reply(response);
            }
        }
        if !has_key {
            return Dispatch::Reply(no_key_response(
                id,
                choice.provider,
                &self.router.suggest(&question),
                started,
            ));
        }
        Dispatch::Llm(LlmJob {
            id,
            question,
            context,
            history: state.memory.turns(),
            epoch: state.epoch,
            ask_seq: seq,
            choice,
        })
    }

    /// Builds the answer line of a finished LLM job.
    ///
    /// The turn is stored only when no reset came in between. A guide in
    /// the reply installs only when, in addition, no newer guide, cancel or
    /// reset came after the ask; else the text is shown without the guide.
    pub fn finish_llm(
        &self,
        job: LlmJob,
        result: Result<LlmAnswer, CoreError>,
        latency_ms: f64,
    ) -> Response {
        let steps = result.as_ref().ok().and_then(|a| a.steps.clone());
        let mut response = llm_response(job.id, result, latency_ms);
        if let Response::Answer(answer) = &mut response {
            if answer.source == Source::Llm {
                let mut state = self.lock();
                state.count(job.choice.provider, answer.usage.cost_usd, latency_ms);
                answer.totals = Some(state.totals.values().cloned().collect());
                let current = job.epoch == state.epoch;
                let guide = steps
                    .as_deref()
                    .and_then(|steps| from_llm(&job.question, steps, &job.context))
                    .filter(|_| current && job.ask_seq > state.installed_seq);
                if let Some(guide) = guide {
                    answer.guide = Some(state.install(guide, job.ask_seq, &job.context));
                }
                if current {
                    let remembered = match (&answer.guide, &state.guide) {
                        (Some(_), Some(active)) => {
                            format!("{}\n{}", answer.text, active.memory_text())
                        }
                        _ => answer.text.clone(),
                    };
                    state.memory.insert(
                        job.ask_seq,
                        Turn {
                            question: remembered_question(&job.question, &job.context),
                            answer: remembered,
                        },
                    );
                }
                answer.memory = Some(state.memory_info());
            }
        }
        response
    }

    /// Every provider with its key state, for the Settings panel.
    pub fn provider_status(&self) -> Vec<ProviderStatus> {
        provider_status(&self.keys)
    }

    /// "New chat": a new epoch, no memory, no guide.
    pub fn reset(&self) {
        let mut state = self.lock();
        state.epoch += 1;
        state.memory.clear();
        state.drop_guide();
    }

    /// A progress snapshot for guide `guide`: checks the current step.
    pub fn progress(&self, id: u64, guide: &str, context: &ContextSnapshot) -> GuideStep {
        let mut state = self.lock();
        let Some(active) = state.guide_named(guide) else {
            return stale(id, guide);
        };
        let done = active.progress(context);
        let reply = step_reply(id, active, done, false);
        if done {
            state.guide = None;
        }
        reply
    }

    /// Back or Next to step `step` of guide `guide`. Step `total + 1` is
    /// Next on the last step (the panel's Done): the guide ends as done,
    /// not cancelled. A step further past the end clamps to the last step.
    pub fn goto(&self, id: u64, guide: &str, step: u32, context: &ContextSnapshot) -> GuideStep {
        let mut state = self.lock();
        let Some(active) = state.guide_named(guide) else {
            return stale(id, guide);
        };
        if u64::from(step) == u64::from(active.total()) + 1 {
            let reply = step_reply(id, active, true, false);
            state.guide = None;
            return reply;
        }
        active.goto(step, context);
        step_reply(id, active, false, false)
    }

    /// Stops guide `guide`.
    pub fn cancel(&self, id: u64, guide: &str) -> GuideStep {
        let mut state = self.lock();
        let Some(active) = state.guide_named(guide) else {
            return stale(id, guide);
        };
        let reply = step_reply(id, active, true, true);
        state.drop_guide();
        reply
    }
}

fn step_reply(id: u64, active: &ActiveGuide, done: bool, cancelled: bool) -> GuideStep {
    GuideStep {
        id,
        guide: active.id().to_string(),
        step: active.step(),
        total: active.total(),
        done,
        cancelled,
        stale: false,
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

/// The answer to a question the router did not answer when no key is set:
/// the nearest intents ("Did you mean"), then how to set the key.
fn no_key_response(
    id: u64,
    provider: ProviderId,
    suggestions: &[String],
    started: Instant,
) -> Response {
    let error = CoreError::MissingApiKey(provider);
    let mut response = error_response(Some(id), &error, elapsed_ms(started));
    if let (Response::Answer(answer), false) = (&mut response, suggestions.is_empty()) {
        answer.text = format!(
            "No shortcut answer for this. Did you mean: {}? Ask with that name. {}",
            suggestions.join(", "),
            answer.text
        );
    }
    response
}

/// The question a turn keeps: the asked text, or for a button ask with an
/// empty question a text that names the button, so no turn is blank and a
/// follow-up keeps its subject.
fn remembered_question(question: &str, context: &ContextSnapshot) -> String {
    if !question.trim().is_empty() {
        return question.to_string();
    }
    context
        .button
        .as_ref()
        .map(|b| b.describe())
        .unwrap_or_else(|| "About this".to_string())
}
