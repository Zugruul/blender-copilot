//! One addon session: the router, the active guide, and a pool of chat
//! sessions (one for each `(provider, access, model)`), each with its own
//! memory, compact summary and stats.
//!
//! - `reset` ("New chat") starts a new epoch and clears the active chat
//!   session. An LLM reply of an older epoch is still answered, but its turn
//!   is not stored. A Clear does the same for one chat session.
//! - Every ask gets an `ask_seq`. Turns are stored in `ask_seq` order.
//! - The usable gate: a follow-up ("and in Edit Mode?") with memory skips
//!   the router when the session can answer (an API key is set, or the CLI
//!   is found, signed in and on the subscription). Else the router answers,
//!   and an open question gets the "no key" reply, or its CLI form.
//! - A CLI session takes one turn at a time: asks wait in a FIFO queue (at
//!   most 4 wait). Its live context gets, before each turn, the stored
//!   turns it has not seen (the seen mark), or after a respawn the summary
//!   and every kept turn. A stopped turn is stored with its partial text and
//!   `[stopped]`, and the live context has seen it.
//! - Auto-compact: past the threshold the older turns become a summary of at
//!   most 400 tokens, made in a second short-lived context; the live
//!   context restarts with the summary and the kept turns as its replay.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::backend::claude_code::{model_alias, ClaudeCodeSession};
use crate::backend::cli::{cli_status, find_cli, CliEnv, CliStatus};
use crate::backend::codex::{CodexSession, PREFERRED_MODELS};
use crate::backend::stream::DeltaFilter;
use crate::backend::{
    redact_env, BackendId, ChatSession, CliKind, Cost, Limits, StreamEvent, Summarize, TurnInput,
    TurnResult,
};
use crate::context::ContextSnapshot;
use crate::error::CoreError;
use crate::guide::{from_llm, recipe, ActiveGuide, Guide};
use crate::llm::{
    cli_system_prompt, split_reply, KeySource, LlmAnswer, LlmChoice, LlmClient, StreamAnswer,
};
use crate::memory::{estimate_tokens, Conversation, Turn};
use crate::protocol::{
    elapsed_ms, error_response, llm_response, provider_status, router_response, BackendField,
    Dispatch, GuideInfo, GuideStep, LlmJob, MemoryInfo, ProviderStatus, ProviderTotal, Response,
    Source, Task,
};
use crate::provider::ProviderId;
use crate::router::Router;
use crate::voice::stt::SttOptions;
use crate::voice::{Voice, VoiceEnv};

/// Words that mark a follow-up when they start the question.
const FOLLOW_UP_WORDS: &[&str] = &["and", "but", "then", "also", "instead", "so"];

/// Two-word starts that mark a follow-up.
const FOLLOW_UP_STARTS: &[[&str; 2]] = &[["what", "about"], ["how", "about"]];

/// The most asks that wait behind the running turn of one CLI session.
pub const MAX_WAITING: usize = 4;

/// The most turns a chat session keeps (the token budget limits first).
const SESSION_MAX_TURNS: usize = 64;

/// The most estimated tokens of a compact summary.
pub const SUMMARY_MAX_TOKENS: usize = 400;

/// The system prompt of a compaction summary.
pub const SUMMARY_PROMPT: &str = "Summarize the earlier turns of this Blender tutoring chat for \
the tutor's memory, in at most 250 words of plain text: the learner's goal, what they did, the \
tools and shortcut keys taught, and open questions. No JSON, no greeting.";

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

/// `true` when a memory of `tokens` estimated tokens (summary included) is
/// at `pct` % of `budget` or more and holds more than `keep_recent` turns.
pub fn compaction_due(
    tokens: usize,
    budget: usize,
    pct: u32,
    turns: usize,
    keep_recent: usize,
) -> bool {
    turns > keep_recent && tokens * 100 >= budget * pct as usize
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock only means another thread panicked; every change of
    // the state is complete before the lock is released.
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

// -- Settings -----------------------------------------------------------------

/// Time limits in milliseconds that override the defaults (for tests and
/// diagnosis).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LimitsMs {
    /// Time to the first token.
    pub first_token: Option<u64>,
    /// Gap between deltas.
    pub gap: Option<u64>,
    /// Total for one turn.
    pub total: Option<u64>,
    /// Warm handshake.
    pub warm: Option<u64>,
    /// Compaction summary.
    pub summary: Option<u64>,
    /// Each CLI status call.
    pub status: Option<u64>,
    /// The least age of a cached CLI status before an ask that the status
    /// blocks checks the CLI again (default 30 s).
    pub cli_recheck: Option<u64>,
}

/// The session settings from the addon preferences.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SessionSettings {
    /// `auto`, `api` or `cli`.
    pub anthropic_access: String,
    /// `auto`, `api` or `cli`.
    pub openai_access: String,
    /// The Claude Code path; empty means the lookup.
    pub claude_path: String,
    /// The Codex path; empty means the lookup.
    pub codex_path: String,
    /// `haiku`, `sonnet` or `opus`.
    pub claude_model: String,
    /// A Codex model; empty means the `model/list` rule.
    pub codex_model: String,
    /// Warm sessions in the background (on start, after Clear and after a
    /// compaction).
    pub prewarm: bool,
    /// The context budget of each session, 2,000 to 32,000 tokens.
    pub budget: usize,
    /// Auto-compact at this share of the budget, 50 to 95 %.
    pub compact_pct: u32,
    /// Turns kept verbatim at a compaction, 1 to 8.
    pub keep_recent: usize,
    /// Close an idle session's process after this many minutes, 5 to 60.
    pub idle_close_min: u64,
    /// The most live processes, 1 to 4.
    pub max_live: usize,
    /// Limit overrides.
    pub limits_ms: LimitsMs,
}

impl Default for SessionSettings {
    fn default() -> Self {
        SessionSettings {
            anthropic_access: "auto".to_string(),
            openai_access: "auto".to_string(),
            claude_path: String::new(),
            codex_path: String::new(),
            claude_model: "haiku".to_string(),
            codex_model: String::new(),
            prewarm: true,
            budget: 6_000,
            compact_pct: 70,
            keep_recent: 3,
            idle_close_min: 15,
            max_live: 3,
            limits_ms: LimitsMs::default(),
        }
    }
}

impl SessionSettings {
    fn clamped(mut self) -> Self {
        for access in [&mut self.anthropic_access, &mut self.openai_access] {
            let value = access.trim().to_lowercase();
            *access = match value.as_str() {
                "api" | "cli" => value,
                _ => "auto".to_string(),
            };
        }
        self.budget = self.budget.clamp(2_000, 32_000);
        self.compact_pct = self.compact_pct.clamp(50, 95);
        self.keep_recent = self.keep_recent.clamp(1, 8);
        self.idle_close_min = self.idle_close_min.clamp(5, 60);
        self.max_live = self.max_live.clamp(1, 4);
        self
    }

    fn limits(&self) -> Limits {
        let ms = |v: Option<u64>, d: Duration| v.map(Duration::from_millis).unwrap_or(d);
        let d = Limits::default();
        let o = self.limits_ms;
        Limits {
            first_token: ms(o.first_token, d.first_token),
            gap: ms(o.gap, d.gap),
            total: ms(o.total, d.total),
            warm: ms(o.warm, d.warm),
            status: ms(o.status, d.status),
            summary: ms(o.summary, d.summary),
        }
    }

    fn cli_recheck(&self) -> Duration {
        Duration::from_millis(self.limits_ms.cli_recheck.unwrap_or(30_000))
    }

    fn access(&self, provider: ProviderId) -> &str {
        match provider {
            ProviderId::Anthropic => &self.anthropic_access,
            ProviderId::OpenAi => &self.openai_access,
            ProviderId::Xai => "api",
        }
    }

    fn path(&self, kind: CliKind) -> &str {
        match kind {
            CliKind::Claude => &self.claude_path,
            CliKind::Codex => &self.codex_path,
        }
    }
}

// -- Replies ------------------------------------------------------------------

/// How one provider's access setting resolves, for Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccessInfo {
    /// The provider.
    pub provider: ProviderId,
    /// The setting: `auto`, `api` or `cli`.
    pub setting: String,
    /// `api` or `cli`.
    pub resolved: &'static str,
    /// For example "Auto: Subscription (Claude Code)".
    pub label: String,
}

/// The reply to `session_open`, `warm` and `warm_cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionReply {
    /// The request id.
    pub id: u64,
    /// The session id.
    pub session: String,
    /// The name the drop-down shows.
    pub label: String,
    /// `cold`, `warming`, `ready`, `busy`, `compacting` or `dead`.
    pub state: &'static str,
    /// Why the session is dead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// `true` when `session_open` found a session for that key.
    pub existing: bool,
}

/// The backend of a session, for the panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackendInfo {
    /// The provider.
    pub provider: ProviderId,
    /// `api` or `cli`.
    pub access: &'static str,
}

