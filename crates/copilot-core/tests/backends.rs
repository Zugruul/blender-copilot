//! Tests of the CLI backends against the fake CLIs in tests/fake_cli: the
//! argument lists, the lock-down and subscription checks, streaming, Stop,
//! the three streaming limits, respawn, Clear and the summary context.
//! No network and no real CLI: each test gives a fake through its path.
#![cfg(unix)]

mod common;

use std::path::Path;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use common::Fake;
use copilot_core::backend::claude_code::{claude_args, ClaudeCodeSession};
use copilot_core::backend::codex::{check_config, codex_args, pick_model, CodexSession};
use copilot_core::backend::process::LineProcess;
use copilot_core::backend::{
    redact, ChatSession, Cost, Limits, SessionState, StreamEvent, TurnInput, TurnResult,
};
use copilot_core::error::CoreError;
use serde_json::json;

const SYSTEM: &str = "You are a Blender tutor. SYSTEMCHECK.";

fn input(question: &str) -> TurnInput {
    TurnInput {
        replay: None,
        question_block: format!("Context: {{}}\nQuestion: {question}"),
    }
}

fn short_limits() -> Limits {
    Limits {
        first_token: Duration::from_millis(1500),
        gap: Duration::from_millis(700),
        total: Duration::from_secs(4),
        ..Limits::default()
    }
}

fn claude(fake: &Fake, limits: Limits) -> ClaudeCodeSession {
    ClaudeCodeSession::new(fake.path.clone(), "haiku", SYSTEM, limits)
}

fn codex(fake: &Fake, model: &str) -> CodexSession {
    CodexSession::new(fake.path.clone(), model, SYSTEM, Limits::default())
}

fn send(s: &mut dyn ChatSession, question: &str) -> (Result<TurnResult, CoreError>, String) {
    let mut deltas = String::new();
    let result = s.send(&input(question), &mut |e| match e {
        StreamEvent::TextDelta(t) => deltas.push_str(&t),
    });
    (result, deltas)
}

// -- Claude Code -------------------------------------------------------------

#[test]
fn claude_args_lock_the_cli_down_and_carry_no_prompt_text() {
    let args = claude_args("haiku", Path::new("/tmp/x/system.txt"));
    assert_eq!(
        args,
        [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--model",
            "haiku",
            "--tools",
            "",
            "--system-prompt-file",
            "/tmp/x/system.txt",
            "--no-session-persistence",
            "--setting-sources",
            "",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--permission-mode",
            "dontAsk",
        ]
    );
    assert!(!args.iter().any(|a| a == "--bare"));
}

#[test]
fn one_claude_process_answers_three_turns_with_deltas_cost_and_tokens() {
    let fake = Fake::new("claude", &[]);
    let mut s = claude(&fake, Limits::default());
    assert_eq!(s.state(), SessionState::Cold);
    let (r1, d1) = send(&mut s, "how do I extrude?");
    let r1 = r1.unwrap();
    assert!(
        r1.text.starts_with("Answer 1 to: how do I extrude?"),
        "{}",
        r1.text
    );
    assert!(d1.contains("Answer 1"), "{d1}");
    assert!(r1.ttft_ms.is_some());
    assert!(!r1.stopped);
    let r2 = send(&mut s, "and in Edit Mode?").0.unwrap();
    assert!(r2.text.starts_with("Answer 2"), "{}", r2.text);
    // The cost of a turn is the change in total_cost_usd.
    match r2.cost {
        Cost::Notional(c) => assert!((c - 0.002).abs() < 1e-9, "{c}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(r2.tokens.input, 620 + 100 + 5);
    assert_eq!(r2.tokens.cached_input, 100);
    assert_eq!(r2.context_tokens, 725);
    send(&mut s, "thanks").0.unwrap();
    assert_eq!(fake.argvs().len(), 1, "one process for all turns");
    let start = &fake.entries()[0];
    assert_eq!(start["cwd_files"], json!(["system.txt"]));
    assert!(!fake.argvs()[0].iter().any(|a| a.contains("SYSTEMCHECK")));
    assert_eq!(s.state(), SessionState::Ready);
}

#[test]
fn claude_init_without_lock_down_or_subscription_ends_the_session() {
    for (mode, reason) in [
        ("api_key", "not on the subscription"),
        ("tools", "not locked down"),
    ] {
        let fake = Fake::new("claude", &["--mode", mode]);
        let mut s = claude(&fake, Limits::default());
        let err = send(&mut s, "hi").0.unwrap_err();
        assert!(
            matches!(&err, CoreError::SessionDead(r) if r.contains(reason)),
            "{mode}: {err:?}"
        );
        assert!(matches!(s.state(), SessionState::Dead(_)), "{mode}");
    }
}

#[test]
fn claude_stop_ends_the_turn_and_the_process_answers_the_next_one() {
    let fake = Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "60", "--gap", "0.05"],
    );
    let mut s = claude(&fake, Limits::default());
    let stop = s.stop_flag();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(400));
        stop.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let r = send(&mut s, "list every bevel option").0.unwrap();
    stopper.join().unwrap();
    assert!(r.stopped);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(r.text.starts_with("part0"), "{}", r.text);
    assert!(fake
        .stdin()
        .iter()
        .any(|m| m["type"] == "control_request" && m["request"]["subtype"] == "interrupt"));
    let next = send(&mut s, "ok").0.unwrap();
    assert!(!next.stopped);
    assert_eq!(fake.argvs().len(), 1);
}

