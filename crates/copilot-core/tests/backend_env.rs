//! The child environment of the subscription backends: each variable that
//! moves a turn to an API key or another endpoint is removed. One test in
//! its own binary, because it sets variables of the test process.
#![cfg(unix)]

mod common;

use common::Fake;
use copilot_core::backend::claude_code::ClaudeCodeSession;
use copilot_core::backend::codex::CodexSession;
use copilot_core::backend::{ChatSession, Limits, TurnInput, SUBSCRIPTION_ENV_DENY};
use serde_json::Value;

#[test]
fn the_cli_children_get_none_of_the_billing_variables() {
    for name in SUBSCRIPTION_ENV_DENY {
        std::env::set_var(name, "planted-value-123456");
    }
    for name in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "OPENAI_BASE_URL",
    ] {
        assert!(SUBSCRIPTION_ENV_DENY.contains(&name), "{name}");
    }
    let input = TurnInput {
        replay: None,
        question_block: "Question: hi".to_string(),
    };
    let claude = Fake::new("claude", &[]);
    let mut s = ClaudeCodeSession::new(claude.path.clone(), "haiku", "sys", Limits::default());
    s.send(&input, &mut |_| {}).unwrap();
    let codex = Fake::new("codex", &[]);
    let mut c = CodexSession::new(codex.path.clone(), "gpt-6-luna", "sys", Limits::default());
    c.send(&input, &mut |_| {}).unwrap();
    for fake in [&claude, &codex] {
        for entry in fake.entries().iter().filter(|e| e.get("argv").is_some()) {
            assert_eq!(entry["env"], Value::Array(vec![]), "{entry}");
        }
    }
}