/// One session in `session_list`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionInfo {
    /// The session id.
    pub session: String,
    /// The name the drop-down shows.
    pub label: String,
    /// The backend.
    pub backend: BackendInfo,
    /// The model.
    pub model: String,
    /// The state.
    pub state: &'static str,
    /// Why the session is dead.
    pub reason: Option<String>,
    /// Stored turns.
    pub turns: usize,
    /// The measured size of the live context, in tokens.
    pub context_tokens: u64,
    /// The context budget.
    pub budget: usize,
    /// Compactions so far.
    pub compacted: u32,
    /// Estimated tokens of the summary.
    pub summary_tokens: usize,
    /// The summed cost in USD (notional for a Claude subscription).
    pub cost_usd: f64,
    /// `billed`, `notional` or `included`.
    pub cost_kind: &'static str,
    /// LLM answers.
    pub answers: u64,
    /// The last time to first token.
    pub ttft_ms_last: Option<f64>,
    /// The median time to first token.
    pub ttft_ms_median: Option<f64>,
    /// A process runs.
    pub live: bool,
    /// Asks waiting.
    pub queued: usize,
    /// A note, for example a model fallback.
    pub note: Option<String>,
    /// The active session.
    pub active: bool,
}

/// Where an ask goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A session by id.
    Session(String),
    /// The session of a backend key; it opens when it does not exist.
    Llm {
        /// The provider and the model (a provider default when none came).
        choice: LlmChoice,
        /// `auto`, `api` or `cli`.
        access: String,
        /// The model the ask named, if any.
        explicit_model: Option<String>,
    },
    /// The active session, else the default API session.
    Active,
}

// -- CLI slots: one backend, one queue ---------------------------------------

/// Why a queued ask ended without a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Cancel {
    /// Stop, Clear or a session close: an answer with `stopped`.
    Stopped(String),
    /// The session cannot answer: an error answer.
    Dead(String),
}

#[derive(Debug, Default)]
struct Queue {
    running: Option<u64>,
    waiting: VecDeque<u64>,
    cancelled: HashMap<u64, Cancel>,
    warming: bool,
    restart: bool,
    dead: Option<String>,
    cancel_warm: bool,
}

#[derive(Debug, Default, Clone)]
struct SlotInfo {
    label: Option<String>,
    note: Option<String>,
    models: Vec<String>,
}

/// One CLI backend with its FIFO queue.
struct Slot {
    backend: Mutex<Box<dyn ChatSession>>,
    queue: Mutex<Queue>,
    cv: Condvar,
    stop: Arc<AtomicBool>,
    live: AtomicBool,
    summarizer: Mutex<Option<Box<dyn Summarize>>>,
    last_used: Mutex<Instant>,
    info: Mutex<SlotInfo>,
}

impl Slot {
    fn new(backend: Box<dyn ChatSession>) -> Slot {
        let stop = backend.stop_flag();
        Slot {
            backend: Mutex::new(backend),
            queue: Mutex::new(Queue::default()),
            cv: Condvar::new(),
            stop,
            live: AtomicBool::new(false),
            summarizer: Mutex::new(None),
            last_used: Mutex::new(Instant::now()),
            info: Mutex::new(SlotInfo::default()),
        }
    }

    /// Adds an ask at the end of the queue; how many asks (or a warm-up)
    /// are in front of it.
    fn enqueue(&self, id: u64) -> Result<usize, CoreError> {
        let mut q = lock(&self.queue);
        // A warm-up holds the session like a running turn: at most
        // MAX_WAITING asks wait behind it.
        let holder = q.running.is_some() || q.warming;
        let pending = q.waiting.len() + usize::from(holder);
        if pending > MAX_WAITING {
            return Err(CoreError::SessionBusy);
        }
        let ahead = pending;
        q.waiting.push_back(id);
        Ok(ahead)
    }

    /// Waits until the ask is at the front and nothing runs.
    fn wait_turn(&self, id: u64) -> Result<(), Cancel> {
        let mut q = lock(&self.queue);
        loop {
            if let Some(cancel) = q.cancelled.remove(&id) {
                q.waiting.retain(|x| *x != id);
                self.cv.notify_all();
                return Err(cancel);
            }
            if q.running.is_none() && !q.warming && q.waiting.front() == Some(&id) {
                q.waiting.pop_front();
                q.running = Some(id);
                self.stop.store(false, Ordering::SeqCst);
                return Ok(());
            }
            if !q.waiting.contains(&id) {
                return Err(Cancel::Stopped("stopped".to_string()));
            }
            q = self.cv.wait(q).unwrap_or_else(|p| p.into_inner());
        }
    }

    fn release(&self) {
        let mut q = lock(&self.queue);
        q.running = None;
        *lock(&self.last_used) = Instant::now();
        self.cv.notify_all();
    }

    /// Answers every waiting ask with `cancel`; a running turn gets Stop.
    fn cancel_all(&self, cancel: Cancel) {
        let mut q = lock(&self.queue);
        let waiting: Vec<u64> = q.waiting.iter().copied().collect();
        for id in waiting {
            q.cancelled.insert(id, cancel.clone());
        }
        if q.running.is_some() {
            self.stop.store(true, Ordering::SeqCst);
        }
        self.cv.notify_all();
    }

    fn mark_dead(&self, reason: &str) {
        lock(&self.queue).dead = Some(reason.to_string());
        self.cancel_all(Cancel::Dead(reason.to_string()));
    }

    fn stop_ask(&self, id: u64) -> bool {
        let mut q = lock(&self.queue);
        if q.running == Some(id) {
            self.stop.store(true, Ordering::SeqCst);
            return true;
        }
        if q.waiting.contains(&id) {
            q.cancelled
                .insert(id, Cancel::Stopped("stopped".to_string()));
            self.cv.notify_all();
            return true;
        }
        false
    }

    fn idle(&self) -> bool {
        let q = lock(&self.queue);
        q.running.is_none() && q.waiting.is_empty() && !q.warming
    }

    fn take_restart(&self) -> bool {
        std::mem::take(&mut lock(&self.queue).restart)
    }

    fn set_restart(&self) {
        let mut q = lock(&self.queue);
        q.restart = true;
        q.dead = None;
    }

    fn dead(&self) -> Option<String> {
        lock(&self.queue).dead.clone()
    }

    fn waiting(&self) -> usize {
        lock(&self.queue).waiting.len()
    }

    /// Keeps what the panel shows about the backend.
    fn note_backend(&self, backend: &dyn ChatSession) {
        self.live.store(backend.is_live(), Ordering::SeqCst);
        let mut info = lock(&self.info);
        info.label = Some(backend.label());
        info.note = backend.note();
        let models = backend.models();
        if !models.is_empty() {
            info.models = models;
        }
        drop(info);
        *lock(&self.summarizer) = Some(backend.summarizer());
    }

    /// Spawns and runs the handshake when no turn runs. Asks that come
    /// meanwhile wait in the queue.
    fn warm_now(&self) {
        {
            let mut q = lock(&self.queue);
            if q.running.is_some() || q.warming {
                return;
            }
            q.warming = true;
        }
        let mut backend = lock(&self.backend);
        if self.take_restart() {
            backend.restart();
        }
        let result = backend.warm();
        self.note_backend(backend.as_ref());
        let cancel = {
            let mut q = lock(&self.queue);
            q.warming = false;
            if let Err(CoreError::SessionDead(reason)) = &result {
                q.dead = Some(reason.clone());
                let waiting: Vec<u64> = q.waiting.iter().copied().collect();
                for id in waiting {
                    q.cancelled.insert(id, Cancel::Dead(reason.clone()));
                }
            }
            self.cv.notify_all();
            std::mem::take(&mut q.cancel_warm)
        };
        if cancel {
            backend.shutdown();
            self.live.store(false, Ordering::SeqCst);
        }
        *lock(&self.last_used) = Instant::now();
    }

    /// Ends the process when the session is idle and no turn holds it.
    fn close_process(&self) -> bool {
        if !self.idle() || !self.live.load(Ordering::SeqCst) {
            return false;
        }
        match self.backend.try_lock() {
            Ok(mut backend) => {
                backend.shutdown();
                self.live.store(false, Ordering::SeqCst);
                true
            }
            Err(_) => false,
        }
    }
}

/// Releases the running turn of a slot when dropped.
struct RunGuard<'a>(&'a Slot);

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        self.0.release();
    }
}

fn spawn_warm(slot: Arc<Slot>) {
    thread::spawn(move || slot.warm_now());
}

// -- Chat sessions ------------------------------------------------------------

struct Chat {
    id: String,
    backend: BackendId,
    model: String,
    label: String,
    memory: Conversation,
    summary: Option<String>,
    epoch: u64,
    compactions: u32,
    cost_usd: f64,
    cost_kind: &'static str,
    answers: u64,
    ttfts: Vec<f64>,
    seen_seq: u64,
    context_tokens: u64,
    baseline: Option<u64>,
    compacting: bool,
    slot: Option<Arc<Slot>>,
}

fn label_for(backend: BackendId, model: &str) -> String {
    match backend {
        BackendId::Api(p) => {
            let name = match p {
                ProviderId::Xai => "xAI",
                ProviderId::Anthropic => "Anthropic",
                ProviderId::OpenAi => "OpenAI",
            };
            format!("{name} API · {model}")
        }
        BackendId::Cli(kind) => format!("{} · {model}", kind.label()),
    }
}

