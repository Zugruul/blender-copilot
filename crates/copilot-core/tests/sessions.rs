//! Tests of the session pool against the fake CLIs: the usable gate, Auto,
//! one session per model, the ask queue, the seen mark, Stop, Clear, the
//! idle close and the pool limit, and auto-compact. Each test asserts what
//! the fake CLI got on stdin.
#![cfg(unix)]

mod common;

use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use common::Fake;
use copilot_core::backend::cli::CliEnv;
use copilot_core::llm::KeySource;
use copilot_core::protocol::{dispatch, Dispatch, LlmJob, Response};
use copilot_core::session::{compaction_due, Session};
use serde_json::{json, Value};

fn session(keys: KeySource) -> Session {
    Session::new(keys).with_cli_env(CliEnv::none())
}

fn no_key() -> Session {
    session(KeySource::Fixed(None))
}

/// Sends configure; it is a task (the CLI status calls run off the main
/// loop). Runs the task; returns the configured line.
fn configure(s: &Session, settings: Value) -> Value {
    configure_lines(s, settings)
        .into_iter()
        .find(|l| l["type"] == "configured")
        .expect("no configured line")
}

/// Every line of a configure: a status line with the CLIs, then configured.
fn configure_lines(s: &Session, settings: Value) -> Vec<Value> {
    let line = json!({"type": "configure", "id": 1, "sessions": settings}).to_string();
    match dispatch(s, &line) {
        Dispatch::Task(task) => {
            let mut out = Vec::new();
            s.run_task(task, &mut |r| out.push(to_value(r)));
            out
        }
        other => panic!("configure must be a task: {other:?}"),
    }
}

fn claude_cfg(fake: &Fake) -> Value {
    json!({"claude_path": fake.path, "anthropic_access": "cli",
           "limits_ms": {"first_token": 2000, "gap": 1500, "total": 8000}})
}

fn ask_line(id: u64, question: &str, provider: &str, access: &str) -> String {
    json!({"v": 2, "id": id, "type": "ask", "question": question,
           "context": {"mode": "OBJECT", "active_object": {"name": "Cube", "type": "MESH"}},
           "llm": {"provider": provider, "access": access}})
    .to_string()
}

fn claude_ask(id: u64, question: &str) -> String {
    ask_line(id, question, "anthropic", "cli")
}

fn to_value(r: Response) -> Value {
    serde_json::to_value(r).unwrap()
}

fn reply(d: Dispatch) -> Value {
    match d {
        Dispatch::Reply(r) => to_value(r),
        other => panic!("expected a reply, got {other:?}"),
    }
}

fn job(d: Dispatch) -> LlmJob {
    match d {
        Dispatch::Llm(job) => job,
        other => panic!("expected an LLM job, got {other:?}"),
    }
}

/// Dispatches a line and runs a CLI job to its end; every line written.
fn run(s: &Session, line: &str) -> Vec<Value> {
    match dispatch(s, line) {
        Dispatch::Reply(r) => vec![to_value(r)],
        Dispatch::Llm(job) => {
            assert!(job.cli, "expected a CLI job");
            let mut out = Vec::new();
            s.run_cli(job, &mut |r| out.push(to_value(r)));
            out
        }
        Dispatch::Task(task) => {
            let mut out = Vec::new();
            s.run_task(task, &mut |r| out.push(to_value(r)));
            out
        }
        other => panic!("{other:?}"),
    }
}

fn answer(lines: &[Value]) -> Value {
    lines
        .iter()
        .rev()
        .find(|l| l["type"] == "answer")
        .cloned()
        .unwrap_or_else(|| panic!("no answer in {lines:?}"))
}

/// Runs a dispatched CLI job on a thread; its lines go to `tx` with its id.
fn spawn_job(
    s: &Arc<Session>,
    job: LlmJob,
    tx: &mpsc::Sender<(u64, Value)>,
) -> thread::JoinHandle<()> {
    let s = Arc::clone(s);
    let tx = tx.clone();
    let id = job.id;
    thread::spawn(move || {
        s.run_cli(job, &mut |r| {
            let _ = tx.send((id, to_value(r)));
        });
    })
}

fn wait_for(
    rx: &mpsc::Receiver<(u64, Value)>,
    seen: &mut Vec<(u64, Value)>,
    pred: impl Fn(&(u64, Value)) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !seen.iter().any(&pred) {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out; seen {seen:?}");
        if let Ok(item) = rx.recv_timeout(left) {
            seen.push(item);
        }
    }
}

fn final_of(seen: &[(u64, Value)], id: u64) -> Value {
    seen.iter()
        .find(|(i, v)| *i == id && v["type"] == "answer")
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| panic!("no answer for {id}: {seen:?}"))
}

fn sessions(s: &Session) -> Vec<Value> {
    let v = reply(dispatch(s, r#"{"type":"session_list","id":90}"#));
    v["sessions"].as_array().unwrap().clone()
}

// -- The usable gate and Auto ------------------------------------------------

#[test]
fn subscription_access_with_no_api_key_answers_through_the_cli() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    let lines = run(&s, &claude_ask(1, "zzq one"));
    let deltas: Vec<&Value> = lines
        .iter()
        .filter(|l| l["type"] == "answer_delta")
        .collect();
    assert!(!deltas.is_empty(), "{lines:?}");
    assert!(deltas.iter().all(|d| d["id"] == 1 && d["session"] == "s1"));
    let a = answer(&lines);
    assert_eq!(a["source"], "llm");
    assert!(
        a["text"]
            .as_str()
            .unwrap()
            .starts_with("Answer 1 to: zzq one"),
        "{a}"
    );
    assert_eq!(a["session"], "s1");
    assert_eq!(a["usage"]["access"], "cli");
    assert_eq!(a["usage"]["cost_kind"], "notional");
    assert!(a["usage"]["ttft_ms"].as_f64().is_some());
    assert_eq!(a["memory"]["turns"], 1);
    // The highlight line never reaches a delta.
    let streamed: String = deltas.iter().map(|d| d["text"].as_str().unwrap()).collect();
    assert!(!streamed.contains("highlight"), "{streamed}");
}

#[test]
fn a_follow_up_skips_the_router_for_a_usable_cli_session() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    run(&s, &claude_ask(1, "zzq one"));
    let a = answer(&run(&s, &claude_ask(2, "and how do I extrude?")));
    assert_eq!(a["source"], "llm", "{a}");
    assert_eq!(fake.claude_turns().len(), 2);
}