#[test]
fn a_slow_stream_completes_within_the_limits() {
    let fake = Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "8", "--gap", "0.3"],
    );
    let mut s = claude(&fake, short_limits());
    let r = send(&mut s, "slow").0.unwrap();
    assert!(r.text.contains("part7"));
}

#[test]
fn no_first_token_in_time_is_a_timeout() {
    let fake = Fake::new("claude", &["--mode", "slow_start", "--first", "3"]);
    let mut s = claude(&fake, short_limits());
    let started = Instant::now();
    let err = send(&mut s, "hi").0.unwrap_err();
    assert_eq!(err, CoreError::TurnTimeout("first token"));
    assert!(started.elapsed() < Duration::from_millis(2900));
}

#[test]
fn a_stall_after_the_first_delta_is_a_gap_timeout() {
    let fake = Fake::new("claude", &["--mode", "stall"]);
    let mut s = claude(&fake, short_limits());
    let err = send(&mut s, "hi").0.unwrap_err();
    assert_eq!(err, CoreError::TurnTimeout("gap"));
}

#[test]
fn the_total_limit_ends_a_long_stream() {
    let fake = Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "40", "--gap", "0.3"],
    );
    let mut s = claude(&fake, short_limits());
    let started = Instant::now();
    let err = send(&mut s, "hi").0.unwrap_err();
    assert_eq!(err, CoreError::TurnTimeout("total"));
    assert!(started.elapsed() < Duration::from_secs(8));
}

#[test]
fn a_crash_gives_an_error_and_the_next_turn_respawns_with_a_new_context() {
    let fake = Fake::new("claude", &["--mode", "crash"]);
    let mut s = claude(&fake, Limits::default());
    let err = send(&mut s, "hi").0.unwrap_err();
    assert!(matches!(err, CoreError::Cli(_)), "{err:?}");
    assert!(s.context_is_new());
    let _ = send(&mut s, "again");
    assert_eq!(fake.argvs().len(), 2);
}

#[test]
fn an_error_result_is_an_error() {
    let fake = Fake::new("claude", &["--mode", "error_result"]);
    let mut s = claude(&fake, Limits::default());
    assert!(matches!(send(&mut s, "hi").0, Err(CoreError::Cli(_))));
}

#[test]
fn warm_spawns_without_a_question_and_restart_gives_a_new_process() {
    let fake = Fake::new("claude", &[]);
    let mut s = claude(&fake, Limits::default());
    s.warm().unwrap();
    assert_eq!(s.state(), SessionState::Ready);
    assert!(s.context_is_new());
    send(&mut s, "one").0.unwrap();
    assert!(!s.context_is_new());
    s.restart();
    assert!(s.context_is_new());
    let r = send(&mut s, "two").0.unwrap();
    assert!(r.text.starts_with("Answer 1"), "a new context: {}", r.text);
    assert_eq!(fake.argvs().len(), 2);
    assert_eq!(fake.claude_turns().len(), 2);
}