impl Chat {
    fn new(id: String, backend: BackendId, model: String, budget: usize) -> Chat {
        Chat {
            id,
            label: label_for(backend, &model),
            backend,
            model,
            memory: Conversation::with_limits(SESSION_MAX_TURNS, budget),
            summary: None,
            epoch: 0,
            compactions: 0,
            cost_usd: 0.0,
            cost_kind: match backend {
                BackendId::Api(_) => "billed",
                BackendId::Cli(CliKind::Claude) => "notional",
                BackendId::Cli(CliKind::Codex) => "included",
            },
            answers: 0,
            ttfts: Vec::new(),
            seen_seq: 0,
            context_tokens: 0,
            baseline: None,
            compacting: false,
            slot: None,
        }
    }

    fn summary_tokens(&self) -> usize {
        self.summary.as_deref().map_or(0, estimate_tokens)
    }

    fn tokens(&self) -> usize {
        self.summary_tokens() + self.memory.tokens()
    }

    fn memory_info(&self) -> MemoryInfo {
        MemoryInfo {
            turns: self.memory.len(),
            tokens: self.tokens(),
            budget: self.memory.budget(),
            compacted: self.compactions,
            summary_tokens: self.summary_tokens(),
        }
    }

    /// The history of an API request: the summary as a first turn, then
    /// the kept turns.
    fn history(&self) -> Vec<Turn> {
        let mut out = Vec::new();
        if let Some(summary) = &self.summary {
            out.push(Turn {
                question: "What did we do so far?".to_string(),
                answer: summary.clone(),
            });
        }
        out.extend(self.memory.turns());
        out
    }

    /// The `History:` block for a turn asked at `before`: with `full`, the
    /// summary and every kept turn; else the turns after the seen mark.
    fn replay(&self, full: bool, before: u64) -> Option<String> {
        let turns: Vec<Turn> = self
            .memory
            .entries()
            .into_iter()
            .filter(|(seq, _)| *seq < before && (full || *seq > self.seen_seq))
            .map(|(_, turn)| turn)
            .collect();
        let summary = self.summary.as_deref().filter(|_| full);
        if turns.is_empty() && summary.is_none() {
            return None;
        }
        let mut out = String::from("History:\n");
        if let Some(summary) = summary {
            out.push_str(&format!("Memory: {summary}\n"));
        }
        for turn in turns {
            out.push_str(&format!(
                "User: {}\nCopilot: {}\n",
                turn.question, turn.answer
            ));
        }
        Some(out.trim_end().to_string())
    }

    fn median_ttft(&self) -> Option<f64> {
        let mut v = self.ttfts.clone();
        if v.is_empty() {
            return None;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        Some(v[v.len() / 2])
    }
}

// -- The session --------------------------------------------------------------

/// The mutable state of a session, under one lock.
#[derive(Default)]
struct State {
    epoch: u64,
    ask_seq: u64,
    /// The `ask_seq` of the active guide, or the highest `ask_seq`
    /// dispatched at the last cancel or reset. An LLM guide installs only
    /// with a higher `ask_seq`.
    installed_seq: u64,
    guide: Option<ActiveGuide>,
    guides_started: u64,
    /// LLM answers per provider and access in this core session; a reset
    /// keeps them.
    totals: BTreeMap<(ProviderId, &'static str), ProviderTotal>,
    chats: Vec<Chat>,
    active: Option<String>,
    next_chat: u64,
    settings: SessionSettings,
    /// The last status of each CLI, with the Settings path it was made for
    /// and when it was made.
    cli: BTreeMap<CliKind, (String, CliStatus, Instant)>,
}

impl State {
    /// Adds one LLM answer to the total of its provider and access.
    fn count(
        &mut self,
        provider: ProviderId,
        access: &'static str,
        cost_usd: Option<f64>,
        latency_ms: f64,
    ) {
        let total = self
            .totals
            .entry((provider, access))
            .or_insert(ProviderTotal {
                provider,
                access,
                answers: 0,
                cost_usd: 0.0,
                latency_ms: 0.0,
            });
        total.answers += 1;
        total.cost_usd += cost_usd.unwrap_or(0.0);
        total.latency_ms += latency_ms;
    }

    fn chat(&self, id: &str) -> Option<&Chat> {
        self.chats.iter().find(|c| c.id == id)
    }

    fn chat_mut(&mut self, id: &str) -> Option<&mut Chat> {
        self.chats.iter_mut().find(|c| c.id == id)
    }

    /// The chat session of a key, opened when it does not exist.
    fn find_or_open(&mut self, backend: BackendId, model: &str) -> (String, bool) {
        if let Some(chat) = self
            .chats
            .iter()
            .find(|c| c.backend == backend && c.model == model)
        {
            return (chat.id.clone(), true);
        }
        self.next_chat += 1;
        let id = format!("s{}", self.next_chat);
        let budget = self.settings.budget;
        self.chats
            .push(Chat::new(id.clone(), backend, model.to_string(), budget));
        (id, false)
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

    fn cli_cached(&self, kind: CliKind) -> Option<&CliStatus> {
        self.cli
            .get(&kind)
            .filter(|(path, _, _)| path == self.settings.path(kind))
            .map(|(_, status, _)| status)
    }

    /// `true` when the cached status of `kind` is missing, or blocks an ask
    /// and is old enough to check again.
    fn cli_needs_check(&self, kind: CliKind) -> bool {
        match self
            .cli
            .get(&kind)
            .filter(|(path, _, _)| path == self.settings.path(kind))
        {
            None => true,
            Some((_, status, at)) => {
                let blocks = !(status.found && status.signed_in && status.on_subscription);
                blocks && at.elapsed() >= self.settings.cli_recheck()
            }
        }
    }
}

/// What a finished turn adds to its answer and its session.
struct Extra {
    stopped: bool,
    ttft_ms: Option<f64>,
    access: &'static str,
    cost: Option<Cost>,
    context_tokens: u64,
    question_tokens: usize,
}

/// One addon session.
pub struct Session {
    router: Router,
    keys: KeySource,
    state: Mutex<State>,
    voice: Voice,
    cli_env: CliEnv,
    client: Option<Arc<LlmClient>>,
    /// The Stop flag of each API ask that streams.
    api_stops: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    /// The asks that wait for a CLI check ([`Task::Ask`]).
    checking: Mutex<HashMap<u64, PendingCheck>>,
}

/// An ask that waits for its CLI check: Stop sets `stop`; a reset or a
/// Clear of its session after dispatch ends it as "context cleared".
#[derive(Debug)]
struct PendingCheck {
    stop: Arc<AtomicBool>,
    epoch: u64,
    /// The session the ask goes to, with its epoch, when it existed.
    chat: Option<(String, u64)>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock();
        let chats: Vec<(&str, &str, usize)> = state
            .chats
            .iter()
            .map(|c| (c.id.as_str(), c.backend.access(), c.memory.len()))
            .collect();
        f.debug_struct("Session")
            .field("keys", &self.keys)
            .field("chats", &chats)
            .field("active", &state.active)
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
            cli_env: CliEnv::from_env(),
            client: None,
            api_stops: Mutex::new(HashMap::new()),
            checking: Mutex::new(HashMap::new()),
        }
    }

    /// The same session with the CLIs looked up in `env`.
    pub fn with_cli_env(mut self, env: CliEnv) -> Self {
        self.cli_env = env;
        self
    }

    /// The same session with an API client for compaction summaries of API
    /// sessions (without one they use the extractive summary).
    pub fn with_client(mut self, client: Arc<LlmClient>) -> Self {
        self.client = Some(client);
        self
    }

