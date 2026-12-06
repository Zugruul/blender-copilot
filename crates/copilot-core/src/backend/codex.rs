//! Codex on the user's ChatGPT subscription: one long-lived
//! `codex app-server` (stdio JSON-RPC) per session, one ephemeral thread
//! per live context.
//!
//! Before the spawn the core runs `codex features list` and
//! `codex mcp list --json` (names only; the entries are never printed or
//! stored). The process gets `--disable` for each risky feature that the
//! version lists and `-c mcp_servers.<name>.enabled=false` for each MCP
//! server. After the handshake the core checks positively: a ChatGPT
//! account, the effective config (`model_provider`, `notify`, the MCP
//! servers, both endpoint keys) and that no MCP server runs. A failed check
//! ends the session with its reason.
//!
//! When the app-server fails its handshake for another reason (it exits or
//! answers `initialize` with an error), the session falls back to
//! `codex exec --json --ephemeral`: no streaming and no history, so each
//! question carries the full replay.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::accounting::TokenCounts;
use crate::backend::cli::parse_codex_login;
use crate::backend::process::{run_once, run_once_stoppable, LineProcess, Recv, TempFolder};
use crate::backend::stream::{TurnClock, INTERRUPT_GRACE, TICK};
use crate::backend::{
    redact_env, BackendId, ChatSession, CliKind, Cost, Limits, SessionState, StreamEvent,
    Summarize, TurnInput, TurnResult, SUBSCRIPTION_ENV_DENY,
};
use crate::error::CoreError;

/// The features the core turns off when the Codex version lists them.
pub const RISKY_FEATURES: &[&str] = &[
    "apps",
    "browser_use",
    "computer_use",
    "hooks",
    "image_generation",
    "multi_agent",
    "plugins",
    "shell_tool",
    "unified_exec",
    "view_image",
    "skill_search",
    "tool_suggest",
    "goals",
    "sleep_tool",
    "in_app_browser",
];

/// The fast models, in the order of preference for the default.
pub const PREFERRED_MODELS: &[&str] = &["gpt-6-luna", "gpt-5.6-luna"];

/// The official ChatGPT host of the built-in `chatgpt_base_url`.
const CHATGPT_HOST: &str = "https://chatgpt.com/";

/// A TOML key in double quotes.
fn bare_key(name: &str) -> Option<&str> {
    let bare = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    bare.then_some(name)
}

/// The app-server arguments: `--disable` for each risky feature in
/// `features`, each MCP server off, web search off, no notify program and
/// the OpenAI provider. Never `-c mcp_servers={}` (it undoes the
/// `enabled=false` overrides) and never `-c profile=""` (the app-server
/// does not start with it).
pub fn codex_args(features: &[String], mcp_names: &[String]) -> Vec<String> {
    let mut args = vec!["app-server".to_string()];
    for feature in RISKY_FEATURES {
        if features.iter().any(|f| f == feature) {
            args.push("--disable".to_string());
            args.push(feature.to_string());
        }
    }
    // Codex reads a quoted key as part of the server name ("invalid
    // transport"), so only a bare key can be turned off here. Another name
    // stays: the MCP status check ends the session when that server runs.
    for name in mcp_names.iter().filter_map(|n| bare_key(n)) {
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{name}.enabled=false"));
    }
    for setting in [
        r#"web_search="disabled""#,
        "notify=[]",
        r#"model_provider="openai""#,
    ] {
        args.push("-c".to_string());
        args.push(setting.to_string());
    }
    args
}

/// The feature names of `codex features list` (the first word of a line).
pub fn parse_features(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|w| w.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .map(str::to_string)
        .collect()
}