#[test]
fn the_claude_summary_runs_in_a_second_short_lived_process() {
    let fake = Fake::new("claude", &[]);
    let mut s = claude(&fake, Limits::default());
    send(&mut s, "one").0.unwrap();
    let summary = s
        .summarizer()
        .summarize("Summarize SUMPROMPT", "Q: one\nA: two")
        .unwrap();
    assert!(summary.starts_with("SUMMARY"), "{summary}");
    let argvs = fake.argvs();
    assert_eq!(argvs.len(), 2);
    assert!(argvs[1]
        .windows(2)
        .any(|w| w == ["--output-format", "stream-json"]));
    assert!(argvs[1].iter().any(|a| a == "--verbose"));
    assert!(argvs[1].windows(2).any(|w| w == ["--tools", ""]));
    assert!(!fake.claude_turns().iter().any(|t| t.contains("SUMPROMPT")));
}

#[test]
fn a_summary_that_does_not_end_is_a_timeout() {
    let fake = Fake::new("claude", &["--mode", "no_exit"]);
    let s = ClaudeCodeSession::new(
        fake.path.clone(),
        "haiku",
        SYSTEM,
        Limits {
            summary: Duration::from_millis(500),
            ..Limits::default()
        },
    );
    let err = s.summarizer().summarize("Summarize", "x").unwrap_err();
    assert_eq!(err, CoreError::TurnTimeout("summary"));
}

// -- Codex -------------------------------------------------------------------

#[test]
fn codex_args_disable_listed_features_and_each_mcp_server() {
    let features: Vec<String> = ["apps", "hooks", "shell_tool", "web_search_request"]
        .map(String::from)
        .to_vec();
    let names = vec!["aseprite".to_string(), "my.server".to_string()];
    let args = codex_args(&features, &names);
    assert_eq!(args[0], "app-server");
    let disabled: Vec<&str> = args
        .windows(2)
        .filter(|w| w[0] == "--disable")
        .map(|w| w[1].as_str())
        .collect();
    assert_eq!(disabled, ["apps", "hooks", "shell_tool"]);
    for expected in [
        "mcp_servers.aseprite.enabled=false",
        r#"web_search="disabled""#,
        "notify=[]",
        r#"model_provider="openai""#,
    ] {
        assert!(
            args.windows(2).any(|w| w == ["-c", expected]),
            "{expected}: {args:?}"
        );
    }
    // Codex reads a quoted key as part of the name ("invalid transport"), so
    // a name that is not a bare key cannot be turned off here: the MCP status
    // check ends the session when that server runs.
    assert!(!args.iter().any(|a| a.contains("my.server")), "{args:?}");
    assert!(!args
        .iter()
        .any(|a| a.contains('"') && a.starts_with("mcp_servers")));
    assert!(!args.iter().any(|a| a.contains("mcp_servers={}")));
    assert!(!args.iter().any(|a| a.contains("profile")));
}

