//! Claude Code on the user's subscription: one long-lived
//! `claude -p --input-format stream-json --output-format stream-json`
//! process per session.
//!
//! - The system prompt goes in `system.txt` in a new empty temporary folder,
//!   which is also the working folder. No prompt text goes on the command
//!   line, so a Windows `.cmd` shim cannot cut it.
//! - Lock-down: no tools, no MCP servers, no settings files, no slash
//!   commands, no transcript. Each `system/init` must show `tools == []`,
//!   `mcp_servers == []` and `apiKeySource == "none"`, else the session ends.
//! - Stop sends an `interrupt` control request; the process stays.
//! - The cost of one turn is the change in `total_cost_usd`, which grows
//!   for each turn of a process. It is notional: the plan pays for it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::accounting::TokenCounts;
use crate::backend::process::{run_once, LineProcess, Recv, TempFolder};
use crate::backend::stream::{TurnClock, INTERRUPT_GRACE, TICK};
use crate::backend::{
    redact_env, BackendId, ChatSession, CliKind, Cost, Limits, SessionState, StreamEvent,
    Summarize, TurnInput, TurnResult, SUBSCRIPTION_ENV_DENY,
};
use crate::error::CoreError;

/// The lock-down flags shared by the session and the summary process.
fn lock_down(model: &str, system_file: &Path) -> Vec<String> {
    [
        "--model",
        model,
        "--tools",
        "",
        "--system-prompt-file",
        &system_file.display().to_string(),
        "--no-session-persistence",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--permission-mode",
        "dontAsk",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// The arguments of the long-lived process. `--bare` is never used: its
/// help says that OAuth is never read, so it cannot use the subscription.
pub fn claude_args(model: &str, system_file: &Path) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.extend(lock_down(model, system_file));
    args
}

/// The Claude Code model alias for a model name: `haiku`, `sonnet` or
/// `opus`; an API id such as `claude-sonnet-5-5` maps to its alias.
pub fn model_alias(model: &str) -> String {
    let lower = model.trim().to_lowercase();
    for alias in ["haiku", "sonnet", "opus"] {
        if lower.contains(alias) {
            return alias.to_string();
        }
    }
    if lower.is_empty() {
        "haiku".to_string()
    } else {
        lower
    }
}

/// Checks a `system/init` line; the reason when it fails.
pub fn check_init(init: &Value) -> Result<(), String> {
    let empty = |key: &str| init.get(key).and_then(Value::as_array).map(Vec::is_empty);
    if empty("tools") != Some(true) || empty("mcp_servers") != Some(true) {
        return Err("Claude Code is not locked down (tools or MCP servers are on)".to_string());
    }
    match init.get("apiKeySource").and_then(Value::as_str) {
        Some("none") => Ok(()),
        other => Err(format!(
            "Claude Code is not on the subscription (apiKeySource {})",
            other.unwrap_or("missing")
        )),
    }
}

/// A Claude Code session.
pub struct ClaudeCodeSession {
    path: PathBuf,
    model: String,
    system: String,
    limits: Limits,
    process: Option<LineProcess>,
    folder: Option<TempFolder>,
    state: SessionState,
    turns_in_context: u32,
    last_total_cost: f64,
    /// The cost of a timed-out turn, added to the next answer's cost.
    unreported_cost: f64,
    stop: Arc<AtomicBool>,
    requests: u64,
}

impl std::fmt::Debug for ClaudeCodeSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeCodeSession")
            .field("model", &self.model)
            .field("state", &self.state)
            .field("turns_in_context", &self.turns_in_context)
            .finish_non_exhaustive()
    }
}

impl ClaudeCodeSession {
    /// A cold session; `model` is an alias or an API id.
    pub fn new(path: PathBuf, model: &str, system: &str, limits: Limits) -> Self {
        ClaudeCodeSession {
            path,
            model: model_alias(model),
            system: system.to_string(),
            limits,
            process: None,
            folder: None,
            state: SessionState::Cold,
            turns_in_context: 0,
            last_total_cost: 0.0,
            unreported_cost: 0.0,
            stop: Arc::new(AtomicBool::new(false)),
            requests: 0,
        }
    }