#[test]
fn a_signed_out_or_missing_cli_gives_the_cli_form_and_the_router_still_answers() {
    let fake = Fake::new("claude", &["--mode", "signed_out"]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    let v = reply(dispatch(&s, &claude_ask(1, "zzq one")));
    assert_eq!(v["code"], "cli_signed_out");
    assert!(
        v["text"]
            .as_str()
            .unwrap()
            .contains("Claude Code is not signed in"),
        "{v}"
    );
    let v = reply(dispatch(&s, &claude_ask(2, "how do I extrude?")));
    assert_eq!(v["source"], "router");
    assert!(fake.claude_turns().is_empty());

    let missing = no_key();
    configure(
        &missing,
        json!({"claude_path": "/nonexistent/claude", "anthropic_access": "cli"}),
    );
    let v = reply(dispatch(&missing, &claude_ask(1, "zzq one")));
    assert_eq!(v["code"], "cli_missing");
    assert!(
        v["text"]
            .as_str()
            .unwrap()
            .contains("Claude Code was not found"),
        "{v}"
    );
}

#[test]
fn auto_resolves_to_the_key_then_the_signed_in_cli_then_the_key() {
    let fake = Fake::new("claude", &[]);
    let with_key = session(KeySource::Fixed(Some("k".into())));
    let v = configure(
        &with_key,
        json!({"claude_path": fake.path, "anthropic_access": "auto"}),
    );
    let anthropic = |v: &Value| {
        v["access"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["provider"] == "anthropic")
            .unwrap()
            .clone()
    };
    assert_eq!(anthropic(&v)["resolved"], "api");
    let j = job(dispatch(
        &with_key,
        &ask_line(1, "zzq one", "anthropic", "auto"),
    ));
    assert!(!j.cli);

    let s = no_key();
    let v = configure(
        &s,
        json!({"claude_path": fake.path, "anthropic_access": "auto"}),
    );
    assert_eq!(anthropic(&v)["resolved"], "cli");
    assert_eq!(anthropic(&v)["label"], "Auto: Subscription (Claude Code)");
    let j = job(dispatch(&s, &ask_line(1, "zzq one", "anthropic", "auto")));
    assert!(j.cli);

    let out = Fake::new("claude", &["--mode", "signed_out"]);
    let s = no_key();
    let v = configure(
        &s,
        json!({"claude_path": out.path, "anthropic_access": "auto"}),
    );
    assert_eq!(anthropic(&v)["resolved"], "api");
    let v = reply(dispatch(&s, &ask_line(1, "zzq one", "anthropic", "auto")));
    assert_eq!(v["code"], "missing_key");
}

#[test]
fn session_open_returns_the_existing_session_for_a_taken_key() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    let open = r#"{"type":"session_open","id":5,"backend":{"provider":"anthropic","access":"cli"},"model":"haiku","warm":false}"#;
    let first = reply(dispatch(&s, open));
    assert_eq!(first["type"], "session");
    assert_eq!(first["session"], "s1");
    assert_eq!(first["existing"], false);
    assert_eq!(first["label"], "Claude Code · haiku");
    let again = reply(dispatch(&s, open));
    assert_eq!(again["session"], "s1");
    assert_eq!(again["existing"], true);
    let api = reply(dispatch(
        &s,
        r#"{"type":"session_open","id":6,"backend":{"provider":"anthropic","access":"api"},"model":"claude-haiku-5-5"}"#,
    ));
    assert_eq!(api["session"], "s2");
    assert_eq!(api["label"], "Anthropic API · claude-haiku-5-5");
    assert_eq!(api["state"], "dead");
    assert!(api["reason"]
        .as_str()
        .unwrap()
        .contains("ANTHROPIC_API_KEY"));
    assert_eq!(sessions(&s).len(), 2);
}

#[test]
fn an_ask_naming_a_session_uses_it() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    reply(dispatch(
        &s,
        r#"{"type":"session_open","id":5,"backend":{"provider":"anthropic","access":"cli"},"model":"sonnet"}"#,
    ));
    let line = json!({"v": 2, "id": 7, "type": "ask", "question": "zzq one",
                      "context": {}, "session": "s1"})
    .to_string();
    let a = answer(&run(&s, &line));
    assert_eq!(a["session"], "s1");
    assert!(fake.sessions()[0]
        .windows(2)
        .any(|w| w == ["--model", "sonnet"]));
    let bad = json!({"v": 2, "id": 8, "type": "ask", "question": "zzq", "session": "s9"});
    let v = reply(dispatch(&s, &bad.to_string()));
    assert_eq!(v["code"], "bad_request");
}

// -- The ask queue -----------------------------------------------------------

fn slow_claude() -> Fake {
    Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "8", "--gap", "0.15"],
    )
}