#[test]
fn the_builtin_chatgpt_url_passes_and_user_endpoints_fail() {
    let names = vec!["aseprite".to_string()];
    let ok = json!({"config": {"model_provider": "openai", "notify": [],
        "mcp_servers": {"aseprite": {"enabled": false}}, "openai_base_url": null,
        "chatgpt_base_url": "https://chatgpt.com/backend-api/"}, "origins": {}});
    assert_eq!(check_config(&ok, &names), Ok(()));
    let mut user_url = ok.clone();
    user_url["origins"]["chatgpt_base_url"] = json!({"name": {"type": "user"}});
    assert_eq!(
        check_config(&user_url, &names),
        Err("custom endpoint in config.toml (chatgpt_base_url)".to_string())
    );
    let mut other_host = ok.clone();
    other_host["config"]["chatgpt_base_url"] = json!("https://proxy.example.com/");
    assert!(check_config(&other_host, &names).is_err());
    let mut base = ok.clone();
    base["config"]["openai_base_url"] = json!("https://proxy.example.com/v1");
    assert!(check_config(&base, &names)
        .unwrap_err()
        .contains("openai_base_url"));
    let mut provider = ok.clone();
    provider["config"]["model_provider"] = json!("ollama");
    assert!(check_config(&provider, &names).is_err());
    let mut notify = ok.clone();
    notify["config"]["notify"] = json!(["say"]);
    assert!(check_config(&notify, &names).is_err());
    let mut mcp = ok.clone();
    mcp["config"]["mcp_servers"]["aseprite"]["enabled"] = json!(true);
    assert!(check_config(&mcp, &names).is_err());
    // Plan 2.1: notify must be [] (null is not off).
    let mut notify_null = ok.clone();
    notify_null["config"]["notify"] = json!(null);
    assert!(check_config(&notify_null, &names)
        .unwrap_err()
        .contains("notify"));
    // Only model_providers.openai from a user file is an endpoint.
    let mut ollama = ok.clone();
    ollama["config"]["model_providers"] = json!({"ollama": {"base_url": "http://x"}});
    ollama["origins"]["model_providers.ollama.base_url"] = json!({"name": {"type": "user"}});
    assert_eq!(check_config(&ollama, &names), Ok(()));
    // A server whose name is not a bare key cannot be turned off by -c: it
    // is left to the MCP status check.
    let both = vec!["aseprite".to_string(), "my.server".to_string()];
    let mut dotted = ok.clone();
    dotted["config"]["mcp_servers"]["my.server"] = json!({"enabled": true});
    assert_eq!(check_config(&dotted, &both), Ok(()));
    // Every bare-key server of config/read counts, also one that `mcp list`
    // did not name.
    let mut extra = ok;
    extra["config"]["mcp_servers"]["extra"] = json!({"enabled": true});
    assert!(check_config(&extra, &names).unwrap_err().contains("extra"));
}

#[test]
fn the_codex_model_falls_back_to_the_model_list() {
    let list = vec![("gpt-5.6-luna".to_string(), true)];
    let (model, note) = pick_model("gpt-6-luna", &list);
    assert_eq!(model, "gpt-5.6-luna");
    assert_eq!(
        note.as_deref(),
        Some("gpt-6-luna is not available here; using gpt-5.6-luna")
    );
    let both = vec![
        ("gpt-6.1-terra".to_string(), true),
        ("gpt-6-luna".to_string(), false),
    ];
    assert_eq!(pick_model("", &both), ("gpt-6-luna".to_string(), None));
    assert_eq!(
        pick_model("gpt-6.1-terra", &both),
        ("gpt-6.1-terra".to_string(), None)
    );
    let other = vec![("o9".to_string(), false), ("o10".to_string(), true)];
    assert_eq!(pick_model("", &other).0, "o10");
}

#[test]
fn a_codex_session_starts_a_locked_ephemeral_thread_and_streams_turns() {
    let fake = Fake::new("codex", &[]);
    let mut s = codex(&fake, "gpt-6-luna");
    s.warm().unwrap();
    assert_eq!(s.state(), SessionState::Ready);
    assert_eq!(s.model(), "gpt-6-luna");
    let (r, deltas) = send(&mut s, "how do I bevel?");
    let r = r.unwrap();
    assert!(
        r.text.starts_with("Answer 1 to: how do I bevel?"),
        "{}",
        r.text
    );
    assert!(deltas.contains("Answer 1"));
    assert_eq!(r.cost, Cost::Included);
    assert_eq!(r.context_tokens, 5100);
    let r2 = send(&mut s, "and the width?").0.unwrap();
    assert!(r2.text.starts_with("Answer 2"));
    let start = &fake.calls("thread/start")[0]["params"];
    assert_eq!(start["ephemeral"], true);
    assert_eq!(start["sandbox"], "read-only");
    assert_eq!(start["approvalPolicy"], "never");
    assert_eq!(start["baseInstructions"], SYSTEM);
    assert_eq!(start["model"], "gpt-6-luna");
    let turn = &fake.calls("turn/start")[0]["params"];
    assert_eq!(turn["effort"], "low");
    // Status calls ran before the spawn; then one app-server.
    let argvs = fake.argvs();
    assert!(argvs.iter().any(|a| a[..2] == ["features", "list"]));
    assert!(argvs.iter().any(|a| a[..2] == ["mcp", "list"]));
    assert_eq!(argvs.iter().filter(|a| a[0] == "app-server").count(), 1);
    let app = argvs.iter().find(|a| a[0] == "app-server").unwrap();
    assert!(app
        .windows(2)
        .any(|w| w == ["-c", "mcp_servers.aseprite.enabled=false"]));
}