/// The MCP server names of `codex mcp list --json`; nothing else is kept.
pub fn parse_mcp_names(lines: &[String]) -> Vec<String> {
    let text = lines.join("\n");
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let items = value
        .as_array()
        .cloned()
        .or_else(|| value.get("servers").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    items
        .iter()
        .filter_map(|item| item.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

/// Checks the `account/read` reply.
pub fn check_account(reply: &Value) -> Result<(), String> {
    match reply.get("account") {
        None | Some(Value::Null) => Err("Codex is not signed in".to_string()),
        Some(account) => match account.get("type").and_then(Value::as_str) {
            Some("chatgpt") => Ok(()),
            other => Err(format!(
                "Codex is not on the subscription (account type {})",
                other.unwrap_or("missing")
            )),
        },
    }
}

/// `true` when `origins` has an entry for `key` or for a key under it.
fn has_origin(origins: &Value, key: &str) -> bool {
    origins.as_object().is_some_and(|map| {
        map.keys()
            .any(|k| k == key || k.starts_with(&format!("{key}.")))
    })
}

/// Checks the `config/read {includeLayers: true}` reply: the OpenAI
/// provider, no notify program, each MCP server off, `openai_base_url`
/// absent, `chatgpt_base_url` built-in (no `origins` entry) on the official
/// host, and no `model_providers.openai` from a user file.
pub fn check_config(reply: &Value, mcp_names: &[String]) -> Result<(), String> {
    let config = &reply["config"];
    let origins = &reply["origins"];
    if config["model_provider"] != "openai" {
        return Err("Codex is not on the OpenAI provider (model_provider)".to_string());
    }
    if !config["notify"].as_array().is_some_and(Vec::is_empty) {
        return Err("Codex has a notify program (notify)".to_string());
    }
    // Every server that `mcp list` named and every server of the effective
    // config. Only a bare-key name can be turned off with -c; another name
    // is left to the MCP status check (it must not run).
    let mut names: Vec<String> = mcp_names.to_vec();
    if let Some(servers) = config["mcp_servers"].as_object() {
        for name in servers.keys() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
    }
    for name in names.iter().filter(|n| bare_key(n).is_some()) {
        if config["mcp_servers"][name]["enabled"] != false {
            return Err(format!("Codex MCP server {name} is not off"));
        }
    }
    let endpoint = |key: &str| Err(format!("custom endpoint in config.toml ({key})"));
    if !config["openai_base_url"].is_null() {
        return endpoint("openai_base_url");
    }
    if has_origin(origins, "chatgpt_base_url") {
        return endpoint("chatgpt_base_url");
    }
    if let Some(url) = config["chatgpt_base_url"].as_str() {
        if !url.starts_with(CHATGPT_HOST) {
            return endpoint("chatgpt_base_url");
        }
    }
    if has_origin(origins, "model_providers.openai") {
        return endpoint("model_providers.openai");
    }
    Ok(())
}

/// Checks the `mcpServerStatus/list` reply: no server has `serverInfo` or
/// tools.
pub fn check_mcp_status(reply: &Value) -> Result<(), String> {
    // Fails closed: a reply without a server list is not "none running".
    let items = reply["data"]
        .as_array()
        .or_else(|| reply["servers"].as_array())
        .cloned()
        .ok_or_else(|| "cannot read the Codex MCP server status".to_string())?;
    for item in items {
        let tools = match &item["tools"] {
            Value::Array(a) => a.len(),
            Value::Object(o) => o.len(),
            _ => 0,
        };
        if !item["serverInfo"].is_null() || tools > 0 {
            let name = item["name"].as_str().unwrap_or("?");
            return Err(format!("Codex MCP server {name} is running"));
        }
    }
    Ok(())
}

/// The models of a `model/list` reply: (id, is default).
pub fn parse_models(reply: &Value) -> Vec<(String, bool)> {
    reply["data"]
        .as_array()
        .or_else(|| reply["models"].as_array())
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str().or_else(|| m["model"].as_str())?;
            Some((id.to_string(), m["isDefault"] == true))
        })
        .collect()
}

/// The model to use: the stored one when `model/list` has it, else the
/// first of [`PREFERRED_MODELS`] it lists, else its default, else its
/// first. The note says what changed.
pub fn pick_model(stored: &str, list: &[(String, bool)]) -> (String, Option<String>) {
    let stored = stored.trim();
    let listed = |m: &str| list.iter().any(|(id, _)| id == m);
    if !stored.is_empty() && (list.is_empty() || listed(stored)) {
        return (stored.to_string(), None);
    }
    let fallback = PREFERRED_MODELS
        .iter()
        .find(|m| listed(m))
        .map(|m| m.to_string())
        .or_else(|| list.iter().find(|(_, d)| *d).map(|(id, _)| id.clone()))
        .or_else(|| list.first().map(|(id, _)| id.clone()))
        .unwrap_or_else(|| PREFERRED_MODELS[0].to_string());
    let note =
        (!stored.is_empty()).then(|| format!("{stored} is not available here; using {fallback}"));
    (fallback, note)
}

/// Why a JSON-RPC call failed.
#[derive(Debug)]
enum RpcError {
    /// The process ended.
    Closed(String),
    /// No reply in time.
    Timeout,
    /// An error reply.
    Error(String),
}

/// A JSON-RPC connection over a child's stdio.
struct Rpc {
    process: LineProcess,
    next_id: u64,
    _folder: TempFolder,
}

impl Rpc {
    fn spawn(path: &std::path::Path, args: &[String]) -> Result<Rpc, CoreError> {
        let folder = TempFolder::new("codex")?;
        let process = LineProcess::spawn(path, args, Some(folder.path()), SUBSCRIPTION_ENV_DENY)?;
        Ok(Rpc {
            process,
            next_id: 0,
            _folder: folder,
        })
    }

    fn cwd(&self) -> String {
        self._folder.path().display().to_string()
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), CoreError> {
        let line = json!({"method": method, "params": params});
        self.process.send_line(&line.to_string())
    }

    fn request(&mut self, method: &str, params: Value) -> Result<u64, CoreError> {
        self.next_id += 1;
        let id = self.next_id;
        let line = json!({"id": id, "method": method, "params": params});
        self.process.send_line(&line.to_string())?;
        Ok(id)
    }

    /// Declines a request from the server (an approval) at once.
    fn decline(&mut self, message: &Value) {
        let method = message["method"].as_str().unwrap_or("?");
        eprintln!("copilot-core: declined a Codex server request ({method})");
        let reply = json!({"id": message["id"], "result": {"decision": "decline"}});
        let _ = self.process.send_line(&reply.to_string());
    }

    /// Sends a request and waits for its reply; notifications in between
    /// are dropped, server requests are declined.
    fn call(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value, RpcError> {
        let id = self
            .request(method, params)
            .map_err(|e| RpcError::Closed(e.to_string()))?;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(RpcError::Timeout);
            }
            match self.process.recv(left.min(TICK)) {
                Recv::Timeout => {}
                Recv::Closed => return Err(RpcError::Closed(self.process.stderr_last_line())),
                Recv::Line(line) => {
                    let Ok(message) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if message.get("method").is_some() {
                        if message.get("id").is_some() {
                            self.decline(&message);
                        }
                        continue;
                    }
                    if message["id"] == id {
                        if let Some(error) = message.get("error") {
                            let text = error["message"].as_str().unwrap_or("error").to_string();
                            return Err(RpcError::Error(text));
                        }
                        return Ok(message["result"].clone());
                    }
                }
            }
        }
    }
}