    /// The voice engine.
    pub fn voice(&self) -> &Voice {
        &self.voice
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    // -- Settings, CLI status and access --------------------------------------

    /// Stores the session settings at once (on the main loop, so the next
    /// request sees them). The CLI status calls run in
    /// [`Session::finish_configure`] on a worker thread.
    pub fn store_settings(&self, settings: SessionSettings) {
        let settings = settings.clamped();
        {
            let mut state = self.lock();
            let old = std::mem::replace(&mut state.settings, settings.clone());
            let changed = |kind: CliKind| {
                old.path(kind) != settings.path(kind) || old.limits_ms != settings.limits_ms
            };
            for chat in &mut state.chats {
                chat.memory.set_limits(SESSION_MAX_TURNS, settings.budget);
                if let BackendId::Cli(kind) = chat.backend {
                    if changed(kind) && chat.slot.as_ref().is_some_and(|s| s.idle()) {
                        chat.slot = None;
                    }
                }
            }
        }
    }

    /// Stores the settings, checks both CLIs, and returns how each access
    /// resolves (for a caller without a worker thread).
    pub fn configure(&self, settings: SessionSettings) -> Vec<AccessInfo> {
        self.store_settings(settings);
        for kind in CliKind::ALL {
            self.cli_status(kind, true);
        }
        self.access_info(true)
    }

    /// The worker part of configure: checks both CLIs (for every access,
    /// so Settings shows each CLI), writes a status line with the request
    /// id, then the configured line.
    fn finish_configure(&self, id: Option<u64>, emit: &mut dyn FnMut(Response)) {
        emit(self.status_reply(id, &SttOptions::default(), true));
        emit(Response::Configured {
            id,
            access: self.access_info(true),
        });
    }

    /// The status of a CLI, from the cache unless `force`.
    fn cli_status(&self, kind: CliKind, force: bool) -> CliStatus {
        let (setting, limit) = {
            let state = self.lock();
            if !force {
                if let Some(status) = state.cli_cached(kind) {
                    return status.clone();
                }
            }
            (
                state.settings.path(kind).to_string(),
                state.settings.limits().status,
            )
        };
        let path = find_cli(kind, &setting, &self.cli_env);
        let status = cli_status(kind, path.as_deref(), limit);
        self.lock()
            .cli
            .insert(kind, (setting, status.clone(), Instant::now()));
        status
    }

    /// The backend of an access setting for `provider`. Without `refresh`
    /// it runs no status call: Auto with no cached status is the API.
    fn resolve(&self, provider: ProviderId, access: &str, refresh: bool) -> BackendId {
        let Some(kind) = CliKind::for_provider(provider) else {
            return BackendId::Api(provider);
        };
        match access {
            "cli" => BackendId::Cli(kind),
            "auto" => {
                if self.keys.has_key(provider) {
                    return BackendId::Api(provider);
                }
                let status = if refresh {
                    Some(self.cli_status(kind, false))
                } else {
                    self.lock().cli_cached(kind).cloned()
                };
                if status.is_some_and(|s| s.signed_in && s.on_subscription) {
                    BackendId::Cli(kind)
                } else {
                    BackendId::Api(provider)
                }
            }
            _ => BackendId::Api(provider),
        }
    }

    fn access_info(&self, refresh: bool) -> Vec<AccessInfo> {
        let settings = self.lock().settings.clone();
        ProviderId::ALL
            .into_iter()
            .map(|provider| {
                let setting = settings.access(provider).to_string();
                let backend = self.resolve(provider, &setting, refresh);
                let what = match backend {
                    BackendId::Api(_) => "API key".to_string(),
                    BackendId::Cli(kind) => format!("Subscription ({})", kind.label()),
                };
                let label = if setting == "auto" {
                    format!("Auto: {what}")
                } else {
                    what
                };
                AccessInfo {
                    provider,
                    setting,
                    resolved: backend.access(),
                    label,
                }
            })
            .collect()
    }

    /// Whether a warm-up may start: the session is usable, or its CLI has
    /// no status yet (the configure task still runs). The backend's own
    /// start checks (init line, account/read) stay positive either way.
    fn may_warm(&self, state: &State, chat: &Chat) -> bool {
        match chat.backend {
            BackendId::Cli(kind) if state.cli_cached(kind).is_none() => {
                chat.slot.as_ref().and_then(|s| s.dead()).is_none()
            }
            _ => self.usable(state, chat).is_ok(),
        }
    }

    /// Whether a session can answer an open question.
    fn usable(&self, state: &State, chat: &Chat) -> Result<(), CoreError> {
        match chat.backend {
            BackendId::Api(p) => {
                if self.keys.has_key(p) {
                    Ok(())
                } else {
                    Err(CoreError::MissingApiKey(p))
                }
            }
            BackendId::Cli(kind) => {
                let Some(status) = state.cli_cached(kind) else {
                    return Err(CoreError::CliMissing(kind));
                };
                if !status.found {
                    return Err(CoreError::CliMissing(kind));
                }
                if !status.signed_in {
                    return Err(CoreError::CliSignedOut(kind));
                }
                if !status.on_subscription {
                    return Err(CoreError::SessionDead(format!(
                        "{kind} is not on the subscription"
                    )));
                }
                match chat.slot.as_ref().and_then(|s| s.dead()) {
                    Some(reason) => Err(CoreError::SessionDead(reason)),
                    None => Ok(()),
                }
            }
        }
    }

    /// The model key of a session for `backend`.
    fn chat_model(&self, backend: BackendId, choice: &LlmChoice, explicit: Option<&str>) -> String {
        let settings = self.lock().settings.clone();
        match backend {
            BackendId::Api(_) => choice.model.clone(),
            BackendId::Cli(CliKind::Claude) => model_alias(
                explicit
                    .filter(|m| !m.trim().is_empty())
                    .unwrap_or(&settings.claude_model),
            ),
            BackendId::Cli(CliKind::Codex) => explicit
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_string)
                .or_else(|| Some(settings.codex_model.trim().to_string()).filter(|m| !m.is_empty()))
                .unwrap_or_else(|| PREFERRED_MODELS[0].to_string()),
        }
    }

    fn new_backend(&self, state: &State, kind: CliKind, model: &str) -> Box<dyn ChatSession> {
        let path = state
            .cli_cached(kind)
            .and_then(|s| s.path.clone())
            .map(std::path::PathBuf::from)
            .or_else(|| find_cli(kind, state.settings.path(kind), &self.cli_env))
            .unwrap_or_else(|| kind.as_str().into());
        let limits = state.settings.limits();
        let system = cli_system_prompt();
        match kind {
            CliKind::Claude => Box::new(ClaudeCodeSession::new(path, model, &system, limits)),
            CliKind::Codex => Box::new(CodexSession::new(path, model, &system, limits)),
        }
    }

    fn slot_for(&self, state: &mut State, chat_id: &str) -> Option<Arc<Slot>> {
        let (kind, model, existing) = {
            let chat = state.chat(chat_id)?;
            let BackendId::Cli(kind) = chat.backend else {
                return None;
            };
            (kind, chat.model.clone(), chat.slot.clone())
        };
        if let Some(slot) = existing {
            return Some(slot);
        }
        let slot = Arc::new(Slot::new(self.new_backend(state, kind, &model)));
        state.chat_mut(chat_id)?.slot = Some(Arc::clone(&slot));
        Some(slot)
    }

    /// The backend and model of a target, and the session id when it
    /// exists. With `refresh` it runs CLI status calls when the cache is
    /// empty (so it never holds the state lock); without, it runs none.
    fn resolve_target(
        &self,
        target: Target,
        refresh: bool,
    ) -> Result<(BackendId, String, Option<String>), CoreError> {
        let target = match target {
            Target::Active => match self.lock().active.clone() {
                Some(id) => Target::Session(id),
                None => Target::Llm {
                    choice: LlmChoice::new(None, None)?,
                    access: "api".to_string(),
                    explicit_model: None,
                },
            },
            other => other,
        };
        match target {
            Target::Session(id) => {
                let state = self.lock();
                let chat = state
                    .chat(&id)
                    .ok_or_else(|| CoreError::BadRequest(format!("unknown session {id}")))?;
                Ok((chat.backend, chat.model.clone(), Some(id)))
            }
            Target::Llm {
                choice,
                access,
                explicit_model,
            } => {
                let backend = self.resolve(choice.provider, access.trim(), refresh);
                let model = self.chat_model(backend, &choice, explicit_model.as_deref());
                Ok((backend, model, None))
            }
            Target::Active => Err(CoreError::BadRequest("no session".to_string())),
        }
    }

    // -- Asks -----------------------------------------------------------------

    /// Handles an ask: a router answer at once (with a guide for a recipe
    /// intent), or an LLM job (a CLI job is queued in its session here).
    ///
    /// The main loop runs no CLI status call: when the ask needs a CLI
    /// status that is missing, or one that blocks the ask and is older than
    /// the recheck interval, the ask comes back as [`Task::Ask`]. The task
    /// checks the CLI again on a worker thread, then runs the ask.
    pub fn ask(
        &self,
        id: u64,
        question: String,
        context: ContextSnapshot,
        target: Target,
        started: Instant,
    ) -> Dispatch {
        self.ask_inner(id, question, context, target, started, None)
    }

    /// The CLI an ask's access depends on: its CLI backend, or the CLI that
    /// Auto would pick when there is no key.
    fn cli_of(&self, backend: BackendId, auto: bool) -> Option<CliKind> {
        match backend {
            BackendId::Cli(kind) => Some(kind),
            BackendId::Api(p) if auto && !self.keys.has_key(p) => CliKind::for_provider(p),
            BackendId::Api(_) => None,
        }
    }