#[test]
fn each_codex_check_ends_the_session_with_its_reason() {
    for (mode, reason) in [
        ("features_fail", "cannot read the Codex features"),
        ("mcp_fail", "cannot read the Codex MCP servers"),
        ("mcp_bad_shape", "cannot read the Codex MCP servers"),
        ("status_no_list", "cannot read the Codex MCP server status"),
        ("dotted_running", "MCP server my.server"),
        ("notify_null", "notify"),
        ("api_key", "not on the subscription"),
        ("signed_out", "not signed in"),
        ("mcp_running", "MCP server"),
        ("user_chatgpt_url", "custom endpoint in config.toml"),
        ("openai_base_url", "custom endpoint in config.toml"),
        ("user_providers", "custom endpoint in config.toml"),
    ] {
        let fake = Fake::new("codex", &["--mode", mode]);
        let mut s = codex(&fake, "gpt-6-luna");
        let err = s.warm().unwrap_err();
        assert!(
            matches!(&err, CoreError::SessionDead(r) if r.contains(reason)),
            "{mode}: {err:?}"
        );
        assert!(matches!(s.state(), SessionState::Dead(_)), "{mode}");
        assert!(fake.calls("thread/start").is_empty(), "{mode}");
    }
}

#[test]
fn a_missing_model_falls_back_to_the_model_list_default() {
    let fake = Fake::new("codex", &["--mode", "no_luna"]);
    let mut s = codex(&fake, "gpt-6-luna");
    s.warm().unwrap();
    assert_eq!(s.model(), "gpt-5.6-luna");
    assert_eq!(
        s.note().as_deref(),
        Some("gpt-6-luna is not available here; using gpt-5.6-luna")
    );
    assert_eq!(
        fake.calls("thread/start")[0]["params"]["model"],
        "gpt-5.6-luna"
    );
}

#[test]
fn an_effort_error_drops_the_field_for_the_session() {
    let fake = Fake::new("codex", &["--mode", "effort_error"]);
    let mut s = codex(&fake, "gpt-6-luna");
    let r = send(&mut s, "one").0.unwrap();
    assert!(r.text.starts_with("Answer 1"));
    send(&mut s, "two").0.unwrap();
    let turns = fake.calls("turn/start");
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0]["params"]["effort"], "low");
    assert!(turns[1]["params"].get("effort").is_none());
    assert!(turns[2]["params"].get("effort").is_none());
}

#[test]
fn a_server_approval_request_is_declined_at_once() {
    let fake = Fake::new("codex", &["--mode", "approval"]);
    let mut s = codex(&fake, "gpt-6-luna");
    send(&mut s, "one").0.unwrap();
    assert!(fake
        .stdin()
        .iter()
        .any(|m| m["id"] == "srv1" && m["result"]["decision"] == "decline"));
}

#[test]
fn codex_stop_interrupts_the_turn() {
    let fake = Fake::new(
        "codex",
        &["--mode", "slow_stream", "--deltas", "60", "--gap", "0.05"],
    );
    let mut s = codex(&fake, "gpt-6-luna");
    s.warm().unwrap();
    let stop = s.stop_flag();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(400));
        stop.store(true, Ordering::SeqCst);
    });
    let r = send(&mut s, "long").0.unwrap();
    stopper.join().unwrap();
    assert!(r.stopped);
    assert!(!fake.calls("turn/interrupt").is_empty());
    assert!(send(&mut s, "next").0.unwrap().text.contains("Answer 2"));
}