    fn spawn(&mut self) -> Result<(), CoreError> {
        self.state = SessionState::Warming;
        let folder = TempFolder::new("claude")?;
        let system_file = folder.write("system.txt", &self.system)?;
        let args = claude_args(&self.model, &system_file);
        match LineProcess::spawn(
            &self.path,
            &args,
            Some(folder.path()),
            SUBSCRIPTION_ENV_DENY,
        ) {
            Ok(process) => {
                self.process = Some(process);
                self.folder = Some(folder);
                self.turns_in_context = 0;
                self.last_total_cost = 0.0;
                self.state = SessionState::Ready;
                Ok(())
            }
            Err(e) => {
                self.state = SessionState::Cold;
                Err(e)
            }
        }
    }

    fn drop_process(&mut self, state: SessionState) {
        if let Some(mut p) = self.process.take() {
            p.kill();
        }
        self.folder = None;
        self.turns_in_context = 0;
        self.state = state;
    }

    fn interrupt(&mut self) {
        self.requests += 1;
        let line = json!({"type": "control_request", "request_id": format!("r{}", self.requests),
                          "request": {"subtype": "interrupt"}});
        if let Some(p) = self.process.as_mut() {
            let _ = p.send_line(&line.to_string());
        }
    }

    fn ended(&mut self, reason: String) -> CoreError {
        self.drop_process(SessionState::Dead(reason.clone()));
        CoreError::SessionDead(reason)
    }
}

impl ChatSession for ClaudeCodeSession {
    fn backend(&self) -> BackendId {
        BackendId::Cli(CliKind::Claude)
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn label(&self) -> String {
        format!("Claude Code · {}", self.model)
    }

    fn warm(&mut self) -> Result<(), CoreError> {
        let alive = self.process.as_mut().is_some_and(LineProcess::is_alive);
        if alive {
            return Ok(());
        }
        self.drop_process(SessionState::Cold);
        self.spawn()
    }

    fn send(
        &mut self,
        turn: &TurnInput,
        sink: &mut dyn FnMut(StreamEvent),
    ) -> Result<TurnResult, CoreError> {
        self.warm()?;
        let line = json!({"type": "user",
                          "message": {"role": "user", "content": redact_env(&turn.text())}});
        let sent = self
            .process
            .as_mut()
            .map(|p| p.send_line(&line.to_string()));
        if let Some(Err(e)) = sent {
            self.drop_process(SessionState::Cold);
            return Err(e);
        }
        self.state = SessionState::Busy;
        let mut clock = TurnClock::start(self.limits);
        let mut text = String::new();
        let mut interrupted: Option<Instant> = None;
        let mut timed_out: Option<&'static str> = None;
        let mut stopped = false;
        let mut seen_init = false;
        loop {
            if interrupted.is_none() && self.stop.swap(false, Ordering::SeqCst) {
                self.interrupt();
                interrupted = Some(Instant::now());
                stopped = true;
            }
            let wait = match interrupted {
                Some(at) => {
                    if at.elapsed() > INTERRUPT_GRACE {
                        self.drop_process(SessionState::Cold);
                        return match timed_out {
                            Some(which) => Err(CoreError::TurnTimeout(which)),
                            None => Ok(stopped_result(text, &clock)),
                        };
                    }
                    TICK
                }
                None => match clock.wait() {
                    Ok(wait) => wait,
                    Err(which) => {
                        timed_out = Some(which);
                        self.interrupt();
                        interrupted = Some(Instant::now());
                        continue;
                    }
                },
            };
            let Some(process) = self.process.as_ref() else {
                return Err(CoreError::Cli("Claude Code is not running".to_string()));
            };
            let line = match process.recv(wait) {
                Recv::Line(line) => line,
                Recv::Timeout => continue,
                Recv::Closed => {
                    let last = process.stderr_last_line();
                    self.drop_process(SessionState::Cold);
                    let detail = if last.is_empty() {
                        "no output".to_string()
                    } else {
                        last
                    };
                    return Err(CoreError::Cli(format!("Claude Code stopped: {detail}")));
                }
            };
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match value.get("type").and_then(Value::as_str) {
                Some("system") if value["subtype"] == "init" => {
                    if let Err(reason) = check_init(&value) {
                        return Err(self.ended(reason));
                    }
                    seen_init = true;
                }
                Some("stream_event") => {
                    let event = &value["event"];
                    if event["type"] == "content_block_delta"
                        && event["delta"]["type"] == "text_delta"
                    {
                        if let Some(piece) = event["delta"]["text"].as_str() {
                            clock.delta();
                            text.push_str(piece);
                            sink(StreamEvent::TextDelta(piece.to_string()));
                        }
                    }
                }
                Some("result") => {
                    // The lock-down and subscription check is positive: a
                    // turn without its init line is not accepted.
                    if !seen_init {
                        return Err(self.ended("Claude Code sent no init line".to_string()));
                    }
                    self.turns_in_context += 1;
                    self.state = SessionState::Ready;
                    let total = value["total_cost_usd"]
                        .as_f64()
                        .unwrap_or(self.last_total_cost);
                    let cost = (total - self.last_total_cost).max(0.0);
                    self.last_total_cost = total;
                    if let Some(which) = timed_out {
                        self.unreported_cost += cost;
                        return Err(CoreError::TurnTimeout(which));
                    }
                    let cost = cost + std::mem::take(&mut self.unreported_cost);
                    let aborted = value["terminal_reason"] == "aborted_streaming";
                    if value["is_error"] == true && !stopped && !aborted {
                        let detail: String = value["result"]
                            .as_str()
                            .unwrap_or("no detail")
                            .chars()
                            .take(200)
                            .collect();
                        return Err(CoreError::Cli(format!("Claude Code error: {detail}")));
                    }
                    if text.is_empty() && !stopped {
                        text = value["result"].as_str().unwrap_or("").to_string();
                    }
                    let usage = &value["usage"];
                    let n = |k: &str| usage[k].as_u64().unwrap_or(0);
                    let cache_read = n("cache_read_input_tokens");
                    let input = n("input_tokens") + cache_read + n("cache_creation_input_tokens");
                    return Ok(TurnResult {
                        text,
                        tokens: TokenCounts {
                            input,
                            cached_input: cache_read,
                            output: n("output_tokens"),
                            reasoning: 0,
                        },
                        context_tokens: input,
                        cost: Cost::Notional(cost),
                        ttft_ms: clock.ttft_ms(),
                        total_ms: clock.total_ms(),
                        stopped: stopped || aborted,
                    });
                }
                _ => {}
            }
        }
    }

    fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }

    fn restart(&mut self) {
        self.drop_process(SessionState::Cold);
    }

    fn shutdown(&mut self) {
        self.drop_process(SessionState::Cold);
    }

    fn state(&self) -> SessionState {
        self.state.clone()
    }

    fn context_is_new(&self) -> bool {
        self.turns_in_context == 0
    }

    fn is_live(&self) -> bool {
        self.process.is_some()
    }

    fn summarizer(&self) -> Box<dyn Summarize> {
        Box::new(ClaudeSummarizer {
            path: self.path.clone(),
            model: self.model.clone(),
            limit: self.limits.summary,
        })
    }
}

fn stopped_result(text: String, clock: &TurnClock) -> TurnResult {
    TurnResult {
        text,
        tokens: TokenCounts::default(),
        context_tokens: 0,
        cost: Cost::Notional(0.0),
        ttft_ms: clock.ttft_ms(),
        total_ms: clock.total_ms(),
        stopped: true,
    }
}

/// A short-lived `claude -p --output-format stream-json` process with the
/// same lock-down flags and the same init check: one input, one result,
/// then exit.
struct ClaudeSummarizer {
    path: PathBuf,
    model: String,
    limit: Duration,
}

impl Summarize for ClaudeSummarizer {
    fn summarize(&self, system: &str, input: &str) -> Result<String, CoreError> {
        let folder = TempFolder::new("claude-summary")?;
        let system_file = folder.write("system.txt", system)?;
        let mut args: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        args.extend(lock_down(&self.model, &system_file));
        let output = run_once(
            &self.path,
            &args,
            Some(folder.path()),
            SUBSCRIPTION_ENV_DENY,
            Some(&redact_env(input)),
            self.limit,
            "summary",
        )?;
        let values: Vec<Value> = output
            .lines
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect();
        let init = values
            .iter()
            .find(|v| v["type"] == "system" && v["subtype"] == "init")
            .ok_or_else(|| CoreError::SessionDead("Claude Code sent no init line".to_string()))?;
        check_init(init).map_err(CoreError::SessionDead)?;
        let result = values
            .iter()
            .find(|v| v["type"] == "result")
            .ok_or_else(|| CoreError::Cli("Claude Code gave no summary".to_string()))?;
        if result["is_error"] == true {
            return Err(CoreError::Cli("Claude Code summary failed".to_string()));
        }
        Ok(result["result"].as_str().unwrap_or("").trim().to_string())
    }
}