#[test]
fn two_asks_to_one_session_run_in_order_without_mixing() {
    let fake = slow_claude();
    let s = Arc::new(no_key());
    configure(&s, claude_cfg(&fake));
    let (tx, rx) = mpsc::channel();
    let j1 = job(dispatch(&s, &claude_ask(1, "zzq one")));
    let j2 = job(dispatch(&s, &claude_ask(2, "zzq two")));
    let h1 = spawn_job(&s, j1, &tx);
    let h2 = spawn_job(&s, j2, &tx);
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| *i == 2 && v["type"] == "answer");
    h1.join().unwrap();
    h2.join().unwrap();
    let queued: Vec<&Value> = seen
        .iter()
        .filter(|(_, v)| v["type"] == "queued")
        .map(|(_, v)| v)
        .collect();
    assert_eq!(queued.len(), 1, "{seen:?}");
    assert_eq!(queued[0]["id"], 2);
    assert_eq!(queued[0]["position"], 1);
    assert_eq!(queued[0]["session"], "s1");
    let first_answer = seen
        .iter()
        .position(|(i, v)| *i == 1 && v["type"] == "answer")
        .unwrap();
    let first_delta_2 = seen
        .iter()
        .position(|(i, v)| *i == 2 && v["type"] == "answer_delta")
        .unwrap();
    assert!(first_answer < first_delta_2, "no mixed deltas: {seen:?}");
    // The fake got the second question only after its first result.
    let entries = fake.entries();
    let result_1 = entries.iter().position(|e| e["sent_result"] == 1).unwrap();
    let user_2 = entries
        .iter()
        .position(|e| e["stdin"].as_str().is_some_and(|l| l.contains("zzq two")))
        .unwrap();
    assert!(result_1 < user_2);
    // The live context holds the first answer: no History block.
    let turns = fake.claude_turns();
    assert!(!turns[1].contains("History:"), "{}", turns[1]);
}

#[test]
fn a_router_turn_between_two_queued_asks_is_the_only_replay() {
    let fake = slow_claude();
    let s = Arc::new(no_key());
    configure(&s, claude_cfg(&fake));
    let (tx, rx) = mpsc::channel();
    let j1 = job(dispatch(&s, &claude_ask(1, "zzq one")));
    let router = reply(dispatch(&s, &claude_ask(2, "how do I extrude?")));
    assert_eq!(router["source"], "router", "a router answer comes at once");
    let j3 = job(dispatch(&s, &claude_ask(3, "zzq three")));
    let h1 = spawn_job(&s, j1, &tx);
    let h3 = spawn_job(&s, j3, &tx);
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| *i == 3 && v["type"] == "answer");
    h1.join().unwrap();
    h3.join().unwrap();
    let turns = fake.claude_turns();
    assert!(!turns[0].contains("History:"));
    let third = &turns[1];
    assert!(third.contains("History:"), "{third}");
    assert!(third.contains("how do I extrude?"), "{third}");
    assert!(
        !third.contains("zzq one"),
        "the first ask is in the live context: {third}"
    );
}

#[test]
fn stop_on_a_queued_ask_removes_it_and_stop_on_the_running_turn_starts_the_next() {
    let fake = Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "60", "--gap", "0.05"],
    );
    let s = Arc::new(no_key());
    configure(&s, claude_cfg(&fake));
    let (tx, rx) = mpsc::channel();
    let j1 = job(dispatch(&s, &claude_ask(1, "zzq one")));
    let j2 = job(dispatch(&s, &claude_ask(2, "zzq two")));
    let j3 = job(dispatch(&s, &claude_ask(3, "zzq three")));
    let hs = vec![
        spawn_job(&s, j1, &tx),
        spawn_job(&s, j2, &tx),
        spawn_job(&s, j3, &tx),
    ];
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| {
        *i == 1 && v["type"] == "answer_delta"
    });
    let v = reply(dispatch(&s, r#"{"type":"stop","id":20,"ask":2}"#));
    assert_eq!(v["type"], "stopping");
    assert_eq!(v["found"], true);
    wait_for(&rx, &mut seen, |(i, v)| *i == 2 && v["type"] == "answer");
    let a2 = final_of(&seen, 2);
    assert_eq!(a2["stopped"], true);
    assert_eq!(a2["text"], "");
    reply(dispatch(&s, r#"{"type":"stop","id":21,"ask":1}"#));
    wait_for(&rx, &mut seen, |(i, v)| *i == 3 && v["type"] == "answer");
    for h in hs {
        h.join().unwrap();
    }
    assert_eq!(final_of(&seen, 1)["stopped"], true);
    assert_eq!(final_of(&seen, 3)["source"], "llm");
    let turns = fake.claude_turns();
    assert_eq!(
        turns.len(),
        2,
        "the stopped queued ask never reached the fake"
    );
    assert!(!turns.iter().any(|t| t.contains("zzq two")));
}

#[test]
fn an_ask_queued_behind_a_long_stream_does_not_time_out() {
    let fake = Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "12", "--gap", "0.25"],
    );
    let s = Arc::new(no_key());
    configure(&s, claude_cfg(&fake)); // first token limit 2 s; the stream takes 3 s
    let (tx, rx) = mpsc::channel();
    let j1 = job(dispatch(&s, &claude_ask(1, "zzq one")));
    let j2 = job(dispatch(&s, &claude_ask(2, "zzq two")));
    let hs = [spawn_job(&s, j1, &tx), spawn_job(&s, j2, &tx)];
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| *i == 2 && v["type"] == "answer");
    for h in hs {
        h.join().unwrap();
    }
    assert_eq!(final_of(&seen, 2)["source"], "llm", "{seen:?}");
}