#[test]
fn codex_gap_timeout_interrupts_the_turn() {
    let fake = Fake::new("codex", &["--mode", "stall"]);
    let mut s = CodexSession::new(fake.path.clone(), "gpt-6-luna", SYSTEM, short_limits());
    assert_eq!(
        send(&mut s, "hi").0.unwrap_err(),
        CoreError::TurnTimeout("gap")
    );
    assert!(!fake.calls("turn/interrupt").is_empty());
}

#[test]
fn clear_starts_a_new_thread_in_the_same_app_server() {
    let fake = Fake::new("codex", &[]);
    let mut s = codex(&fake, "gpt-6-luna");
    send(&mut s, "one").0.unwrap();
    assert!(!s.context_is_new());
    s.restart();
    assert!(s.context_is_new());
    let r = send(&mut s, "two").0.unwrap();
    assert!(r.text.starts_with("Answer 1"), "{}", r.text);
    assert_eq!(fake.calls("thread/start").len(), 2);
    let servers = fake.argvs().iter().filter(|a| a[0] == "app-server").count();
    assert_eq!(servers, 1);
}

#[test]
fn a_codex_crash_respawns_with_a_new_context() {
    let fake = Fake::new("codex", &["--mode", "crash"]);
    let mut s = codex(&fake, "gpt-6-luna");
    assert!(send(&mut s, "one").0.is_err());
    assert!(s.context_is_new());
    // The next turn starts a new app-server (the fake crashes again).
    assert!(send(&mut s, "two").0.is_err());
    let servers = fake.argvs().iter().filter(|a| a[0] == "app-server").count();
    assert_eq!(servers, 2);
}

#[test]
fn a_failed_handshake_falls_back_to_codex_exec_without_streaming() {
    let fake = Fake::new("codex", &["--mode", "handshake_fail"]);
    let mut s = codex(&fake, "gpt-6-luna");
    s.warm().unwrap();
    assert!(s.is_exec());
    let r = send(&mut s, "how do I bevel?").0.unwrap();
    assert!(
        r.text.starts_with("Exec answer to: how do I bevel?"),
        "{}",
        r.text
    );
    assert_eq!(r.tokens.input, 15140);
    assert!(s.context_is_new(), "exec has no live context");
    let exec = fake.argvs().into_iter().find(|a| a[0] == "exec").unwrap();
    for flag in [
        "--json",
        "--ephemeral",
        "--ignore-user-config",
        "--skip-git-repo-check",
    ] {
        assert!(exec.iter().any(|a| a == flag), "{flag}: {exec:?}");
    }
    assert!(exec.windows(2).any(|w| w == ["-s", "read-only"]));
    assert!(exec.windows(2).any(|w| w == ["-m", "gpt-6-luna"]));
}

#[test]
fn the_codex_summary_runs_in_a_second_short_lived_app_server() {
    let fake = Fake::new("codex", &[]);
    let mut s = codex(&fake, "gpt-6-luna");
    send(&mut s, "one").0.unwrap();
    let summary = s
        .summarizer()
        .summarize("Summarize SUMPROMPT", "Q: one\nA: two")
        .unwrap();
    assert!(summary.starts_with("SUMMARY"), "{summary}");
    let servers = fake.argvs().iter().filter(|a| a[0] == "app-server").count();
    assert_eq!(servers, 2);
    assert!(!fake.codex_turns()[0].contains("SUMPROMPT"));
}

#[test]
fn a_dotted_mcp_server_that_does_not_run_passes() {
    let fake = Fake::new("codex", &["--mode", "other_provider"]);
    let mut s = codex(&fake, "gpt-6-luna");
    s.warm().unwrap();
    assert!(!s.is_exec());
    let r = send(&mut s, "one").0.unwrap();
    assert!(r.text.starts_with("Answer 1"), "{}", r.text);
}

#[test]
fn the_exec_fallback_needs_the_subscription_login() {
    let fake = Fake::new("codex", &["--mode", "handshake_fail,api_login"]);
    let mut s = codex(&fake, "gpt-6-luna");
    let err = s.warm().unwrap_err();
    assert!(
        matches!(&err, CoreError::SessionDead(r) if r.contains("not on the subscription")),
        "{err:?}"
    );
    assert!(!fake.argvs().iter().any(|a| a[0] == "exec"));
}