    fn ask_inner(
        &self,
        id: u64,
        question: String,
        context: ContextSnapshot,
        target: Target,
        started: Instant,
        checked: Option<CliKind>,
    ) -> Dispatch {
        let auto = matches!(&target, Target::Llm { access, .. } if access.trim() == "auto");
        let (backend, model, existing) =
            match self.resolve_target(target.clone(), checked.is_some()) {
                Ok(found) => found,
                Err(error) => {
                    return Dispatch::Reply(error_response(Some(id), &error, elapsed_ms(started)))
                }
            };
        if checked.is_none() {
            if let Some(kind) = self.cli_of(backend, auto) {
                let state = self.lock();
                let chat = existing
                    .as_deref()
                    .and_then(|id| state.chat(id))
                    .or_else(|| {
                        state
                            .chats
                            .iter()
                            .find(|c| c.backend == backend && c.model == model)
                    });
                // The router still answers at once: only an ask that goes to
                // the LLM waits for the check.
                let routed = self.router.route(&question, &context).is_some()
                    && !(is_follow_up(&question) && chat.is_some_and(|c| !c.memory.is_empty()));
                if !routed && state.cli_needs_check(kind) {
                    let pending = PendingCheck {
                        stop: Arc::new(AtomicBool::new(false)),
                        epoch: state.epoch,
                        chat: chat.map(|c| (c.id.clone(), c.epoch)),
                    };
                    drop(state);
                    lock(&self.checking).insert(id, pending);
                    return Dispatch::Task(Task::Ask {
                        id,
                        question,
                        context: Box::new(context),
                        target,
                        started,
                        kind,
                    });
                }
            }
        }
        let mut state = self.lock();
        state.ask_seq += 1;
        let seq = state.ask_seq;
        let chat_id = match existing {
            Some(id) => id,
            None => state.find_or_open(backend, &model).0,
        };
        state.active = Some(chat_id.clone());
        let Some(chat) = state.chat(&chat_id) else {
            let error = CoreError::BadRequest("the session was closed".to_string());
            return Dispatch::Reply(error_response(Some(id), &error, elapsed_ms(started)));
        };
        let usable = self.usable(&state, chat);
        let follow_up = !chat.memory.is_empty() && is_follow_up(&question) && usable.is_ok();
        if !follow_up {
            if let Some(hit) = self.router.route(&question, &context) {
                let guide = recipe(hit.intent_id).map(|g| state.install(g, seq, &context));
                let remembered = match &state.guide {
                    Some(active) if guide.is_some() => active.memory_text(),
                    _ => hit.text.clone(),
                };
                let mut response =
                    router_response(id, hit.intent_id, hit.text, hit.highlight, started);
                if let Some(chat) = state.chat_mut(&chat_id) {
                    chat.memory.insert(
                        seq,
                        Turn {
                            question: remembered_question(&question, &context),
                            answer: remembered,
                        },
                    );
                    if let Response::Answer(answer) = &mut response {
                        answer.memory = Some(chat.memory_info());
                        answer.guide = guide;
                        answer.session = Some(chat_id.clone());
                    }
                }
                return Dispatch::Reply(response);
            }
        }
        if let Err(error) = usable {
            let suggestions = self.router.suggest(&question);
            let mut response = match error {
                CoreError::MissingApiKey(provider) => {
                    no_key_response(id, provider, &suggestions, started)
                }
                other => no_key_response_for(id, &other, &suggestions, started),
            };
            if let Response::Answer(answer) = &mut response {
                answer.session = Some(chat_id);
            }
            return Dispatch::Reply(response);
        }
        let cli = matches!(backend, BackendId::Cli(_));
        let mut position = 0;
        if cli {
            let Some(slot) = self.slot_for(&mut state, &chat_id) else {
                let error = CoreError::BadRequest("the session was closed".to_string());
                return Dispatch::Reply(error_response(Some(id), &error, elapsed_ms(started)));
            };
            match slot.enqueue(id) {
                Ok(ahead) => position = ahead,
                Err(error) => {
                    return Dispatch::Reply(error_response(Some(id), &error, elapsed_ms(started)))
                }
            }
        }
        let Some(chat) = state.chat(&chat_id) else {
            let error = CoreError::BadRequest("the session was closed".to_string());
            return Dispatch::Reply(error_response(Some(id), &error, elapsed_ms(started)));
        };
        if !cli {
            // Stop finds the ask from now on, also before its worker starts.
            lock(&self.api_stops).insert(id, Arc::new(AtomicBool::new(false)));
        }
        Dispatch::Llm(LlmJob {
            id,
            question,
            context,
            history: chat.history(),
            epoch: state.epoch,
            ask_seq: seq,
            choice: LlmChoice {
                provider: backend.provider(),
                model,
            },
            chat: chat_id.clone(),
            chat_epoch: chat.epoch,
            cli,
            position,
        })
    }

    /// Runs an LLM job on a worker thread: a CLI job through its session
    /// queue, an API job with `client`. Writes every line with `emit`.
    pub fn run_llm(&self, job: LlmJob, client: &LlmClient, emit: &mut dyn FnMut(Response)) {
        if job.cli {
            self.run_cli(job, emit);
            return;
        }
        let started = Instant::now();
        let chat = job.chat.clone();
        let stop = Arc::clone(
            lock(&self.api_stops)
                .entry(job.id)
                .or_insert_with(|| Arc::new(AtomicBool::new(false))),
        );
        // The provider's streaming mode: the text shows (and is spoken) as it
        // comes; the highlight line is held back as for a CLI answer.
        let mut filter = DeltaFilter::default();
        let id = job.id;
        let result = client.ask_stream(
            &job.choice,
            &job.question,
            &job.context,
            &job.history,
            &mut |piece| {
                let shown = filter.push(piece);
                if !shown.is_empty() {
                    emit(Response::AnswerDelta {
                        id,
                        session: chat.clone(),
                        text: shown,
                    });
                }
            },
            &stop,
        );
        lock(&self.api_stops).remove(&job.id);
        if result.is_ok() {
            let tail = filter.finish();
            if !tail.is_empty() {
                emit(Response::AnswerDelta {
                    id,
                    session: chat.clone(),
                    text: tail,
                });
            }
        }
        emit(self.finish_api(job, result, elapsed_ms(started)));
        self.compact_if_due(&chat);
    }

    /// Runs a CLI job: waits for its turn in the session queue, sends the
    /// question with the replay of the seen mark, streams `answer_delta`
    /// lines, then the answer. A compaction may follow on this thread.
    pub fn run_cli(&self, job: LlmJob, emit: &mut dyn FnMut(Response)) {
        let started = Instant::now();
        let slot = {
            let state = self.lock();
            state.chat(&job.chat).and_then(|c| c.slot.clone())
        };
        let Some(slot) = slot else {
            emit(cancelled_response(
                &job,
                Cancel::Stopped("session closed".to_string()),
            ));
            return;
        };
        if job.position > 0 {
            emit(Response::Queued {
                id: job.id,
                session: job.chat.clone(),
                position: job.position,
            });
        }
        if let Err(cancel) = slot.wait_turn(job.id) {
            emit(cancelled_response(&job, cancel));
            return;
        }
        let guard = RunGuard(&slot);
        let mut backend = lock(&slot.backend);
        if slot.take_restart() {
            backend.restart();
        }
        if !backend.is_live() {
            self.enforce_pool_limit(&job.chat);
        }
        if let Err(error) = backend.warm() {
            slot.note_backend(backend.as_ref());
            drop(backend);
            match &error {
                CoreError::SessionDead(reason) => slot.mark_dead(reason),
                CoreError::TurnTimeout(_) => slot.set_restart(),
                _ => {}
            }
            emit(self.error_for(&job, &error, elapsed_ms(started)));
            drop(guard);
            return;
        }
        let question_block = format!(
            "Context: {}\nQuestion: {}",
            job.context.scene_summary(),
            remembered_question(&job.question, &job.context)
        );
        let replay = {
            let state = self.lock();
            state
                .chat(&job.chat)
                .and_then(|c| c.replay(backend.context_is_new(), job.ask_seq))
        };
        let input = TurnInput {
            replay,
            question_block: question_block.clone(),
        };
        let mut filter = DeltaFilter::default();
        let session = job.chat.clone();
        let id = job.id;
        let result = backend.send(&input, &mut |event| match event {
            StreamEvent::TextDelta(text) => {
                let shown = filter.push(&text);
                if !shown.is_empty() {
                    emit(Response::AnswerDelta {
                        id,
                        session: session.clone(),
                        text: shown,
                    });
                }
            }
        });
        if result.is_ok() {
            let tail = filter.finish();
            if !tail.is_empty() {
                emit(Response::AnswerDelta {
                    id,
                    session: session.clone(),
                    text: tail,
                });
            }
        }
        let model = backend.model().to_string();
        slot.note_backend(backend.as_ref());
        drop(backend);
        let latency = elapsed_ms(started);
        if matches!(result, Err(CoreError::TurnTimeout(_))) {
            // The live context may hold the timed-out turn: the next ask
            // starts a new context with the replay.
            slot.set_restart();
        }
        let response = match result {
            Ok(turn) => self.finish_cli(
                &job,
                turn,
                &model,
                estimate_tokens(&question_block),
                latency,
            ),
            Err(error) => {
                if let CoreError::SessionDead(reason) = &error {
                    slot.mark_dead(reason);
                }
                self.error_for(&job, &error, latency)
            }
        };
        emit(response);
        drop(guard);
        self.compact_if_due(&job.chat);
    }

    fn error_for(&self, job: &LlmJob, error: &CoreError, latency_ms: f64) -> Response {
        let mut response = error_response(Some(job.id), error, latency_ms);
        if let Response::Answer(answer) = &mut response {
            answer.session = Some(job.chat.clone());
        }
        response
    }

