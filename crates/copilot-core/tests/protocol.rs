//! Tests for the JSON-lines protocol between the addon and the core.

use copilot_core::context::{ContextSnapshot, Mode};
use copilot_core::error::CoreError;
use copilot_core::highlight::Highlight;
use copilot_core::llm::{KeySource, LlmAnswer};
use copilot_core::protocol::{dispatch, llm_response, Dispatch, MIN_PROTOCOL, PROTOCOL_VERSION};
use copilot_core::provider::ProviderId;
use copilot_core::session::Session;
use serde_json::{json, Value};

fn session() -> Session {
    Session::new(KeySource::Fixed(Some("k".to_string())))
}

fn reply_json(d: Dispatch) -> Value {
    match d {
        Dispatch::Reply(r) => serde_json::to_value(r).unwrap(),
        Dispatch::Llm(_) => panic!("expected an immediate reply"),
    }
}

#[test]
fn ping_gives_pong_with_versions() {
    let v = reply_json(dispatch(&session(), r#"{"type":"ping","id":1}"#));
    assert_eq!(v["type"], "pong");
    assert_eq!(v["id"], 1);
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["protocol"], 2);
    assert_eq!(v["min_protocol"], 1);
    assert_eq!(PROTOCOL_VERSION, 2);
    assert_eq!(MIN_PROTOCOL, 1);
}

#[test]
fn router_question_is_answered_at_once() {
    let line = json!({
        "v": 2, "id": 7, "type": "ask", "question": "how do I extrude?",
        "context": {"mode": "EDIT_MESH", "selected_count": 1,
                    "active_object": {"name": "Cube", "type": "MESH"},
                    "edit_counts": {"verts": 4, "edges": 4, "faces": 1}}
    })
    .to_string();
    let v = reply_json(dispatch(&session(), &line));
    assert_eq!(v["type"], "answer");
    assert_eq!(v["v"], 2);
    assert_eq!(v["id"], 7);
    assert_eq!(v["source"], "router");
    assert_eq!(v["highlight"]["kind"], "viewport_point");
    assert_eq!(v["highlight"]["keys"], json!(["E"]));
    assert_eq!(v["usage"]["cost_usd"], 0.0);
    assert!(v["usage"]["latency_ms"].as_f64().unwrap() >= 0.0);
    assert!(v.get("code").is_none());
}

/// The exact line the PoC addon (`core_client.py`, protocol 1) sends.
#[test]
fn a_v1_line_is_answered_in_the_v2_shape() {
    let poc = r#"{"v": 1, "id": 3, "type": "ask", "question": "how do I bevel?", "context": {"mode": "EDIT_MESH", "active_object": {"name": "Cube", "type": "MESH"}, "selected_count": 1, "editor": "VIEW_3D", "properties_tab": "OBJECT", "last_operator": null, "edit_counts": {"verts": 2, "edges": 1, "faces": 0}}}"#;
    let v = reply_json(dispatch(&session(), poc));
    assert_eq!(v["v"], 2);
    assert_eq!(v["id"], 3);
    assert_eq!(v["source"], "router");
    assert!(v["text"].as_str().unwrap().contains("Ctrl+B"));

    // No `v` at all is a v1 line too.
    let v = reply_json(dispatch(
        &session(),
        r#"{"type":"ask","id":4,"question":"undo"}"#,
    ));
    assert_eq!(v["source"], "router");
    assert_eq!(v["v"], 2);
}

#[test]
fn a_newer_protocol_gives_bad_version() {
    let v = reply_json(dispatch(
        &session(),
        r#"{"v":3,"type":"ask","id":6,"question":"undo"}"#,
    ));
    assert_eq!(v["source"], "error");
    assert_eq!(v["code"], "bad_version");
    assert_eq!(v["id"], 6);
}

#[test]
fn open_question_goes_to_the_llm_with_its_context() {
    let line = r#"{"v":2,"id":9,"type":"ask","question":"how do I make a donut?","context":{"mode":"SCULPT"}}"#;
    match dispatch(&session(), line) {
        Dispatch::Llm(job) => {
            assert_eq!(job.id, 9);
            assert_eq!(job.question, "how do I make a donut?");
            assert_eq!(job.context.mode, Mode::Other("SCULPT".into()));
        }
        Dispatch::Reply(_) => panic!("expected the LLM path"),
    }
}

#[test]
fn missing_context_fields_take_defaults() {
    let line = r#"{"type":"ask","id":3,"question":"undo"}"#;
    let v = reply_json(dispatch(&session(), line));
    assert_eq!(v["source"], "router");
    let ctx: ContextSnapshot = serde_json::from_str("{}").unwrap();
    assert_eq!(ctx.mode, Mode::Other(String::new()));
}

#[test]
fn bad_lines_give_an_error_reply_with_the_id_if_known() {
    let v = reply_json(dispatch(&session(), "not json"));
    assert_eq!(v["source"], "error");
    assert_eq!(v["code"], "bad_request");
    assert_eq!(v["id"], Value::Null);

    let v = reply_json(dispatch(&session(), r#"{"type":"ask","id":4}"#));
    assert_eq!(v["code"], "bad_request");
    assert_eq!(v["id"], 4);

    let v = reply_json(dispatch(
        &session(),
        r#"{"type":"ask","id":5,"question":"   "}"#,
    ));
    assert_eq!(v["code"], "bad_request");
    assert_eq!(v["id"], 5);
}

#[test]
fn an_empty_question_with_a_button_is_accepted() {
    // An unmapped tool: the LLM gets the button info.
    let line = json!({
        "v": 2, "id": 8, "type": "ask", "question": "",
        "context": {"mode": "OBJECT",
                    "button": {"operator": "wm.tool_set_by_id",
                               "tool": "builtin.cursor",
                               "label": "Cursor"}}
    })
    .to_string();
    match dispatch(&session(), &line) {
        Dispatch::Llm(job) => {
            assert_eq!(job.id, 8);
            let button = job.context.button.unwrap();
            assert_eq!(button.tool.as_deref(), Some("builtin.cursor"));
        }
        Dispatch::Reply(r) => panic!("expected the LLM path, got {r:?}"),
    }

    // A button with nothing readable is like no button.
    let line = r#"{"v":2,"id":9,"type":"ask","question":"","context":{"button":{}}}"#;
    let v = reply_json(dispatch(&session(), line));
    assert_eq!(v["code"], "bad_request");
}

#[test]
fn reset_gives_reset_done() {
    let v = reply_json(dispatch(&session(), r#"{"type":"reset","id":12}"#));
    assert_eq!(v["type"], "reset_done");
    assert_eq!(v["id"], 12);
}

#[test]
fn guide_requests_for_an_unknown_guide_are_stale() {
    let s = session();
    for line in [
        r#"{"type":"progress","id":20,"guide":"g99","context":{}}"#,
        r#"{"type":"guide_goto","id":21,"guide":"g99","step":2,"context":{}}"#,
        r#"{"type":"guide_cancel","id":22,"guide":"g99"}"#,
    ] {
        let v = reply_json(dispatch(&s, line));
        assert_eq!(v["type"], "guide_step", "{line}");
        assert_eq!(v["guide"], "g99");
        assert_eq!(v["stale"], true, "{line}");
    }
}

#[test]
fn llm_results_become_answer_lines() {
    let answer = LlmAnswer {
        text: "Use a Subdivision Surface modifier.".into(),
        highlight: Highlight::PropertiesTab {
            tab: "MODIFIER".into(),
        },
        provider: ProviderId::Xai,
        model: "grok-4.3".into(),
        tokens: Default::default(),
        cost_usd: Some(0.002),
        steps: None,
    };
    let v = serde_json::to_value(llm_response(11, Ok(answer), 1234.5)).unwrap();
    assert_eq!(v["id"], 11);
    assert_eq!(v["v"], 2);
    assert_eq!(v["source"], "llm");
    assert_eq!(v["usage"]["latency_ms"], 1234.5);
    assert_eq!(v["usage"]["model"], "grok-4.3");
    assert_eq!(v["usage"]["cost_usd"], 0.002);
    assert_eq!(v["highlight"]["tab"], "MODIFIER");

    let v = serde_json::to_value(llm_response(
        12,
        Err(CoreError::MissingApiKey(ProviderId::Xai)),
        0.1,
    ))
    .unwrap();
    assert_eq!(v["source"], "error");
    assert_eq!(v["code"], "missing_key");
    assert!(v["text"]
        .as_str()
        .unwrap()
        .contains("set XAI_API_KEY to enable open questions. Shortcut answers still work."));
    assert_eq!(v["highlight"]["kind"], "none");
}
