//! Integration tests that run the `copilot-cli` binary.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::Value;

fn bin() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_copilot-cli"));
    // No network in tests: without a key the LLM path answers at once.
    cmd.env_remove("XAI_API_KEY");
    cmd
}

#[test]
fn serve_stdio_answers_each_line_by_id() {
    let mut child = bin()
        .args(["serve", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, r#"{{"type":"ping","id":1}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"v":1,"id":2,"type":"ask","question":"how do I extrude?","context":{{"mode":"EDIT_MESH"}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"v":1,"id":3,"type":"ask","question":"how do I make a donut?","context":{{}}}}"#
        )
        .unwrap();
        writeln!(stdin).unwrap();
        writeln!(stdin, "garbage").unwrap();
    }
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let lines: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4, "{lines:?}");
    let by_id = |id: u64| lines.iter().find(|v| v["id"] == id).unwrap();
    assert_eq!(by_id(1)["type"], "pong");
    assert_eq!(by_id(2)["source"], "router");
    assert_eq!(by_id(2)["highlight"]["keys"][0], "E");
    assert_eq!(by_id(3)["source"], "error");
    assert_eq!(by_id(3)["code"], "missing_key");
    let bad = lines.iter().find(|v| v["id"].is_null()).unwrap();
    assert_eq!(bad["code"], "bad_request");
}

#[test]
fn ask_prints_one_answer_line() {
    let output = bin().args(["ask", "how do I bevel?"]).output().unwrap();
    assert!(output.status.success());
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["source"], "router");
    assert!(v["text"].as_str().unwrap().contains("Ctrl+B"));
}

#[test]
fn ask_without_key_fails_with_exit_code_1() {
    let output = bin()
        .args(["ask", "how do I make a donut?"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["code"], "missing_key");
}

#[test]
fn bad_arguments_give_usage_and_exit_code_2() {
    let output = bin().arg("nonsense").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage"));
}