    fn finish_cli(
        &self,
        job: &LlmJob,
        turn: TurnResult,
        model: &str,
        question_tokens: usize,
        latency_ms: f64,
    ) -> Response {
        let (text, highlight, steps) = split_reply(&turn.text);
        let answer = LlmAnswer {
            text,
            highlight,
            provider: job.choice.provider,
            model: model.to_string(),
            tokens: turn.tokens,
            cost_usd: Some(turn.cost.usd()),
            steps,
        };
        self.finish_common(
            job,
            Ok(answer),
            latency_ms,
            Extra {
                stopped: turn.stopped,
                ttft_ms: turn.ttft_ms,
                access: "cli",
                cost: Some(turn.cost),
                context_tokens: turn.context_tokens,
                question_tokens,
            },
        )
    }

    /// Builds the answer line of a finished API job.
    ///
    /// The turn is stored only when no reset or Clear came in between. A
    /// guide in the reply installs only when, in addition, no newer guide,
    /// cancel or reset came after the ask; else the text is shown without
    /// the guide.
    pub fn finish_llm(
        &self,
        job: LlmJob,
        result: Result<LlmAnswer, CoreError>,
        latency_ms: f64,
    ) -> Response {
        let cost = result
            .as_ref()
            .ok()
            .and_then(|a| a.cost_usd)
            .map(Cost::Billed);
        self.finish_common(
            &job,
            result,
            latency_ms,
            Extra {
                stopped: false,
                ttft_ms: Some(latency_ms),
                access: "api",
                cost,
                context_tokens: 0,
                question_tokens: 0,
            },
        )
    }

    /// The answer line of a streamed API job (see [`Session::finish_llm`]).
    fn finish_api(
        &self,
        job: LlmJob,
        result: Result<StreamAnswer, CoreError>,
        latency_ms: f64,
    ) -> Response {
        let (stopped, ttft_ms) = match &result {
            Ok(s) => (s.stopped, s.ttft_ms),
            Err(_) => (false, None),
        };
        let result = result.map(|s| s.answer);
        let cost = result
            .as_ref()
            .ok()
            .and_then(|a| a.cost_usd)
            .map(Cost::Billed);
        self.finish_common(
            &job,
            result,
            latency_ms,
            Extra {
                stopped,
                ttft_ms: ttft_ms.or(Some(latency_ms)),
                access: "api",
                cost,
                context_tokens: 0,
                question_tokens: 0,
            },
        )
    }

    fn finish_common(
        &self,
        job: &LlmJob,
        result: Result<LlmAnswer, CoreError>,
        latency_ms: f64,
        extra: Extra,
    ) -> Response {
        let steps = result.as_ref().ok().and_then(|a| a.steps.clone());
        let mut response = llm_response(job.id, result, latency_ms);
        let Response::Answer(answer) = &mut response else {
            return response;
        };
        answer.session = Some(job.chat.clone());
        let mut state = self.lock();
        if answer.source == Source::Llm {
            let billed = match extra.cost {
                Some(Cost::Billed(c)) => Some(c),
                Some(_) => Some(0.0),
                None => answer.usage.cost_usd,
            };
            state.count(job.choice.provider, extra.access, billed, latency_ms);
            answer.totals = Some(state.totals.values().cloned().collect());
            answer.usage.ttft_ms = extra.ttft_ms;
            answer.usage.access = Some(extra.access);
            answer.usage.cost_kind = extra.cost.map(Cost::kind);
            if extra.stopped {
                answer.stopped = true;
                answer.reason = Some("stopped".to_string());
            }
            let current = job.epoch == state.epoch
                && state
                    .chat(&job.chat)
                    .is_some_and(|c| c.epoch == job.chat_epoch);
            let guide = steps
                .as_deref()
                .filter(|_| !extra.stopped)
                .and_then(|steps| from_llm(&job.question, steps, &job.context))
                .filter(|_| current && job.ask_seq > state.installed_seq);
            if let Some(guide) = guide {
                answer.guide = Some(state.install(guide, job.ask_seq, &job.context));
            }
            let guide_text = state.guide.as_ref().map(ActiveGuide::memory_text);
            if let Some(chat) = state.chat_mut(&job.chat) {
                chat.answers += 1;
                chat.cost_usd += extra.cost.map_or(0.0, Cost::usd);
                if let Some(ttft) = extra.ttft_ms {
                    chat.ttfts.push(ttft);
                    let extra_items = chat.ttfts.len().saturating_sub(50);
                    chat.ttfts.drain(..extra_items);
                }
                if extra.context_tokens > 0 {
                    chat.context_tokens = extra.context_tokens;
                    if chat.baseline.is_none() {
                        chat.baseline = Some(
                            extra
                                .context_tokens
                                .saturating_sub(extra.question_tokens as u64),
                        );
                    }
                }
                if current {
                    let mut remembered = match (&answer.guide, &guide_text) {
                        (Some(_), Some(text)) => format!("{}\n{}", answer.text, text),
                        _ => answer.text.clone(),
                    };
                    if extra.stopped {
                        remembered = format!("{} [stopped]", remembered.trim_end())
                            .trim_start()
                            .to_string();
                    }
                    chat.memory.insert(
                        job.ask_seq,
                        Turn {
                            question: remembered_question(&job.question, &job.context),
                            answer: remembered,
                        },
                    );
                    if extra.access == "cli" {
                        chat.seen_seq = chat.seen_seq.max(job.ask_seq);
                    }
                }
            }
        }
        if let Some(chat) = state.chat(&job.chat) {
            answer.memory = Some(chat.memory_info());
        }
        response
    }

    /// Closes the longest-idle live processes until fewer than "Live
    /// sessions at most" run, never the session `except`.
    fn enforce_pool_limit(&self, except: &str) {
        let (max_live, mut others): (usize, Vec<(Instant, Arc<Slot>)>) = {
            let state = self.lock();
            let others = state
                .chats
                .iter()
                .filter(|c| c.id != except)
                .filter_map(|c| c.slot.clone())
                .filter(|s| s.live.load(Ordering::SeqCst))
                .map(|s| {
                    let used = *lock(&s.last_used);
                    (used, s)
                })
                .collect();
            (state.settings.max_live, others)
        };
        others.sort_by_key(|(used, _)| *used);
        let mut live = others.len();
        for (_, slot) in others {
            if live < max_live {
                break;
            }
            if slot.close_process() {
                live -= 1;
            }
        }
    }

    /// Closes the process of each session idle for `max_idle` or more,
    /// never one with a running turn or a queue. The memory stays. Returns
    /// how many processes it closed.
    pub fn close_idle(&self, max_idle: Duration) -> usize {
        let slots: Vec<Arc<Slot>> = self
            .lock()
            .chats
            .iter()
            .filter_map(|c| c.slot.clone())
            .collect();
        slots
            .into_iter()
            .filter(|s| lock(&s.last_used).elapsed() >= max_idle)
            .filter(|s| s.close_process())
            .count()
    }

    /// [`Session::close_idle`] with the "Close an idle session after"
    /// setting.
    pub fn close_idle_by_setting(&self) -> usize {
        let minutes = self.lock().settings.idle_close_min;
        self.close_idle(Duration::from_secs(minutes * 60))
    }

    /// Stop for an ask: interrupts its running turn or removes it from its
    /// queue. `false` when no CLI session has it.
    pub fn stop(&self, ask: u64) -> bool {
        if let Some(pending) = lock(&self.checking).get(&ask) {
            pending.stop.store(true, Ordering::SeqCst);
            return true;
        }
        if let Some(flag) = lock(&self.api_stops).get(&ask) {
            flag.store(true, Ordering::SeqCst);
            return true;
        }
        let slots: Vec<Arc<Slot>> = self
            .lock()
            .chats
            .iter()
            .filter_map(|c| c.slot.clone())
            .collect();
        slots.iter().any(|s| s.stop_ask(ask))
    }

    // -- Compaction -------------------------------------------------------------

