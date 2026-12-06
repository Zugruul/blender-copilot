//! `copilot-cli serve --stdio` with the session requests, against the fake
//! CLIs of tests/fake_cli; and `copilot-cli perf` with a fake Claude Code.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn fake(kind: &str, tag: &str, opts: &[&str]) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "copilot-serve-{tag}-{}-{nanos}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fake_cli")
        .join(format!("fake_{kind}.py"))
        .canonicalize()
        .unwrap();
    let opts: Vec<String> = opts.iter().map(|o| format!("'{o}'")).collect();
    let path = dir.join(kind);
    fs::write(
        &path,
        format!(
            "#!/bin/sh\nexec python3 '{}' --log '{}' {} -- \"$@\"\n",
            script.display(),
            dir.join("log.jsonl").display(),
            opts.join(" ")
        ),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

struct Serve {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<Value>,
    seen: Vec<Value>,
}

impl Serve {
    fn start() -> Serve {
        let mut child = Command::new(env!("CARGO_BIN_EXE_copilot-cli"))
            .args(["serve", "--stdio"])
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("OPENAI_API_KEY")
            .env_remove("XAI_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(serde_json::from_str(&line).unwrap()).is_err() {
                    break;
                }
            }
        });
        Serve {
            child,
            stdin,
            lines,
            seen: Vec::new(),
        }
    }

    fn send(&mut self, line: Value) {
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn wait(&mut self, pred: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(v) = self.seen.iter().find(|v| pred(v)) {
                return v.clone();
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "timed out; seen {:?}", self.seen);
            if let Ok(v) = self.lines.recv_timeout(left) {
                self.seen.push(v);
            }
        }
    }

    fn answer(&mut self, id: u64) -> Value {
        self.wait(|v| v["type"] == "answer" && v["id"] == id)
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn ask(id: u64, question: &str) -> Value {
    json!({"v": 2, "id": id, "type": "ask", "question": question, "context": {},
           "llm": {"provider": "anthropic", "access": "cli"}})
}

#[test]
fn pong_lists_the_session_features() {
    let mut s = Serve::start();
    s.send(json!({"type": "ping", "id": 1}));
    let pong = s.wait(|v| v["type"] == "pong");
    assert_eq!(pong["features"], json!(["stream", "sessions", "cli"]));
}

#[test]
fn serve_opens_streams_queues_stops_and_clears_sessions() {
    let claude = fake(
        "claude",
        "serve",
        &["--mode", "slow_stream", "--deltas", "30", "--gap", "0.05"],
    );
    let mut s = Serve::start();
    s.send(json!({"type": "configure", "id": 1,
                  "sessions": {"claude_path": claude, "anthropic_access": "cli", "prewarm": false}}));
    let configured = s.wait(|v| v["type"] == "configured");
    assert!(configured["access"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["resolved"] == "cli"));
    let open = json!({"type": "session_open", "id": 2,
                      "backend": {"provider": "anthropic", "access": "cli"}, "model": "haiku"});
    s.send(open.clone());
    let first = s.wait(|v| v["type"] == "session" && v["id"] == 2);
    assert_eq!(first["existing"], false);
    let mut again = open;
    again["id"] = json!(3);
    s.send(again);
    assert_eq!(
        s.wait(|v| v["type"] == "session" && v["id"] == 3)["existing"],
        true
    );

    s.send(ask(10, "zzq one"));
    s.send(ask(11, "zzq two"));
    s.send(ask(12, "zzq three"));
    let queued = s.wait(|v| v["type"] == "queued" && v["id"] == 11);
    assert_eq!(queued["position"], 1);
    s.wait(|v| v["type"] == "answer_delta" && v["id"] == 10);
    s.send(json!({"type": "stop", "id": 20, "ask": 12}));
    assert_eq!(
        s.wait(|v| v["type"] == "stopping" && v["id"] == 20)["found"],
        true
    );
    let stopped = s.answer(12);
    assert_eq!(stopped["stopped"], true);
    s.send(json!({"type": "stop", "id": 21, "ask": 10}));
    assert_eq!(s.answer(10)["stopped"], true);
    let second = s.answer(11);
    assert_eq!(second["source"], "llm");
    let first_delta_11 = s
        .seen
        .iter()
        .position(|v| v["type"] == "answer_delta" && v["id"] == 11)
        .unwrap();
    let answer_11 = s
        .seen
        .iter()
        .position(|v| v["type"] == "answer" && v["id"] == 11)
        .unwrap();
    assert!(first_delta_11 < answer_11, "deltas come before the answer");

    s.send(json!({"type": "session_clear", "id": 30, "session": "s1"}));
    s.wait(|v| v["type"] == "session_cleared" && v["id"] == 30);
    s.send(json!({"type": "session_list", "id": 31}));
    let list = s.wait(|v| v["type"] == "sessions" && v["id"] == 31);
    assert_eq!(list["sessions"][0]["turns"], 0);
}

#[test]
fn status_with_cli_reports_each_cli() {
    let claude = fake("claude", "status", &[]);
    let mut s = Serve::start();
    s.send(json!({"type": "configure", "id": 1,
                  "sessions": {"claude_path": claude, "codex_path": "/nonexistent/codex"}}));
    s.wait(|v| v["type"] == "configured");
    s.send(json!({"type": "status", "id": 2, "cli": true}));
    let status = s.wait(|v| v["type"] == "status" && v["id"] == 2);
    let cli = status["cli"].as_array().unwrap();
    let claude = cli.iter().find(|c| c["kind"] == "claude").unwrap();
    assert_eq!(claude["signed_in"], true);
    assert_eq!(claude["text"], "signed in (max)");
    assert!(!status.to_string().contains("example.com"), "no e-mail");
    let codex = cli.iter().find(|c| c["kind"] == "codex").unwrap();
    assert_eq!(codex["text"], "not found");
}

#[test]
fn perf_measures_cold_warm_process_and_warm_turns() {
    let claude = fake("claude", "perf", &[]);
    let out = Command::new(env!("CARGO_BIN_EXE_copilot-cli"))
        .args([
            "perf",
            "--runs",
            "3",
            "--backends",
            "claude",
            "--claude-path",
        ])
        .arg(&claude)
        .env_remove("ANTHROPIC_API_KEY")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    let row = text
        .lines()
        .find(|l| l.starts_with("| Claude Code"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(row.contains("haiku"), "{row}");
    assert!(
        row.matches(" s").count() >= 3,
        "cold, warm-process and warm-turn TTFT: {row}"
    );
    assert!(
        text.contains("| Machine |") || text.contains("| Backend |"),
        "{text}"
    );
}

#[test]
fn perf_says_no_key_or_not_found() {
    let out = Command::new(env!("CARGO_BIN_EXE_copilot-cli"))
        .args([
            "perf",
            "--runs",
            "1",
            "--backends",
            "codex,api",
            "--codex-path",
            "/nonexistent/codex",
        ])
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .env_remove("XAI_API_KEY")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.lines()
            .any(|l| l.starts_with("| Codex") && l.contains("not found")),
        "{text}"
    );
    assert!(
        text.lines().filter(|l| l.contains("no key")).count() >= 3,
        "{text}"
    );
}