#[test]
fn a_fifth_waiting_ask_is_session_busy_and_clear_answers_the_queue() {
    let fake = Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "100", "--gap", "0.05"],
    );
    let s = Arc::new(no_key());
    configure(&s, claude_cfg(&fake));
    let (tx, rx) = mpsc::channel();
    let mut hs = Vec::new();
    for id in 1..=5 {
        let j = job(dispatch(&s, &claude_ask(id, &format!("zzq {id}"))));
        hs.push(spawn_job(&s, j, &tx));
    }
    let busy = reply(dispatch(&s, &claude_ask(6, "zzq 6")));
    assert_eq!(busy["code"], "session_busy");
    assert!(busy["text"].as_str().unwrap().contains("still answering"));
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| {
        *i == 1 && v["type"] == "answer_delta"
    });
    let v = reply(dispatch(
        &s,
        r#"{"type":"session_clear","id":30,"session":"s1"}"#,
    ));
    assert_eq!(v["type"], "session_cleared");
    for id in 1..=5 {
        wait_for(&rx, &mut seen, |(i, v)| *i == id && v["type"] == "answer");
    }
    for h in hs {
        h.join().unwrap();
    }
    for id in 2..=5 {
        let a = final_of(&seen, id);
        assert_eq!(a["stopped"], true, "{a}");
        assert!(
            a["reason"].as_str().unwrap().contains("context cleared"),
            "{a}"
        );
    }
    assert_eq!(fake.claude_turns().len(), 1);
    // Clear emptied the memory: the late stopped turn was not stored.
    let list = sessions(&s);
    assert_eq!(list[0]["turns"], 0);
}

#[test]
fn an_ask_to_a_warming_session_is_queued_and_sent_after_the_handshake() {
    let fake = Fake::new("codex", &["--warm", "1.0"]);
    let s = Arc::new(no_key());
    configure(&s, json!({"codex_path": fake.path, "openai_access": "cli"}));
    let open = reply(dispatch(
        &s,
        r#"{"type":"session_open","id":5,"backend":{"provider":"openai","access":"cli"},"model":"gpt-6-luna","warm":true}"#,
    ));
    assert_eq!(open["label"], "Codex · gpt-6-luna");
    thread::sleep(Duration::from_millis(200));
    let (tx, rx) = mpsc::channel();
    let j = job(dispatch(&s, &ask_line(1, "zzq one", "openai", "cli")));
    let h = spawn_job(&s, j, &tx);
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| *i == 1 && v["type"] == "answer");
    h.join().unwrap();
    assert!(seen.iter().any(|(_, v)| v["type"] == "queued"), "{seen:?}");
    assert_eq!(fake.calls("thread/start").len(), 1);
    assert!(final_of(&seen, 1)["text"]
        .as_str()
        .unwrap()
        .starts_with("Answer 1"));
}

#[test]
fn the_idle_close_never_picks_a_session_with_a_queue_and_keeps_memory() {
    let fake = Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "12", "--gap", "0.1"],
    );
    let s = Arc::new(no_key());
    configure(&s, claude_cfg(&fake));
    let (tx, rx) = mpsc::channel();
    let j1 = job(dispatch(&s, &claude_ask(1, "zzq one")));
    let j2 = job(dispatch(&s, &claude_ask(2, "zzq two")));
    let hs = [spawn_job(&s, j1, &tx), spawn_job(&s, j2, &tx)];
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| {
        *i == 1 && v["type"] == "answer_delta"
    });
    assert_eq!(s.close_idle(Duration::ZERO), 0);
    wait_for(&rx, &mut seen, |(i, v)| *i == 2 && v["type"] == "answer");
    for h in hs {
        h.join().unwrap();
    }
    assert_eq!(fake.sessions().len(), 1, "the busy process was not closed");
    assert_eq!(s.close_idle(Duration::ZERO), 1);
    let list = sessions(&s);
    assert_eq!(list[0]["live"], false);
    assert_eq!(list[0]["turns"], 2);
}

#[test]
fn two_asks_to_an_api_session_still_run_in_parallel() {
    let s = session(KeySource::Fixed(Some("k".into())));
    let a = job(dispatch(&s, &ask_line(1, "zzq one", "anthropic", "api")));
    let b = job(dispatch(&s, &ask_line(2, "zzq two", "anthropic", "api")));
    assert!(!a.cli && !b.cli);
    assert_eq!(a.chat, b.chat);
}

#[test]
fn the_pool_limit_closes_the_longest_idle_process_and_keeps_its_memory() {
    let claude = Fake::new("claude", &[]);
    let codex = Fake::new("codex", &[]);
    let s = no_key();
    configure(
        &s,
        json!({"claude_path": claude.path, "codex_path": codex.path, "anthropic_access": "cli",
               "openai_access": "cli", "max_live": 1}),
    );
    run(&s, &claude_ask(1, "zzq one"));
    run(&s, &ask_line(2, "zzq two", "openai", "cli"));
    let list = sessions(&s);
    let claude_session = list
        .iter()
        .find(|x| x["backend"]["provider"] == "anthropic")
        .unwrap();
    assert_eq!(claude_session["live"], false);
    assert_eq!(claude_session["turns"], 1);
    run(&s, &claude_ask(3, "zzq three"));
    let turns = claude.claude_turns();
    assert_eq!(claude.sessions().len(), 2);
    assert!(
        turns[1].contains("History:") && turns[1].contains("zzq one"),
        "{}",
        turns[1]
    );
}

// -- The seen mark -----------------------------------------------------------

#[test]
fn a_router_turn_then_a_cli_follow_up_sends_the_router_turn() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    assert_eq!(
        reply(dispatch(&s, &claude_ask(1, "how do I extrude?")))["source"],
        "router"
    );
    run(&s, &claude_ask(2, "zzq follow"));
    let turn = &fake.claude_turns()[0];
    assert!(turn.starts_with("History:"), "{turn}");
    assert!(turn.contains("how do I extrude?"));
    assert!(turn.ends_with("Question: zzq follow"), "{turn}");
    assert!(turn.contains("Context: {"), "{turn}");
    // The next turn has nothing new to replay.
    run(&s, &claude_ask(3, "zzq again"));
    assert!(!fake.claude_turns()[1].contains("History:"));
}

#[test]
fn an_idle_close_then_an_ask_replays_the_kept_turns() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    run(&s, &claude_ask(1, "zzq one"));
    run(&s, &claude_ask(2, "zzq two"));
    assert_eq!(s.close_idle(Duration::ZERO), 1);
    run(&s, &claude_ask(3, "zzq three"));
    let turn = &fake.claude_turns()[2];
    assert!(
        turn.contains("zzq one") && turn.contains("Answer 1 to: zzq one"),
        "{turn}"
    );
    assert!(turn.contains("zzq two"), "{turn}");
    assert!(
        !turn.contains("highlight"),
        "stored turns hold no highlight line: {turn}"
    );
}

