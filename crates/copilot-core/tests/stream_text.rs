//! Tests of the text helpers of streaming: the highlight hold-back, the
//! scene summary budget, and the CLI status parsers.

use copilot_core::backend::cli::{find_cli, parse_claude_auth, parse_codex_login, CliEnv};
use copilot_core::backend::stream::DeltaFilter;
use copilot_core::backend::CliKind;
use copilot_core::context::ContextSnapshot;
use serde_json::json;

fn feed(chunks: &[&str]) -> String {
    let mut filter = DeltaFilter::default();
    let mut out = String::new();
    for chunk in chunks {
        out.push_str(&filter.push(chunk));
    }
    out.push_str(&filter.finish());
    out
}

#[test]
fn the_highlight_line_never_reaches_the_stream() {
    let out = feed(&[
        "Ste",
        "p 1: press E\nSt",
        "ep 2\n{\"hi",
        "ghlight\": {\"kind\": \"key\", \"keys\": [\"E\"]}}",
    ]);
    assert_eq!(out, "Step 1: press E\nStep 2\n");
    let fenced = feed(&["Done.\n```json\n{\"highlight\": {\"kind\": \"none\"}}\n```"]);
    assert_eq!(fenced, "Done.\n");
}

#[test]
fn the_end_of_the_stream_shows_a_held_last_line_and_its_fence() {
    let mut filter = DeltaFilter::default();
    let mut out = filter.push("Code:\n```\nprint(1)\n");
    out.push_str(&filter.push("```"));
    out.push_str(&filter.finish());
    assert_eq!(out, "Code:\n```\nprint(1)\n```");
    let mut filter = DeltaFilter::default();
    let mut out = filter.push("Done.\n```json\n");
    out.push_str(&filter.push("{\"highlight\": {\"kind\": \"none\"}}"));
    out.push_str(&filter.finish());
    assert_eq!(
        out, "Done.\n",
        "the highlight line and its fence never show"
    );
}

#[test]
fn a_brace_line_that_is_not_the_highlight_shows_at_its_end() {
    let out = feed(&["Use {", "curly} braces\nnext"]);
    assert_eq!(out, "Use {curly} braces\nnext");
    let out = feed(&["{not json}\nmore"]);
    assert_eq!(out, "{not json}\nmore");
}

#[test]
fn text_before_a_line_end_streams_at_once() {
    let mut filter = DeltaFilter::default();
    assert_eq!(filter.push("Press "), "Press ");
    assert_eq!(filter.push("Tab"), "Tab");
    assert_eq!(filter.push("\n{"), "\n");
    assert_eq!(filter.push("\"highlight\": {}}"), "");
    assert_eq!(filter.finish(), "");
}

fn big_context() -> ContextSnapshot {
    serde_json::from_value(json!({
        "mode": "EDIT_MESH",
        "active_object": {"name": "Cube", "type": "MESH"},
        "selected_count": 1,
        "edit_counts": {"verts": 8, "edges": 12, "faces": 6},
        "select_mode": ["FACE"],
        "hover": {"area": "VIEW_3D", "region": "WINDOW"},
        "properties_tab": "MODIFIER",
        "recent_operators": (0..10).map(|i| json!({"id": format!("MESH_OT_op_{i}"), "name": "Op"})).collect::<Vec<_>>(),
        "selection": {"modifiers": (0..10).map(|i| format!("Modifier name number {i}")).collect::<Vec<_>>(), "materials": 2},
        "areas": (0..30).map(|i| format!("AREA_TYPE_{i}_WITH_A_LONG_NAME")).collect::<Vec<_>>()
    }))
    .unwrap()
}

#[test]
fn the_scene_summary_fits_its_budget_by_dropping_from_the_end() {
    let context = big_context();
    let summary = context.scene_summary();
    assert!(summary.chars().count() <= 1024, "{}", summary.len());
    let value: serde_json::Value = serde_json::from_str(&summary).unwrap();
    assert_eq!(value["mode"], "EDIT_MESH");
    assert_eq!(value["active_object"]["name"], "Cube");
    assert!(value.get("areas").is_none(), "areas go first: {summary}");
    assert!(value["recent_operators"].as_array().unwrap().len() <= 5);
    let small = ContextSnapshot::default().scene_summary();
    assert!(small.chars().count() < 100);
}

#[test]
fn status_parsers_keep_only_the_named_fields() {
    let auth = parse_claude_auth(
        r#"{"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
            "subscriptionType": "max", "email": "someone@example.com", "orgId": "x"}"#,
    );
    assert!(auth.signed_in && auth.on_subscription);
    assert_eq!(auth.plan.as_deref(), Some("max"));
    assert!(!format!("{auth:?}").contains("example.com"));
    let key = parse_claude_auth(
        r#"{"loggedIn": true, "authMethod": "api_key", "apiProvider": "firstParty"}"#,
    );
    assert!(key.signed_in && !key.on_subscription);
    let out = parse_claude_auth(r#"{"loggedIn": false}"#);
    assert!(!out.signed_in);

    let login = parse_codex_login("Logged in using ChatGPT (someone@example.com)");
    assert!(login.signed_in && login.on_subscription);
    assert!(!format!("{login:?}").contains("example.com"));
    let api = parse_codex_login("Logged in using an API key - sk-proj-***abcd");
    assert!(api.signed_in && !api.on_subscription);
    assert!(!parse_codex_login("Not logged in").signed_in);
}

#[test]
fn the_cli_lookup_prefers_the_setting_then_known_folders() {
    let none = CliEnv::none();
    assert_eq!(find_cli(CliKind::Claude, "", &none), None);
    let setting = std::env::temp_dir();
    assert_eq!(
        find_cli(CliKind::Claude, &setting.display().to_string(), &none),
        None,
        "a folder is not a CLI"
    );
    assert_eq!(find_cli(CliKind::Codex, "/nonexistent/codex", &none), None);
}
