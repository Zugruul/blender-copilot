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

fn serve(lines: &[String]) -> Vec<Value> {
    let mut child = bin()
        .args(["serve", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        for line in lines {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn serve_keeps_memory_until_reset() {
    let ask = |id: u64, q: &str| {
        serde_json::json!({"v": 2, "id": id, "type": "ask", "question": q,
                           "context": {"mode": "EDIT_MESH"}})
        .to_string()
    };
    let lines = serve(&[
        r#"{"type":"ping","id":1}"#.to_string(),
        ask(2, "how do I extrude?"),
        ask(3, "how do I bevel?"),
        r#"{"type":"reset","id":4}"#.to_string(),
        ask(5, "how do I inset?"),
    ]);
    assert_eq!(lines[0]["protocol"], 2);
    assert_eq!(lines[1]["memory"]["turns"], 1);
    assert_eq!(lines[2]["memory"]["turns"], 2);
    assert_eq!(lines[3]["type"], "reset_done");
    assert_eq!(lines[4]["memory"]["turns"], 1);
}

#[test]
fn serve_runs_a_guide_with_progress_and_goto() {
    let lines = serve(&[
        r#"{"v":2,"id":1,"type":"ask","question":"make it pointy","context":{"mode":"OBJECT"}}"#
            .to_string(),
        r#"{"type":"progress","id":2,"guide":"g1","context":{"mode":"EDIT_MESH","select_mode":["VERT"],"edit_counts":{"verts":8,"edges":12,"faces":6}}}"#
            .to_string(),
        r#"{"type":"guide_goto","id":3,"guide":"g1","step":3,"context":{"mode":"EDIT_MESH"}}"#
            .to_string(),
        r#"{"type":"guide_cancel","id":4,"guide":"g1"}"#.to_string(),
    ]);
    assert_eq!(lines[0]["guide"]["id"], "g1");
    assert_eq!(lines[0]["guide"]["total"], 3);
    assert_eq!(lines[1]["type"], "guide_step");
    assert_eq!(lines[1]["step"], 2);
    assert_eq!(lines[2]["step"], 3);
    assert_eq!(lines[3]["cancelled"], true);
}