#[test]
fn a_crash_then_an_ask_replays_the_kept_turns() {
    let fake = Fake::new("claude", &["--mode", "crash_second"]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    run(&s, &claude_ask(1, "zzq one"));
    let crash = answer(&run(&s, &claude_ask(2, "zzq two")));
    assert_eq!(crash["code"], "cli_error");
    run(&s, &claude_ask(3, "zzq three"));
    let turns = fake.claude_turns();
    let last = turns.last().unwrap();
    assert!(
        last.contains("History:") && last.contains("zzq one"),
        "{last}"
    );
    assert!(!last.contains("Question: zzq two\n"), "{last}");
}

#[test]
fn the_exec_fallback_sends_the_replay_with_each_question() {
    let fake = Fake::new("codex", &["--mode", "handshake_fail"]);
    let s = no_key();
    configure(&s, json!({"codex_path": fake.path, "openai_access": "cli"}));
    run(&s, &ask_line(1, "zzq one", "openai", "cli"));
    let a = answer(&run(&s, &ask_line(2, "zzq two", "openai", "cli")));
    assert!(a["text"]
        .as_str()
        .unwrap()
        .starts_with("Exec answer to: zzq two"));
    let prompts: Vec<String> = fake
        .entries()
        .iter()
        .filter_map(|e| e["exec_stdin"].as_str().map(str::to_string))
        .collect();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[1].contains("History:") && prompts[1].contains("zzq one"));
    assert_eq!(
        sessions(&s)[0]["label"],
        "Codex (no streaming) · gpt-6-luna"
    );
}

#[test]
fn clear_then_an_ask_sends_no_replay() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    run(&s, &claude_ask(1, "zzq one"));
    reply(dispatch(
        &s,
        r#"{"type":"session_clear","id":9,"session":"s1"}"#,
    ));
    run(&s, &claude_ask(2, "zzq two"));
    let turns = fake.claude_turns();
    assert!(!turns.last().unwrap().contains("History:"));
    assert!(fake.sessions().len() >= 2, "Clear starts a new process");
}