/// How a session talks to Codex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    AppServer,
    Exec,
}

/// A Codex session.
pub struct CodexSession {
    path: PathBuf,
    wanted_model: String,
    model: String,
    note: Option<String>,
    system: String,
    limits: Limits,
    mode: Mode,
    rpc: Option<Rpc>,
    thread: Option<String>,
    state: SessionState,
    turns_in_context: u32,
    effort: bool,
    stop: Arc<AtomicBool>,
    features: Vec<String>,
    mcp_names: Vec<String>,
    models: Vec<String>,
}

impl std::fmt::Debug for CodexSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexSession")
            .field("model", &self.model)
            .field("mode", &self.mode)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl CodexSession {
    /// A cold session; an empty `model` means the `model/list` default rule.
    pub fn new(path: PathBuf, model: &str, system: &str, limits: Limits) -> Self {
        CodexSession {
            path,
            wanted_model: model.trim().to_string(),
            model: if model.trim().is_empty() {
                PREFERRED_MODELS[0].to_string()
            } else {
                model.trim().to_string()
            },
            note: None,
            system: system.to_string(),
            limits,
            mode: Mode::AppServer,
            rpc: None,
            thread: None,
            state: SessionState::Cold,
            turns_in_context: 0,
            effort: true,
            stop: Arc::new(AtomicBool::new(false)),
            features: Vec::new(),
            mcp_names: Vec::new(),
            models: Vec::new(),
        }
    }

    /// `true` when the session uses the `codex exec` fallback.
    pub fn is_exec(&self) -> bool {
        self.mode == Mode::Exec
    }

    fn status_lines(&self, args: &[&str], deadline: Instant) -> Option<Vec<String>> {
        status_lines(&self.path, args, self.limits.status, deadline)
    }

    /// A start that did not end in time: the process goes, the session is
    /// not dead (the next ask starts again).
    fn start_timeout(&mut self) -> CoreError {
        self.rpc = None;
        self.thread = None;
        self.turns_in_context = 0;
        self.state = SessionState::Cold;
        CoreError::TurnTimeout("warm")
    }

    fn dead(&mut self, reason: String) -> CoreError {
        self.rpc = None;
        self.thread = None;
        self.state = SessionState::Dead(reason.clone());
        CoreError::SessionDead(reason)
    }

    /// Spawns the app-server and runs the handshake and the checks. One
    /// deadline (the warm limit) runs from the first status call to the
    /// ready thread. The lock-down fails closed: when the features or the
    /// MCP servers cannot be read, the session ends.
    fn start_server(&mut self, deadline: Instant) -> Result<(), CoreError> {
        self.state = SessionState::Warming;
        match lockdown_inputs(&self.path, self.limits.status, deadline) {
            Ok((features, mcp_names)) => {
                self.features = features;
                self.mcp_names = mcp_names;
            }
            Err(reason) => return Err(self.dead(reason)),
        }
        let args = codex_args(&self.features, &self.mcp_names);
        let mut rpc = match Rpc::spawn(&self.path, &args) {
            Ok(rpc) => rpc,
            Err(e) => {
                self.state = SessionState::Cold;
                return Err(e);
            }
        };
        let init = rpc.call(
            "initialize",
            json!({"clientInfo": {"name": "blender_copilot", "title": "Blender Copilot",
                                  "version": env!("CARGO_PKG_VERSION")}}),
            deadline,
        );
        match init {
            Ok(_) => {}
            Err(RpcError::Timeout) => return Err(self.start_timeout()),
            Err(RpcError::Closed(detail)) | Err(RpcError::Error(detail)) => {
                drop(rpc);
                // `codex exec` has no account/read: the login must be the
                // subscription before it may run.
                let on_subscription = self
                    .status_lines(&["login", "status"], deadline)
                    .and_then(|lines| lines.into_iter().find(|l| !l.trim().is_empty()))
                    .is_some_and(|line| parse_codex_login(&line).on_subscription);
                if !on_subscription {
                    return Err(self.dead("Codex is not on the subscription".to_string()));
                }
                eprintln!(
                    "copilot-core: the Codex app-server failed its handshake ({}); using codex exec",
                    redact_env(&detail)
                );
                self.mode = Mode::Exec;
                self.state = SessionState::Ready;
                return Ok(());
            }
        }
        let timed_out = std::cell::Cell::new(false);
        let checks = (|| -> Result<Vec<(String, bool)>, String> {
            let fail = |e: RpcError| match e {
                RpcError::Timeout => {
                    timed_out.set(true);
                    "Codex did not start".to_string()
                }
                RpcError::Closed(d) => format!("Codex stopped: {d}"),
                RpcError::Error(d) => format!("Codex error: {d}"),
            };
            rpc.notify("initialized", json!({}))
                .map_err(|e| e.to_string())?;
            check_account(
                &rpc.call("account/read", json!({}), deadline)
                    .map_err(fail)?,
            )?;
            let cwd = rpc.cwd();
            let config = rpc
                .call(
                    "config/read",
                    json!({"cwd": cwd, "includeLayers": true}),
                    deadline,
                )
                .map_err(fail)?;
            check_config(&config, &self.mcp_names)?;
            check_mcp_status(
                &rpc.call("mcpServerStatus/list", json!({}), deadline)
                    .map_err(fail)?,
            )?;
            Ok(parse_models(
                &rpc.call("model/list", json!({}), deadline).map_err(fail)?,
            ))
        })();
        match checks {
            Ok(models) => {
                self.models = models.iter().map(|(id, _)| id.clone()).collect();
                let (model, note) = pick_model(&self.wanted_model, &models);
                if let Some(note) = &note {
                    eprintln!("copilot-core: {note}");
                }
                self.model = model;
                self.note = note;
                self.rpc = Some(rpc);
                Ok(())
            }
            Err(_) if timed_out.get() => Err(self.start_timeout()),
            Err(reason) => Err(self.dead(reason)),
        }
    }

    fn start_thread(&mut self, deadline: Instant) -> Result<(), CoreError> {
        let params = {
            let Some(rpc) = self.rpc.as_ref() else {
                return Err(CoreError::Cli("Codex is not running".to_string()));
            };
            thread_params(&rpc.cwd(), &self.system, &self.model)
        };
        let Some(rpc) = self.rpc.as_mut() else {
            return Err(CoreError::Cli("Codex is not running".to_string()));
        };
        match rpc.call("thread/start", params, deadline) {
            Ok(reply) => {
                let id = reply["thread"]["id"].as_str().unwrap_or("").to_string();
                self.thread = Some(id);
                self.turns_in_context = 0;
                self.state = SessionState::Ready;
                Ok(())
            }
            Err(RpcError::Timeout) => Err(self.start_timeout()),
            Err(RpcError::Closed(d)) => {
                self.rpc = None;
                self.thread = None;
                self.state = SessionState::Cold;
                Err(CoreError::Cli(format!("Codex stopped: {d}")))
            }
            Err(RpcError::Error(d)) => Err(CoreError::Cli(format!("Codex error: {d}"))),
        }
    }

    fn lost(&mut self, detail: String) -> CoreError {
        self.rpc = None;
        self.thread = None;
        self.turns_in_context = 0;
        self.state = SessionState::Cold;
        let detail = if detail.is_empty() {
            "no output".to_string()
        } else {
            detail
        };
        CoreError::Cli(format!("Codex stopped: {detail}"))
    }

    /// Starts a turn; drops `effort` for the session when an error names it.
    fn start_turn(&mut self, text: &str) -> Result<String, CoreError> {
        let thread = self.thread.clone().unwrap_or_default();
        let deadline = Instant::now() + self.limits.first_token;
        loop {
            let mut params = json!({"threadId": thread,
                                    "input": [{"type": "text", "text": text}]});
            if self.effort {
                params["effort"] = json!("low");
            }
            let Some(rpc) = self.rpc.as_mut() else {
                return Err(CoreError::Cli("Codex is not running".to_string()));
            };
            match rpc.call("turn/start", params, deadline) {
                Ok(reply) => return Ok(reply["turn"]["id"].as_str().unwrap_or("").to_string()),
                Err(RpcError::Error(d)) if self.effort && d.contains("effort") => {
                    eprintln!(
                        "copilot-core: Codex refused effort=low; the session sends no effort"
                    );
                    self.effort = false;
                }
                Err(RpcError::Error(d)) => return Err(CoreError::Cli(format!("Codex error: {d}"))),
                Err(RpcError::Timeout) => {
                    // The server turn may still run: drop the process, so its
                    // events never reach the next turn.
                    self.rpc = None;
                    self.thread = None;
                    self.turns_in_context = 0;
                    self.state = SessionState::Cold;
                    return Err(CoreError::TurnTimeout("first token"));
                }
                Err(RpcError::Closed(d)) => return Err(self.lost(d)),
            }
        }
    }

    fn send_exec(
        &mut self,
        turn: &TurnInput,
        sink: &mut dyn FnMut(StreamEvent),
    ) -> Result<TurnResult, CoreError> {
        let clock = TurnClock::start(self.limits);
        let folder = TempFolder::new("codex-exec")?;
        let args: Vec<String> = [
            "exec",
            "--json",
            "--ephemeral",
            "--ignore-user-config",
            "--skip-git-repo-check",
            "-s",
            "read-only",
            "-m",
            &self.model,
            "-",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let prompt = redact_env(&format!("{}\n\n{}", self.system, turn.text()));
        self.stop.store(false, Ordering::SeqCst);
        let output = run_once_stoppable(
            &self.path,
            &args,
            Some(folder.path()),
            SUBSCRIPTION_ENV_DENY,
            Some(&prompt),
            self.limits.total,
            "total",
            Some(&self.stop),
        )?;
        if output.stopped {
            self.stop.store(false, Ordering::SeqCst);
            let total_ms = clock.total_ms();
            return Ok(TurnResult {
                text: String::new(),
                tokens: TokenCounts::default(),
                context_tokens: 0,
                cost: Cost::Included,
                ttft_ms: None,
                total_ms,
                stopped: true,
            });
        }
        let mut text = String::new();
        let mut tokens = TokenCounts::default();
        for value in output
            .lines
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            match value["type"].as_str() {
                Some("item.completed") if value["item"]["type"] == "agent_message" => {
                    text.push_str(value["item"]["text"].as_str().unwrap_or(""));
                }
                Some("turn.completed") => {
                    let usage = &value["usage"];
                    tokens = TokenCounts {
                        input: usage["input_tokens"].as_u64().unwrap_or(0),
                        cached_input: usage["cached_input_tokens"].as_u64().unwrap_or(0),
                        output: usage["output_tokens"].as_u64().unwrap_or(0),
                        reasoning: 0,
                    };
                }
                _ => {}
            }
        }
        if text.is_empty() {
            let detail = if output.stderr.is_empty() {
                "no answer".to_string()
            } else {
                output.stderr
            };
            return Err(CoreError::Cli(format!("codex exec failed: {detail}")));
        }
        sink(StreamEvent::TextDelta(text.clone()));
        let total_ms = clock.total_ms();
        Ok(TurnResult {
            text,
            context_tokens: tokens.input,
            tokens,
            cost: Cost::Included,
            ttft_ms: Some(total_ms),
            total_ms,
            stopped: false,
        })
    }
}