#[test]
fn stop_ends_a_codex_exec_turn() {
    let fake = Fake::new("codex", &["--mode", "handshake_fail,slow_exec"]);
    let mut s = codex(&fake, "gpt-6-luna");
    s.warm().unwrap();
    let stop = s.stop_flag();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(400));
        stop.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let r = send(&mut s, "long").0.unwrap();
    stopper.join().unwrap();
    assert!(r.stopped);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_slow_codex_start_is_a_timeout_and_the_next_start_works() {
    let fake = Fake::new("codex", &["--mode", "slow_once", "--warm", "2"]);
    let limits = Limits {
        warm: Duration::from_millis(800),
        ..Limits::default()
    };
    let mut s = CodexSession::new(fake.path.clone(), "gpt-6-luna", SYSTEM, limits);
    let err = s.warm().unwrap_err();
    assert_eq!(err, CoreError::TurnTimeout("warm"));
    assert!(
        !matches!(s.state(), SessionState::Dead(_)),
        "{:?}",
        s.state()
    );
    let r = send(&mut s, "one").0.unwrap();
    assert!(r.text.starts_with("Answer 1"), "{}", r.text);
}

#[test]
fn a_late_turn_start_reply_never_mixes_into_the_next_turn() {
    let fake = Fake::new(
        "codex",
        &["--mode", "slow_turn_start", "--turn-delay", "1.5"],
    );
    let limits = Limits {
        first_token: Duration::from_millis(600),
        ..Limits::default()
    };
    let mut s = CodexSession::new(fake.path.clone(), "gpt-6-luna", SYSTEM, limits);
    assert_eq!(
        send(&mut s, "first").0.unwrap_err(),
        CoreError::TurnTimeout("first token")
    );
    thread::sleep(Duration::from_millis(1500));
    let (r, deltas) = send(&mut s, "second");
    let r = r.unwrap();
    assert!(r.text.contains("second"), "{}", r.text);
    assert!(!deltas.contains("first"), "{deltas}");
    assert!(s.context_is_new() || r.text.starts_with("Answer 1"));
}

#[test]
fn the_codex_summary_runs_the_same_config_checks() {
    let fake = Fake::new("codex", &["--mode", "user_chatgpt_url"]);
    let s = codex(&fake, "gpt-6-luna");
    let err = s.summarizer().summarize("Summarize", "x").unwrap_err();
    assert!(
        matches!(&err, CoreError::SessionDead(r) if r.contains("custom endpoint")),
        "{err:?}"
    );
}

#[test]
fn a_claude_turn_without_an_init_line_ends_the_session() {
    let fake = Fake::new("claude", &["--mode", "no_init"]);
    let mut s = claude(&fake, Limits::default());
    let err = send(&mut s, "one").0.unwrap_err();
    assert!(
        matches!(&err, CoreError::SessionDead(r) if r.contains("init")),
        "{err:?}"
    );
}

#[test]
fn the_claude_summary_checks_its_init_line() {
    let fake = Fake::new("claude", &["--mode", "summary_api_key"]);
    let s = claude(&fake, Limits::default());
    let err = s.summarizer().summarize("Summarize", "x").unwrap_err();
    assert!(matches!(err, CoreError::SessionDead(_)), "{err:?}");
}

#[test]
fn a_timed_out_claude_turn_keeps_its_cost_for_the_next_turn() {
    let fake = Fake::new("claude", &["--mode", "slow_start", "--first", "1.2"]);
    let limits = Limits {
        first_token: Duration::from_millis(500),
        ..Limits::default()
    };
    let mut s = claude(&fake, limits);
    assert!(send(&mut s, "one").0.is_err());
    // The fake answers after the interrupt with total_cost_usd 0.002; when
    // the process stays, the next turn's cost holds both turns (0.004).
    if s.is_live() {
        let r = send(&mut s, "two").0;
        if let Ok(r) = r {
            assert!((r.cost.usd() - 0.004).abs() < 1e-9, "{:?}", r.cost);
        }
    }
}