#[test]
fn new_chat_also_restarts_the_cli_context() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    run(&s, &claude_ask(1, "zzq one"));
    reply(dispatch(&s, r#"{"type":"reset","id":9}"#));
    let a = answer(&run(&s, &claude_ask(2, "zzq two")));
    assert!(a["text"].as_str().unwrap().starts_with("Answer 1"), "{a}");
}

#[test]
fn a_stopped_turn_is_stored_with_its_partial_text_and_is_seen() {
    let fake = Fake::new(
        "claude",
        &["--mode", "slow_stream", "--deltas", "60", "--gap", "0.05"],
    );
    let s = Arc::new(no_key());
    configure(&s, claude_cfg(&fake));
    let (tx, rx) = mpsc::channel();
    let j1 = job(dispatch(&s, &claude_ask(1, "zzq list every option")));
    let h = spawn_job(&s, j1, &tx);
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| {
        *i == 1 && v["type"] == "answer_delta"
    });
    reply(dispatch(&s, r#"{"type":"stop","id":20,"ask":1}"#));
    wait_for(&rx, &mut seen, |(i, v)| *i == 1 && v["type"] == "answer");
    h.join().unwrap();
    let a = final_of(&seen, 1);
    assert_eq!(a["stopped"], true);
    assert!(a["text"].as_str().unwrap().starts_with("part0"));
    assert_eq!(a["memory"]["turns"], 1);
    // The live context holds the stopped turn: no replay of it.
    run(&s, &claude_ask(2, "zzq next"));
    assert!(!fake.claude_turns()[1].contains("History:"));
    // After a respawn the replay holds it, marked.
    s.close_idle(Duration::ZERO);
    run(&s, &claude_ask(3, "zzq after"));
    let last = fake.claude_turns().last().unwrap().clone();
    assert!(last.contains("zzq list every option"), "{last}");
    assert!(last.contains("[stopped]"), "{last}");
}

#[test]
fn a_stopped_codex_turn_is_stored_with_its_partial_text_and_is_seen() {
    let fake = Fake::new(
        "codex",
        &["--mode", "slow_stream", "--deltas", "60", "--gap", "0.05"],
    );
    let s = Arc::new(no_key());
    configure(&s, json!({"codex_path": fake.path, "openai_access": "cli"}));
    let (tx, rx) = mpsc::channel();
    let ask = |id, q| ask_line(id, q, "openai", "cli");
    let j1 = job(dispatch(&s, &ask(1, "zzq list every option")));
    let h = spawn_job(&s, j1, &tx);
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| {
        *i == 1 && v["type"] == "answer_delta"
    });
    reply(dispatch(&s, r#"{"type":"stop","id":20,"ask":1}"#));
    wait_for(&rx, &mut seen, |(i, v)| *i == 1 && v["type"] == "answer");
    h.join().unwrap();
    let a = final_of(&seen, 1);
    assert_eq!(a["stopped"], true, "{a}");
    assert!(a["text"].as_str().unwrap().starts_with("part0"), "{a}");
    assert_eq!(a["memory"]["turns"], 1, "{a}");
    // The thread holds the stopped turn: no replay of it.
    run(&s, &ask(2, "zzq next"));
    let turns = fake.codex_turns();
    assert!(!turns[1].contains("History:"), "{}", turns[1]);
    // After a respawn the replay holds it, marked.
    s.close_idle(Duration::ZERO);
    run(&s, &ask(3, "zzq after"));
    let last = fake.codex_turns().last().unwrap().clone();
    assert!(last.contains("zzq list every option"), "{last}");
    assert!(last.contains("[stopped]"), "{last}");
}

// -- Auto-compact ------------------------------------------------------------

#[test]
fn compaction_is_due_at_the_threshold_with_more_than_the_kept_turns() {
    assert!(!compaction_due(1399, 2000, 70, 4, 3));
    assert!(compaction_due(1400, 2000, 70, 4, 3));
    assert!(!compaction_due(5000, 2000, 70, 3, 3));
}

fn compact_cfg(fake: &Fake, extra: Value) -> Value {
    let mut cfg = json!({"claude_path": fake.path, "anthropic_access": "cli", "budget": 2000,
                         "compact_pct": 50, "keep_recent": 1});
    for (k, v) in extra.as_object().unwrap() {
        cfg[k] = v.clone();
    }
    cfg
}

fn long_question(n: u64) -> String {
    format!("zzq{n} {}", "word ".repeat(250))
}

#[test]
fn compaction_summarizes_in_a_second_context_and_the_next_ask_replays_it() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    configure(&s, compact_cfg(&fake, json!({})));
    let secret = "sk-ant-abcdefghijklmnopqrst";
    run(
        &s,
        &claude_ask(1, &format!("{} my key is {secret}", long_question(1))),
    );
    let a2 = answer(&run(&s, &claude_ask(2, &long_question(2))));
    let a = answer(&run(&s, &claude_ask(3, &long_question(3))));
    let memory = &a["memory"];
    assert!(
        memory["compacted"].as_u64().unwrap() >= 1
            || a2["memory"]["compacted"].as_u64().unwrap() >= 1,
        "{a}"
    );
    let list = sessions(&s);
    assert!(list[0]["compacted"].as_u64().unwrap() >= 1, "{list:?}");
    assert!(list[0]["turns"].as_u64().unwrap() <= 2);
    let entries = fake.entries();
    let summaries: Vec<&Value> = entries
        .iter()
        .filter(|e| e.get("summary_stdin").is_some())
        .collect();
    assert!(!summaries.is_empty());
    assert!(
        !summaries.iter().any(|e| e.to_string().contains(secret)),
        "no secret in a summary"
    );
    run(&s, &claude_ask(4, "zzq after"));
    let turns = fake.claude_turns();
    let last = turns.last().unwrap();
    assert!(last.contains("Memory: SUMMARY"), "{last}");
    for turn in &turns {
        assert!(!turn.contains(secret), "no secret in a stdin line");
        assert!(
            !turn.contains("Summarize"),
            "the summary prompt never reaches the session"
        );
    }
    assert!(
        memory["summary_tokens"].as_u64().unwrap() <= 400
            || a2["memory"]["summary_tokens"].as_u64().unwrap() <= 400
    );
    assert!(!format!("{s:?}").contains("zzq1"), "no turn text in Debug");
    assert!(!format!("{s:?}").contains(secret));
}

#[test]
fn a_summary_time_out_uses_the_extractive_summary() {
    let fake = Fake::new("claude", &["--mode", "no_exit"]);
    let s = no_key();
    configure(
        &s,
        compact_cfg(&fake, json!({"limits_ms": {"summary": 400}})),
    );
    for n in 1..=3 {
        run(&s, &claude_ask(n, &long_question(n)));
    }
    s.close_idle(Duration::ZERO);
    run(&s, &claude_ask(4, "zzq after"));
    let last = fake.claude_turns().last().unwrap().clone();
    assert!(last.contains("Memory: Q: zzq1"), "{last}");
}

#[test]
fn an_ask_during_compaction_is_answered_at_once_from_the_old_context() {
    let fake = Fake::new("claude", &["--summary-delay", "2.5"]);
    let s = Arc::new(no_key());
    configure(&s, compact_cfg(&fake, json!({})));
    run(&s, &claude_ask(1, &long_question(1)));
    let (tx, rx) = mpsc::channel();
    let j2 = job(dispatch(&s, &claude_ask(2, &long_question(2))));
    let h2 = spawn_job(&s, j2, &tx);
    let mut seen = Vec::new();
    wait_for(&rx, &mut seen, |(i, v)| *i == 2 && v["type"] == "answer");
    thread::sleep(Duration::from_millis(300));
    let state = sessions(&s)[0]["state"].clone();
    assert_eq!(state, "compacting");
    let started = Instant::now();
    let a3 = answer(&run(&s, &claude_ask(3, "zzq during")));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "answered at once"
    );
    assert!(
        a3["text"].as_str().unwrap().starts_with("Answer 3"),
        "the old context: {a3}"
    );
    h2.join().unwrap();
    run(&s, &claude_ask(4, "zzq after"));
    let last = fake.claude_turns().last().unwrap().clone();
    assert!(last.contains("Memory: SUMMARY"), "{last}");
    assert!(
        last.contains("zzq during"),
        "turns stored since the start stay: {last}"
    );
}

// -- Review round 1 ----------------------------------------------------------

#[test]
fn configure_runs_the_cli_checks_off_the_main_loop() {
    let fake = Fake::new("claude", &["--mode", "auth_hang"]);
    let s = no_key();
    let line = json!({"type": "configure", "id": 1, "sessions":
        {"claude_path": fake.path, "anthropic_access": "cli",
         "limits_ms": {"status": 600}}})
    .to_string();
    let started = Instant::now();
    let d = dispatch(&s, &line);
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "{:?}",
        started.elapsed()
    );
    let Dispatch::Task(task) = d else {
        panic!("configure must be a task: {d:?}");
    };
    let mut out = Vec::new();
    s.run_task(task, &mut |r| out.push(to_value(r)));
    let kinds: Vec<&str> = out.iter().map(|l| l["type"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["status", "configured"], "{out:?}");
    let claude = out[0]["cli"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "claude")
        .unwrap()
        .clone();
    assert!(
        claude["text"].as_str().unwrap().starts_with("error:"),
        "{claude}"
    );
}

#[test]
fn configure_reports_each_cli_also_for_api_access() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    let lines = configure_lines(
        &s,
        json!({"claude_path": fake.path, "anthropic_access": "api",
               "codex_path": "/nonexistent/codex"}),
    );
    let cli = lines[0]["cli"].as_array().unwrap();
    let kinds: Vec<&str> = cli.iter().map(|c| c["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["claude", "codex"], "{lines:?}");
    assert_eq!(cli[0]["text"], "signed in (max)");
}

#[test]
fn an_ask_with_no_cli_status_yet_is_a_task() {
    let fake = Fake::new("claude", &[]);
    let s = no_key();
    // Settings come with no status call (for example a core restart that
    // never sent configure is not possible, but the cache can be stale).
    configure(&s, claude_cfg(&fake));
    let fresh = no_key();
    let line = json!({"type": "configure", "id": 1, "sessions": claude_cfg(&fake)}).to_string();
    let Dispatch::Task(_) = dispatch(&fresh, &line) else {
        panic!("configure must be a task");
    };
    // The task did not run, so the cache is empty: the ask must not run the
    // status calls on the main loop.
    let started = Instant::now();
    let d = dispatch(&fresh, &claude_ask(1, "zzq one"));
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "{:?}",
        started.elapsed()
    );
    let Dispatch::Task(task) = d else {
        panic!("expected a task, got {d:?}");
    };
    let mut out = Vec::new();
    fresh.run_task(task, &mut |r| out.push(to_value(r)));
    let a = answer(&out);
    assert_eq!(a["source"], "llm", "{a}");
    assert!(out.iter().any(|l| l["type"] == "answer_delta"));
}

#[test]
fn a_sign_in_after_start_is_seen_at_the_next_ask() {
    let dir = common::tempdir("modefile");
    let mode_file = dir.join("mode");
    std::fs::write(&mode_file, "signed_out").unwrap();
    let mode_path = mode_file.display().to_string();
    let fake = Fake::new("claude", &["--mode-file", &mode_path]);
    let s = no_key();
    let mut cfg = claude_cfg(&fake);
    cfg["limits_ms"]["cli_recheck"] = json!(0);
    configure(&s, cfg);
    let a = answer(&run(&s, &claude_ask(1, "zzq one")));
    assert_eq!(a["code"], "cli_signed_out", "{a}");
    std::fs::write(&mode_file, "normal").unwrap();
    let lines = run(&s, &claude_ask(2, "zzq two"));
    let a = answer(&lines);
    assert_eq!(a["source"], "llm", "{a}");
    assert_eq!(a["usage"]["access"], "cli");
}

#[test]
fn status_with_cli_refreshes_a_sign_in() {
    let dir = common::tempdir("modefile");
    let mode_file = dir.join("mode");
    std::fs::write(&mode_file, "signed_out").unwrap();
    let mode_path = mode_file.display().to_string();
    let fake = Fake::new("claude", &["--mode-file", &mode_path]);
    let s = no_key();
    configure(&s, claude_cfg(&fake));
    std::fs::write(&mode_file, "normal").unwrap();
    // The default recheck interval (30 s) has not passed: the cache answers.
    let v = answer(&run(&s, &claude_ask(1, "zzq one")));
    assert_eq!(v["code"], "cli_signed_out", "{v}");
    let status = run(&s, r#"{"type":"status","id":5,"cli":true}"#);
    assert_eq!(status[0]["type"], "status");
    let a = answer(&run(&s, &claude_ask(2, "zzq two")));
    assert_eq!(a["source"], "llm", "{a}");
}

#[test]
fn a_session_that_warms_up_lets_only_four_asks_wait() {
    let fake = Fake::new("codex", &["--warm", "3"]);
    let s = no_key();
    configure(&s, json!({"codex_path": fake.path, "openai_access": "cli"}));
    let open = reply(dispatch(
        &s,
        r#"{"type":"session_open","id":2,"backend":{"provider":"openai","access":"cli"},"warm":true}"#,
    ));
    assert_eq!(open["session"], "s1");
    thread::sleep(Duration::from_millis(200));
    for id in 1..=4 {
        let j = job(dispatch(
            &s,
            &ask_line(id, &format!("zzq {id}"), "openai", "cli"),
        ));
        assert!(j.cli);
    }
    let busy = reply(dispatch(&s, &ask_line(5, "zzq 5", "openai", "cli")));
    assert_eq!(busy["code"], "session_busy", "{busy}");
}

#[test]
fn a_timed_out_turn_restarts_the_live_context() {
    let dir = common::tempdir("modefile");
    let mode_file = dir.join("mode");
    std::fs::write(&mode_file, "slow_start").unwrap();
    let mode_path = mode_file.display().to_string();
    let fake = Fake::new("claude", &["--mode-file", &mode_path, "--first", "1.2"]);
    let s = no_key();
    let mut cfg = claude_cfg(&fake);
    cfg["limits_ms"]["first_token"] = json!(500);
    configure(&s, cfg);
    run(&s, &claude_ask(1, "how do I extrude?"));
    let a = answer(&run(&s, &claude_ask(2, "zzq slow")));
    assert_eq!(a["code"], "timeout", "{a}");
    std::fs::write(&mode_file, "normal").unwrap();
    let a = answer(&run(&s, &claude_ask(3, "zzq next")));
    assert_eq!(a["source"], "llm", "{a}");
    // The live context restarted: the next turn carries the full replay
    // (the router turn) and not the timed-out question.
    let last = fake.claude_turns().last().unwrap().clone();
    assert!(
        last.contains("History:") && last.contains("extrude"),
        "{last}"
    );
    assert!(!last.contains("zzq slow"), "{last}");
}

#[test]
fn a_slow_codex_start_is_a_timeout_and_the_next_ask_replays_the_kept_turns() {
    let fake = Fake::new("codex", &["--mode", "slow_once", "--warm", "2"]);
    let s = no_key();
    configure(
        &s,
        json!({"codex_path": fake.path, "openai_access": "cli",
               "limits_ms": {"warm": 800}}),
    );
    let r = answer(&run(&s, &ask_line(1, "how do I extrude?", "openai", "cli")));
    assert_eq!(r["source"], "router");
    let a = answer(&run(&s, &ask_line(2, "zzq one", "openai", "cli")));
    assert_eq!(a["code"], "timeout", "{a}");
    let a = answer(&run(&s, &ask_line(3, "zzq two", "openai", "cli")));
    assert_eq!(a["source"], "llm", "{a}");
    let last = fake.codex_turns().last().unwrap().clone();
    assert!(
        last.contains("History:") && last.contains("extrude"),
        "{last}"
    );
}

// -- Review round 2 ----------------------------------------------------------

/// A Claude Code fake that starts signed out (cached at configure) and then
/// signs in with a slow `auth status` (`delay` s); the recheck interval is 0.
fn slow_check_session(delay: &str) -> (Session, Fake, std::path::PathBuf) {
    let dir = common::tempdir("modefile");
    let mode_file = dir.join("mode");
    std::fs::write(&mode_file, "signed_out").unwrap();
    let mode_path = mode_file.display().to_string();
    let fake = Fake::new(
        "claude",
        &["--mode-file", &mode_path, "--auth-delay", delay],
    );
    let s = no_key();
    let mut cfg = claude_cfg(&fake);
    cfg["limits_ms"]["cli_recheck"] = json!(0);
    configure(&s, cfg);
    (s, fake, mode_file)
}

fn run_task_thread(s: &Arc<Session>, d: Dispatch) -> thread::JoinHandle<Vec<Value>> {
    let Dispatch::Task(task) = d else {
        panic!("expected a task, got {d:?}");
    };
    let s = Arc::clone(s);
    thread::spawn(move || {
        let mut out = Vec::new();
        s.run_task(task, &mut |r| out.push(to_value(r)));
        out
    })
}

#[test]
fn stop_reaches_an_ask_that_waits_for_its_cli_check() {
    let (s, fake, mode_file) = slow_check_session("1.5");
    let s = Arc::new(s);
    std::fs::write(&mode_file, "normal").unwrap();
    let handle = run_task_thread(&s, dispatch(&s, &claude_ask(1, "zzq one")));
    thread::sleep(Duration::from_millis(300));
    let v = reply(dispatch(&s, r#"{"type":"stop","id":2,"ask":1}"#));
    assert_eq!(v["found"], true, "{v}");
    let out = handle.join().unwrap();
    let a = answer(&out);
    assert_eq!(a["stopped"], true, "{a}");
    assert!(fake.claude_turns().is_empty(), "no turn after Stop");
    assert!(
        sessions(&s).iter().all(|c| c["turns"] == 0),
        "no turn is stored"
    );
}

#[test]
fn clear_reaches_an_ask_that_waits_for_its_cli_check() {
    let (s, fake, mode_file) = slow_check_session("1.5");
    let s = Arc::new(s);
    // The first ask opens s1 (signed out, so it answers the CLI form).
    run(&s, &claude_ask(1, "zzq one"));
    std::fs::write(&mode_file, "normal").unwrap();
    let handle = run_task_thread(&s, dispatch(&s, &claude_ask(2, "zzq two")));
    thread::sleep(Duration::from_millis(300));
    let v = reply(dispatch(
        &s,
        r#"{"type":"session_clear","id":3,"session":"s1"}"#,
    ));
    assert_eq!(v["type"], "session_cleared");
    let out = handle.join().unwrap();
    let a = answer(&out);
    assert_eq!(a["stopped"], true, "{a}");
    assert!(
        a["reason"].as_str().unwrap().contains("context cleared"),
        "{a}"
    );
    assert!(fake.claude_turns().is_empty());
    assert_eq!(
        sessions(&s)[0]["turns"],
        0,
        "the cleared memory stays empty"
    );
}

#[test]
fn a_router_answer_never_waits_for_a_cli_check() {
    let (s, _fake, _mode_file) = slow_check_session("3");
    let started = Instant::now();
    let d = dispatch(&s, &claude_ask(1, "how do I extrude?"));
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
    let v = reply(d);
    assert_eq!(v["source"], "router", "{v}");
}

// -- Session totals per provider and access (review 1 finding 1) -------------------

#[test]
fn a_cli_and_an_api_answer_of_one_provider_give_two_totals() {
    let fake = Fake::new("claude", &[]);
    let s = session(KeySource::Fixed(Some("k".into())));
    configure(&s, claude_cfg(&fake));
    run(&s, &claude_ask(1, "zzq one"));
    let api = job(dispatch(&s, &ask_line(2, "zzq two", "anthropic", "api")));
    assert!(!api.cli);
    let answer = copilot_core::llm::LlmAnswer {
        text: "two".into(),
        highlight: copilot_core::highlight::Highlight::None,
        provider: copilot_core::provider::ProviderId::Anthropic,
        model: "claude-haiku-5-5".into(),
        tokens: Default::default(),
        cost_usd: Some(0.0123),
        steps: None,
    };
    let v = to_value(s.finish_llm(api, Ok(answer), 300.0));
    let totals = v["totals"].as_array().unwrap();
    assert_eq!(totals.len(), 2, "{v}");
    let cli = totals
        .iter()
        .find(|t| t["access"] == "cli")
        .expect("cli total");
    let api = totals
        .iter()
        .find(|t| t["access"] == "api")
        .expect("api total");
    assert_eq!(
        (cli["provider"].as_str(), cli["answers"].as_u64()),
        (Some("anthropic"), Some(1))
    );
    assert!((api["cost_usd"].as_f64().unwrap() - 0.0123).abs() < 1e-12);
}