    /// Compacts the memory of a session when it is due. Runs the summary in
    /// a second context (at most the summary limit), else the extractive
    /// summary; then the live context restarts with the summary.
    pub fn compact_if_due(&self, chat_id: &str) {
        enum Source {
            Cli(Option<Arc<Slot>>),
            Api(ProviderId, String),
        }
        let plan = {
            let mut state = self.lock();
            let settings = state.settings.clone();
            let guide_text = state.guide.as_ref().map(ActiveGuide::memory_text);
            let Some(chat) = state.chat_mut(chat_id) else {
                return;
            };
            let turns = chat.memory.len();
            let keep = settings.keep_recent;
            let measured = matches!(chat.backend, BackendId::Cli(_))
                && turns > keep
                && chat
                    .baseline
                    .is_some_and(|b| chat.context_tokens >= settings.budget as u64 + b);
            let due = compaction_due(
                chat.tokens(),
                settings.budget,
                settings.compact_pct,
                turns,
                keep,
            ) || measured;
            if chat.compacting || !due {
                return;
            }
            let entries = chat.memory.entries();
            let (old, kept) = entries.split_at(turns - keep);
            let cut_seq = kept.first().map_or(u64::MAX, |(seq, _)| *seq);
            let old: Vec<Turn> = old.iter().map(|(_, t)| t.clone()).collect();
            let transcript = redact_env(&transcript(chat.summary.as_deref(), &old));
            let fallback = redact_env(&extractive_summary(chat.summary.as_deref(), &old));
            chat.compacting = true;
            let source = match chat.backend {
                BackendId::Cli(_) => Source::Cli(chat.slot.clone()),
                BackendId::Api(p) => Source::Api(p, chat.model.clone()),
            };
            (
                chat.epoch,
                cut_seq,
                transcript,
                fallback,
                source,
                guide_text,
                settings.prewarm,
            )
        };
        let (epoch, cut_seq, transcript, fallback, source, guide_text, prewarm) = plan;
        let summary = match &source {
            Source::Cli(Some(slot)) => {
                let summarizer = lock(&slot.summarizer).take();
                let result = summarizer
                    .as_ref()
                    .map(|s| s.summarize(SUMMARY_PROMPT, &transcript));
                if let Some(s) = summarizer {
                    *lock(&slot.summarizer) = Some(s);
                }
                result
            }
            Source::Cli(None) => None,
            Source::Api(provider, model) => self
                .client
                .as_ref()
                .map(|c| c.complete_text(*provider, model, SUMMARY_PROMPT, &transcript)),
        };
        let text = summary
            .and_then(Result::ok)
            .map(|t| redact_env(t.trim()))
            .filter(|t| !t.is_empty())
            .unwrap_or(fallback);
        let mut text = cut_tokens(&text, SUMMARY_MAX_TOKENS);
        if let Some(guide) = guide_text {
            text = format!("{text}\n{guide}");
        }
        let mut state = self.lock();
        let Some(chat) = state.chat_mut(chat_id) else {
            return;
        };
        chat.compacting = false;
        if chat.epoch != epoch {
            return;
        }
        chat.summary = Some(text);
        chat.memory.drop_before(cut_seq);
        chat.compactions += 1;
        chat.baseline = None;
        chat.seen_seq = 0;
        if let Some(slot) = chat.slot.clone() {
            slot.set_restart();
            if prewarm {
                spawn_warm(slot);
            }
        }
    }

    // -- Session requests -------------------------------------------------------

    fn reply_for(&self, state: &State, request: u64, chat: &Chat, existing: bool) -> SessionReply {
        let (status, reason) = self.chat_state(state, chat);
        SessionReply {
            id: request,
            session: chat.id.clone(),
            label: chat_label(chat),
            state: status,
            reason,
            existing,
        }
    }

    fn chat_state(&self, state: &State, chat: &Chat) -> (&'static str, Option<String>) {
        if let Err(error) = self.usable(state, chat) {
            let reason = match error {
                CoreError::MissingApiKey(p) => format!("no key ({})", p.env_var()),
                CoreError::CliMissing(kind) => format!("{kind} was not found"),
                CoreError::CliSignedOut(kind) => format!("{kind} is not signed in"),
                CoreError::SessionDead(reason) => reason,
                other => other.to_string(),
            };
            return ("dead", Some(reason));
        }
        if chat.compacting {
            return ("compacting", None);
        }
        let Some(slot) = &chat.slot else {
            return match chat.backend {
                BackendId::Api(_) => ("ready", None),
                BackendId::Cli(_) => ("cold", None),
            };
        };
        {
            let q = lock(&slot.queue);
            if q.warming {
                return ("warming", None);
            }
            if q.running.is_some() {
                return ("busy", None);
            }
        }
        match slot.backend.try_lock() {
            Ok(backend) => (backend.state().as_str(), None),
            Err(_) => ("busy", None),
        }
    }

    /// `session_open`: the session of a backend key, opened when it does
    /// not exist; it becomes the active session.
    pub fn open(
        &self,
        request: u64,
        field: &BackendField,
        model: Option<&str>,
        warm: bool,
    ) -> Result<SessionReply, CoreError> {
        let choice = LlmChoice::new(Some(&field.provider), model)?;
        let access = field.access.clone().unwrap_or_else(|| "auto".to_string());
        let backend = self.resolve(choice.provider, access.trim(), false);
        let model = self.chat_model(backend, &choice, model);
        let mut state = self.lock();
        let (chat_id, existing) = state.find_or_open(backend, &model);
        state.active = Some(chat_id.clone());
        if warm {
            let usable = state
                .chat(&chat_id)
                .is_some_and(|c| self.may_warm(&state, c));
            if usable {
                if let Some(slot) = self.slot_for(&mut state, &chat_id) {
                    spawn_warm(slot);
                }
            }
        }
        let chat = state
            .chat(&chat_id)
            .ok_or_else(|| CoreError::BadRequest("the session was closed".to_string()))?;
        Ok(self.reply_for(&state, request, chat, existing))
    }

    /// `session_list`.
    pub fn list(&self) -> Vec<SessionInfo> {
        let state = self.lock();
        state
            .chats
            .iter()
            .map(|chat| {
                let (status, reason) = self.chat_state(&state, chat);
                let note = chat.slot.as_ref().and_then(|s| lock(&s.info).note.clone());
                SessionInfo {
                    session: chat.id.clone(),
                    label: chat_label(chat),
                    backend: BackendInfo {
                        provider: chat.backend.provider(),
                        access: chat.backend.access(),
                    },
                    model: chat.model.clone(),
                    state: status,
                    reason,
                    turns: chat.memory.len(),
                    context_tokens: chat.context_tokens,
                    budget: chat.memory.budget(),
                    compacted: chat.compactions,
                    summary_tokens: chat.summary_tokens(),
                    cost_usd: chat.cost_usd,
                    cost_kind: chat.cost_kind,
                    answers: chat.answers,
                    ttft_ms_last: chat.ttfts.last().copied(),
                    ttft_ms_median: chat.median_ttft(),
                    live: chat
                        .slot
                        .as_ref()
                        .is_some_and(|s| s.live.load(Ordering::SeqCst)),
                    queued: chat.slot.as_ref().map_or(0, |s| s.waiting()),
                    note,
                    active: state.active.as_deref() == Some(chat.id.as_str()),
                }
            })
            .collect()
    }

    /// Clear: stops the running turn, answers the queue, empties the memory
    /// and the summary, starts a new epoch, and restarts the live context
    /// (warmed again in the background).
    pub fn clear(&self, chat_id: &str) -> Result<(), CoreError> {
        let (slot, prewarm) = {
            let mut state = self.lock();
            let ask_seq = state.ask_seq;
            let prewarm = state.settings.prewarm;
            let chat = state
                .chat_mut(chat_id)
                .ok_or_else(|| CoreError::BadRequest(format!("unknown session {chat_id}")))?;
            chat.memory.clear();
            chat.summary = None;
            chat.epoch += 1;
            chat.seen_seq = ask_seq;
            chat.compacting = false;
            chat.baseline = None;
            chat.context_tokens = 0;
            (chat.slot.clone(), prewarm)
        };
        if let Some(slot) = slot {
            slot.cancel_all(Cancel::Stopped("context cleared".to_string()));
            slot.set_restart();
            if prewarm {
                spawn_warm(slot);
            }
        }
        Ok(())
    }

    /// Closes a session: its queue is answered, its process ends.
    pub fn close(&self, chat_id: &str) -> Result<(), CoreError> {
        let chat = {
            let mut state = self.lock();
            let index = state
                .chats
                .iter()
                .position(|c| c.id == chat_id)
                .ok_or_else(|| CoreError::BadRequest(format!("unknown session {chat_id}")))?;
            let chat = state.chats.remove(index);
            if state.active.as_deref() == Some(chat_id) {
                state.active = state.chats.first().map(|c| c.id.clone());
            }
            chat
        };
        if let Some(slot) = chat.slot {
            slot.cancel_all(Cancel::Stopped("session closed".to_string()));
            thread::spawn(move || lock(&slot.backend).shutdown());
        }
        Ok(())
    }

    /// `warm`: starts the session's process in the background.
    pub fn warm(&self, request: u64, chat_id: &str) -> Result<SessionReply, CoreError> {
        let mut state = self.lock();
        let chat = state
            .chat(chat_id)
            .ok_or_else(|| CoreError::BadRequest(format!("unknown session {chat_id}")))?;
        if self.may_warm(&state, chat) {
            if let Some(slot) = self.slot_for(&mut state, chat_id) {
                spawn_warm(slot);
            }
        }
        let chat = state
            .chat(chat_id)
            .ok_or_else(|| CoreError::BadRequest(format!("unknown session {chat_id}")))?;
        let mut reply = self.reply_for(&state, request, chat, true);
        if reply.state == "cold" {
            reply.state = "warming";
        }
        Ok(reply)
    }

    /// `warm_cancel`: ends a warm-up, or a warm process with no turn.
    pub fn warm_cancel(&self, request: u64, chat_id: &str) -> Result<SessionReply, CoreError> {
        let state = self.lock();
        let chat = state
            .chat(chat_id)
            .ok_or_else(|| CoreError::BadRequest(format!("unknown session {chat_id}")))?;
        if let Some(slot) = &chat.slot {
            let warming = {
                let mut q = lock(&slot.queue);
                if q.warming {
                    q.cancel_warm = true;
                }
                q.warming
            };
            if !warming {
                slot.close_process();
            }
        }
        Ok(self.reply_for(&state, request, chat, true))
    }

    // -- Status and tasks -------------------------------------------------------

    /// Every provider with its key state, for the Settings panel.
    pub fn provider_status(&self) -> Vec<ProviderStatus> {
        provider_status(&self.keys)
    }