// -- Process wrapper and redactor --------------------------------------------

#[test]
fn a_token_cut_at_the_start_of_the_stderr_ring_is_dropped() {
    let dir = common::tempdir("stderr-cut");
    let script = dir.join("noisy.py");
    // The ring keeps the last 4096 bytes. The token starts 4098 bytes before
    // the end, so the ring starts 2 bytes into it.
    std::fs::write(
        &script,
        "import sys\ntoken = 'sk-ant-oat01-' + 'A' * 40\nrest = ' tail\\n' + 'z' * 100 + '\\nlast line\\n'\nfill = 'y' * (4098 - len(token) - len(rest))\nsys.stderr.write('x' * 500 + '\\n' + token + rest[:6] + fill + rest[6:])\n",
    )
    .unwrap();
    let mut p = LineProcess::spawn(
        Path::new("python3"),
        &[script.display().to_string()],
        None,
        &[],
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while p.is_alive() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(100));
    let tail = p.stderr_tail();
    assert!(tail.contains("last line"), "{tail}");
    assert!(
        !tail.contains("AAAAAAAAAA"),
        "{}",
        &tail[..80.min(tail.len())]
    );
}

#[test]
fn stderr_is_kept_short_and_masked() {
    let dir = common::tempdir("stderr");
    let script = dir.join("noisy.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'token sk-ant-abcdefghijklmnop failed' >&2\nexit 1\n",
    )
    .unwrap();
    let mut p = LineProcess::spawn(
        Path::new("/bin/sh"),
        &[script.display().to_string()],
        None,
        &[],
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while p.is_alive() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(100));
    let tail = p.stderr_tail();
    assert!(tail.contains("failed"), "{tail}");
    assert!(!tail.contains("abcdefghijklmnop"), "{tail}");
}

#[test]
fn stderr_keeps_at_most_4_kib() {
    let mut p = LineProcess::spawn(
        Path::new("python3"),
        &[
            "-c".to_string(),
            "import sys\nfor i in range(400): sys.stderr.write('line %04d xxxxxxxxxx\\n' % i)\n"
                .to_string(),
        ],
        None,
        &[],
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while p.is_alive() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(100));
    let tail = p.stderr_tail();
    assert!(tail.len() <= 4096, "{}", tail.len());
    assert!(tail.ends_with("line 0399 xxxxxxxxxx\n"), "{tail}");
    assert!(!tail.contains("line 0000"), "{tail}");
}

#[test]
fn the_redactor_masks_keys_tokens_and_secrets() {
    let text = "use sk-ant-api03-abcdefghij and sk-proj-abcdefghij1234 and \
                xai-abcdefghijklmn, header Bearer abcdefghijklmnop, \
                MY_API_KEY=supersecret1 OTHER_TOKEN=tok12345678 DB_SECRET=s3cr3tvalue \
                and the value hunter2hunter2";
    let out = redact(text, &["hunter2hunter2".to_string()]);
    for secret in [
        "abcdefghij",
        "abcdefghij1234",
        "abcdefghijklmn",
        "abcdefghijklmnop",
        "supersecret1",
        "tok12345678",
        "s3cr3tvalue",
        "hunter2hunter2",
    ] {
        assert!(!out.contains(secret), "{secret} in {out}");
    }
    assert!(out.contains("MY_API_KEY=[redacted]"), "{out}");
    assert!(out.contains("use [redacted]"), "{out}");
    assert_eq!(
        redact("press Ctrl+B to bevel", &[]),
        "press Ctrl+B to bevel"
    );
}

#[test]
fn a_failed_auth_status_call_is_an_error_not_signed_out() {
    use copilot_core::backend::cli::cli_status;
    use copilot_core::backend::CliKind;
    let fake = Fake::new("claude", &["--mode", "auth_hang"]);
    let status = cli_status(
        CliKind::Claude,
        Some(&fake.path),
        Duration::from_millis(800),
    );
    assert!(status.found);
    assert!(status.text.starts_with("error:"), "{}", status.text);
    assert!(status.problem.is_some());
    assert!(!status.text.contains("not signed in"), "{}", status.text);
}