fn thread_params(cwd: &str, system: &str, model: &str) -> Value {
    json!({"cwd": cwd, "ephemeral": true, "sandbox": "read-only", "approvalPolicy": "never",
           "baseInstructions": system, "model": model})
}

impl ChatSession for CodexSession {
    fn backend(&self) -> BackendId {
        BackendId::Cli(CliKind::Codex)
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn label(&self) -> String {
        if self.is_exec() {
            format!("Codex (no streaming) · {}", self.model)
        } else {
            format!("Codex · {}", self.model)
        }
    }

    fn warm(&mut self) -> Result<(), CoreError> {
        if self.mode == Mode::Exec {
            self.state = SessionState::Ready;
            return Ok(());
        }
        let deadline = Instant::now() + self.limits.warm;
        let alive = self.rpc.as_mut().is_some_and(|r| r.process.is_alive());
        if !alive {
            self.rpc = None;
            self.thread = None;
            self.start_server(deadline)?;
            if self.mode == Mode::Exec {
                return Ok(());
            }
        }
        if self.thread.is_none() {
            self.start_thread(deadline)?;
        }
        Ok(())
    }

    fn send(
        &mut self,
        turn: &TurnInput,
        sink: &mut dyn FnMut(StreamEvent),
    ) -> Result<TurnResult, CoreError> {
        self.warm()?;
        if self.mode == Mode::Exec {
            return self.send_exec(turn, sink);
        }
        self.state = SessionState::Busy;
        let mut clock = TurnClock::start(self.limits);
        let turn_id = match self.start_turn(&redact_env(&turn.text())) {
            Ok(id) => id,
            Err(e) => {
                if self.state == SessionState::Busy {
                    self.state = SessionState::Ready;
                }
                return Err(e);
            }
        };
        let thread = self.thread.clone().unwrap_or_default();
        let mut text = String::new();
        let mut tokens = TokenCounts::default();
        let mut context_tokens = 0;
        let mut last_error = String::new();
        let mut interrupted: Option<Instant> = None;
        let mut timed_out: Option<&'static str> = None;
        let mut stopped = false;
        loop {
            if interrupted.is_none() && self.stop.swap(false, Ordering::SeqCst) {
                if let Some(rpc) = self.rpc.as_mut() {
                    let _ = rpc.request(
                        "turn/interrupt",
                        json!({"threadId": thread, "turnId": turn_id}),
                    );
                }
                interrupted = Some(Instant::now());
                stopped = true;
            }
            let wait = match interrupted {
                Some(at) => {
                    if at.elapsed() > INTERRUPT_GRACE {
                        self.rpc = None;
                        self.thread = None;
                        self.turns_in_context = 0;
                        self.state = SessionState::Cold;
                        return match timed_out {
                            Some(which) => Err(CoreError::TurnTimeout(which)),
                            None => Ok(TurnResult {
                                text,
                                tokens,
                                context_tokens,
                                cost: Cost::Included,
                                ttft_ms: clock.ttft_ms(),
                                total_ms: clock.total_ms(),
                                stopped: true,
                            }),
                        };
                    }
                    TICK
                }
                None => match clock.wait() {
                    Ok(wait) => wait,
                    Err(which) => {
                        timed_out = Some(which);
                        if let Some(rpc) = self.rpc.as_mut() {
                            let _ = rpc.request(
                                "turn/interrupt",
                                json!({"threadId": thread, "turnId": turn_id}),
                            );
                        }
                        interrupted = Some(Instant::now());
                        continue;
                    }
                },
            };
            let Some(rpc) = self.rpc.as_mut() else {
                return Err(self.lost(String::new()));
            };
            let line = match rpc.process.recv(wait) {
                Recv::Line(line) => line,
                Recv::Timeout => continue,
                Recv::Closed => {
                    let detail = rpc.process.stderr_last_line();
                    return Err(self.lost(detail));
                }
            };
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let Some(method) = message["method"].as_str() else {
                continue; // a reply, for example to turn/interrupt
            };
            if message.get("id").is_some() {
                rpc.decline(&message);
                continue;
            }
            let params = &message["params"];
            // An event of another turn (a late one) never mixes in.
            let event_turn = params["turnId"]
                .as_str()
                .or_else(|| params["turn"]["id"].as_str());
            if event_turn.is_some_and(|t| !turn_id.is_empty() && t != turn_id) {
                continue;
            }
            match method {
                "item/agentMessage/delta" => {
                    if let Some(piece) = params["delta"].as_str() {
                        clock.delta();
                        text.push_str(piece);
                        sink(StreamEvent::TextDelta(piece.to_string()));
                    }
                }
                "thread/tokenUsage/updated" => {
                    let last = &params["tokenUsage"]["last"];
                    let n = |k: &str| last[k].as_u64().unwrap_or(0);
                    context_tokens = n("inputTokens");
                    tokens = TokenCounts {
                        input: n("inputTokens"),
                        cached_input: n("cachedInputTokens"),
                        output: n("outputTokens"),
                        reasoning: n("reasoningOutputTokens"),
                    };
                }
                "error" => {
                    last_error = params["error"]["message"]
                        .as_str()
                        .unwrap_or("error")
                        .to_string();
                }
                "turn/completed" => {
                    self.turns_in_context += 1;
                    self.state = SessionState::Ready;
                    if let Some(which) = timed_out {
                        return Err(CoreError::TurnTimeout(which));
                    }
                    let status = params["turn"]["status"].as_str().unwrap_or("completed");
                    if status == "failed" {
                        let detail = params["turn"]["error"]["message"]
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or(last_error);
                        return Err(CoreError::Cli(format!("Codex error: {detail}")));
                    }
                    return Ok(TurnResult {
                        text,
                        tokens,
                        context_tokens,
                        cost: Cost::Included,
                        ttft_ms: clock.ttft_ms(),
                        total_ms: clock.total_ms(),
                        stopped: stopped || status == "interrupted",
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
        // A new ephemeral thread in the same app-server, at the next warm.
        self.thread = None;
        self.turns_in_context = 0;
        if !matches!(self.state, SessionState::Dead(_)) {
            self.state = SessionState::Cold;
        }
    }

    fn shutdown(&mut self) {
        self.rpc = None;
        self.thread = None;
        self.turns_in_context = 0;
        self.state = SessionState::Cold;
    }

    fn state(&self) -> SessionState {
        self.state.clone()
    }

    fn context_is_new(&self) -> bool {
        self.mode == Mode::Exec || self.turns_in_context == 0
    }

    fn is_live(&self) -> bool {
        self.rpc.is_some()
    }

    fn summarizer(&self) -> Box<dyn Summarize> {
        Box::new(CodexSummarizer {
            path: self.path.clone(),
            model: self.model.clone(),
            limit: self.limits.summary,
            features: self.features.clone(),
            mcp_names: self.mcp_names.clone(),
        })
    }

    fn note(&self) -> Option<String> {
        self.note.clone()
    }

    fn models(&self) -> Vec<String> {
        self.models.clone()
    }
}

/// The stdout lines of a status call that must succeed within `limit` and
/// the time left before `deadline`.
fn status_lines(
    path: &Path,
    args: &[&str],
    limit: Duration,
    deadline: Instant,
) -> Option<Vec<String>> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let left = deadline.saturating_duration_since(Instant::now());
    let output = run_once(
        path,
        &args,
        None,
        SUBSCRIPTION_ENV_DENY,
        None,
        limit.min(left),
        "status",
    )
    .ok()?;
    output.success.then_some(output.lines)
}

/// The feature list and the MCP server names the lock-down flags need. It
/// fails closed: a failed call, a feature list without any risky feature,
/// or an MCP list that is not JSON ends the start.
fn lockdown_inputs(
    path: &Path,
    limit: Duration,
    deadline: Instant,
) -> Result<(Vec<String>, Vec<String>), String> {
    let features = status_lines(path, &["features", "list"], limit, deadline)
        .map(|lines| parse_features(&lines))
        .filter(|f| RISKY_FEATURES.iter().any(|r| f.iter().any(|x| x == r)))
        .ok_or_else(|| "cannot read the Codex features".to_string())?;
    let mcp = status_lines(path, &["mcp", "list", "--json"], limit, deadline)
        .filter(|lines| {
            serde_json::from_str::<Value>(&lines.join("\n"))
                .is_ok_and(|v| v.is_array() || v.get("servers").is_some_and(Value::is_array))
        })
        .ok_or_else(|| "cannot read the Codex MCP servers".to_string())?;
    Ok((features, parse_mcp_names(&mcp)))
}

/// A short-lived second app-server with the same lock-down: one ephemeral
/// thread with the summary prompt, one turn, then the process ends.
struct CodexSummarizer {
    path: PathBuf,
    model: String,
    limit: Duration,
    features: Vec<String>,
    mcp_names: Vec<String>,
}

impl Summarize for CodexSummarizer {
    fn summarize(&self, system: &str, input: &str) -> Result<String, CoreError> {
        let deadline = Instant::now() + self.limit;
        // A summary of a session that never started reads the lock-down
        // inputs itself.
        let (features, mcp_names) = if self.features.is_empty() {
            lockdown_inputs(&self.path, self.limit, deadline).map_err(CoreError::SessionDead)?
        } else {
            (self.features.clone(), self.mcp_names.clone())
        };
        let mut rpc = Rpc::spawn(&self.path, &codex_args(&features, &mcp_names))?;
        let fail = |e: RpcError| match e {
            RpcError::Timeout => CoreError::TurnTimeout("summary"),
            RpcError::Closed(d) => CoreError::Cli(format!("Codex stopped: {d}")),
            RpcError::Error(d) => CoreError::Cli(format!("Codex error: {d}")),
        };
        rpc.call("initialize",
                 json!({"clientInfo": {"name": "blender_copilot", "version": env!("CARGO_PKG_VERSION")}}),
                 deadline)
            .map_err(fail)?;
        rpc.notify("initialized", json!({}))?;
        check_account(
            &rpc.call("account/read", json!({}), deadline)
                .map_err(fail)?,
        )
        .map_err(CoreError::SessionDead)?;
        let cwd = rpc.cwd();
        // The same positive checks as the live session.
        let config = rpc
            .call(
                "config/read",
                json!({"cwd": cwd, "includeLayers": true}),
                deadline,
            )
            .map_err(fail)?;
        check_config(&config, &mcp_names).map_err(CoreError::SessionDead)?;
        check_mcp_status(
            &rpc.call("mcpServerStatus/list", json!({}), deadline)
                .map_err(fail)?,
        )
        .map_err(CoreError::SessionDead)?;
        let thread = rpc
            .call(
                "thread/start",
                thread_params(&cwd, system, &self.model),
                deadline,
            )
            .map_err(fail)?;
        let thread = thread["thread"]["id"].as_str().unwrap_or("").to_string();
        rpc.call(
            "turn/start",
            json!({"threadId": thread, "input": [{"type": "text", "text": redact_env(input)}]}),
            deadline,
        )
        .map_err(fail)?;
        let mut text = String::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(CoreError::TurnTimeout("summary"));
            }
            match rpc.process.recv(left.min(TICK)) {
                Recv::Timeout => {}
                Recv::Closed => return Err(CoreError::Cli("Codex stopped".to_string())),
                Recv::Line(line) => {
                    let Ok(message) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if message.get("id").is_some() && message.get("method").is_some() {
                        rpc.decline(&message);
                        continue;
                    }
                    match message["method"].as_str() {
                        Some("item/agentMessage/delta") => {
                            text.push_str(message["params"]["delta"].as_str().unwrap_or(""));
                        }
                        Some("turn/completed") => return Ok(text.trim().to_string()),
                        _ => {}
                    }
                }
            }
        }
    }
}