    /// The status reply; with `check_cli` the CLIs are checked again.
    pub fn status_reply(&self, id: Option<u64>, stt: &SttOptions, check_cli: bool) -> Response {
        let (stt, tts) = self.voice.status(stt);
        let cli = if check_cli {
            CliKind::ALL
                .into_iter()
                .map(|k| self.cli_status(k, true))
                .collect()
        } else {
            let state = self.lock();
            CliKind::ALL
                .into_iter()
                .filter_map(|k| state.cli_cached(k).cloned())
                .collect()
        };
        let cli = self.with_models(cli);
        Response::Status {
            id,
            providers: self.provider_status(),
            stt,
            tts,
            cli,
            access: self.access_info(check_cli),
        }
    }

    /// Adds the models a warm session reported to each CLI status.
    fn with_models(&self, mut cli: Vec<CliStatus>) -> Vec<CliStatus> {
        let state = self.lock();
        for status in &mut cli {
            for chat in &state.chats {
                if chat.backend == BackendId::Cli(status.kind) {
                    if let Some(slot) = &chat.slot {
                        let models = lock(&slot.info).models.clone();
                        if !models.is_empty() {
                            status.models = models;
                        }
                    }
                }
            }
        }
        cli
    }

    /// Runs a task on a worker thread; writes its reply with `emit`.
    pub fn run_task(&self, task: Task, emit: &mut dyn FnMut(Response)) {
        match task {
            Task::Status { id, stt } => emit(self.status_reply(id, &stt, true)),
            Task::CliCheck { id, kind } => emit(self.cli_check(id, kind)),
            Task::Configure { id } => self.finish_configure(id, emit),
            Task::Ask {
                id,
                question,
                context,
                target,
                started,
                kind,
            } => {
                if let Some(cancel) = self.check_cancelled(id) {
                    lock(&self.checking).remove(&id);
                    emit(stopped_response(id, None, cancel));
                    return;
                }
                self.cli_status(kind, true);
                let cancelled = self.check_cancelled(id);
                let pending = lock(&self.checking).remove(&id);
                if let Some(cancel) = cancelled {
                    let chat = pending.and_then(|p| p.chat).map(|(chat, _)| chat);
                    emit(stopped_response(id, chat, cancel));
                    return;
                }
                match self.ask_inner(id, question, *context, target, started, Some(kind)) {
                    Dispatch::Reply(response) => emit(response),
                    Dispatch::Llm(job) if job.cli => self.run_cli(job, emit),
                    _ => {
                        lock(&self.api_stops).remove(&id);
                        let error = CoreError::Cli("the ask needs an API client".to_string());
                        emit(error_response(Some(id), &error, elapsed_ms(started)));
                    }
                }
            }
        }
    }

    /// Why an ask that waits for its CLI check must not run: Stop, or a
    /// reset or Clear after its dispatch.
    fn check_cancelled(&self, id: u64) -> Option<String> {
        let checking = lock(&self.checking);
        let pending = checking.get(&id)?;
        if pending.stop.load(Ordering::SeqCst) {
            return Some("stopped".to_string());
        }
        let state = self.lock();
        let cleared = state.epoch != pending.epoch
            || pending
                .chat
                .as_ref()
                .is_some_and(|(chat, epoch)| state.chat(chat).is_none_or(|c| c.epoch != *epoch));
        cleared.then(|| "context cleared".to_string())
    }

    /// One "Say OK." turn in a fresh session of its own, then the process
    /// ends.
    fn cli_check(&self, id: u64, kind: CliKind) -> Response {
        let status = self.cli_status(kind, true);
        let reply = |ok: bool, text: String, ttft_ms: Option<f64>| Response::CliCheck {
            id,
            kind,
            ok,
            text,
            ttft_ms,
        };
        if !status.found || !status.signed_in || !status.on_subscription {
            return reply(false, status.text, None);
        }
        let mut backend = {
            let state = self.lock();
            let model = match kind {
                CliKind::Claude => model_alias(&state.settings.claude_model),
                CliKind::Codex => state.settings.codex_model.clone(),
            };
            self.new_backend(&state, kind, &model)
        };
        let input = TurnInput {
            replay: None,
            question_block: "Say OK.".to_string(),
        };
        let result = backend.send(&input, &mut |_| {});
        backend.shutdown();
        match result {
            Ok(turn) => {
                let (text, _, _) = split_reply(&turn.text);
                reply(true, text.chars().take(80).collect(), turn.ttft_ms)
            }
            Err(error) => reply(false, error.to_string(), None),
        }
    }

    // -- New chat and guides ----------------------------------------------------

    /// "New chat": a new epoch, no guide, and a Clear of the active session.
    pub fn reset(&self) {
        let active = {
            let mut state = self.lock();
            state.epoch += 1;
            state.drop_guide();
            state.active.clone()
        };
        if let Some(active) = active {
            let _ = self.clear(&active);
        }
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

fn chat_label(chat: &Chat) -> String {
    chat.slot
        .as_ref()
        .and_then(|s| lock(&s.info).label.clone())
        .unwrap_or_else(|| chat.label.clone())
}

/// The answer of an ask that ended without a turn.
/// The answer of an ask that Stop, Clear or a close ended before it ran.
fn stopped_response(id: u64, session: Option<String>, reason: String) -> Response {
    let mut response = error_response(Some(id), &CoreError::Cli(String::new()), 0.0);
    if let Response::Answer(answer) = &mut response {
        answer.source = Source::Llm;
        answer.code = None;
        answer.text = if reason == "stopped" {
            String::new()
        } else {
            format!("Stopped: {reason}.")
        };
        answer.stopped = true;
        answer.reason = Some(reason);
        answer.session = session;
    }
    response
}

fn cancelled_response(job: &LlmJob, cancel: Cancel) -> Response {
    match cancel {
        Cancel::Stopped(reason) => stopped_response(job.id, Some(job.chat.clone()), reason),
        Cancel::Dead(reason) => {
            let mut response = error_response(Some(job.id), &CoreError::SessionDead(reason), 0.0);
            if let Response::Answer(answer) = &mut response {
                answer.session = Some(job.chat.clone());
            }
            response
        }
    }
}

/// The turns to summarize, as text.
fn transcript(summary: Option<&str>, turns: &[Turn]) -> String {
    let mut out = String::new();
    if let Some(summary) = summary {
        out.push_str(&format!("Earlier summary: {summary}\n"));
    }
    for turn in turns {
        out.push_str(&format!(
            "User: {}\nCopilot: {}\n",
            turn.question, turn.answer
        ));
    }
    out
}

/// The first sentence of a text.
fn first_sentence(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let mut end = line.len();
    for (i, c) in line.char_indices() {
        if matches!(c, '.' | '!' | '?') {
            let next = line[i + c.len_utf8()..].chars().next();
            if next.is_none_or(char::is_whitespace) {
                end = i + c.len_utf8();
                break;
            }
        }
    }
    line[..end].trim().to_string()
}

/// The shortcut keys named in a text: `Ctrl+B`, `Shift+A`, `Tab`, `F12`.
fn shortcut_keys(text: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || ",;:()\"'".contains(c)) {
        let word = word.trim_matches(|c: char| c == '.' || c == '`' || c == '*');
        let modifier = ["Ctrl+", "Shift+", "Alt+", "Cmd+"]
            .iter()
            .any(|m| word.starts_with(m));
        let fkey = word.len() <= 3
            && word.starts_with('F')
            && word[1..].chars().all(|c| c.is_ascii_digit())
            && word.len() > 1;
        if (modifier || fkey || word == "Tab") && !keys.iter().any(|k| k == word) {
            keys.push(word.to_string());
        }
    }
    keys
}

/// The $0 summary: each question, plus the first sentence and the shortcut
/// keys of each answer.
fn extractive_summary(summary: Option<&str>, turns: &[Turn]) -> String {
    let mut out = String::new();
    if let Some(summary) = summary {
        out.push_str(summary.trim());
        out.push('\n');
    }
    for turn in turns {
        let keys = shortcut_keys(&turn.answer);
        out.push_str(&format!(
            "Q: {} A: {}",
            turn.question.trim(),
            first_sentence(&turn.answer)
        ));
        if !keys.is_empty() {
            out.push_str(&format!(" Keys: {}", keys.join(", ")));
        }
        out.push('\n');
    }
    cut_tokens(out.trim(), SUMMARY_MAX_TOKENS)
}

/// Cuts a text to `tokens` estimated tokens.
fn cut_tokens(text: &str, tokens: usize) -> String {
    let max_chars = tokens * 4;
    match text.char_indices().nth(max_chars) {
        Some((index, _)) => text[..index].to_string(),
        None => text.to_string(),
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
    no_key_response_for(
        id,
        &CoreError::MissingApiKey(provider),
        suggestions,
        started,
    )
}

/// The "no key" reply for any reason a session cannot answer (its CLI
/// form: not found, not signed in, not on the subscription).
fn no_key_response_for(
    id: u64,
    error: &CoreError,
    suggestions: &[String],
    started: Instant,
) -> Response {
    let mut response = error_response(Some(id), error, elapsed_ms(started));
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
