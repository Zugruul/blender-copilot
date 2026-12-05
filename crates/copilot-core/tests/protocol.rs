//! Tests for the JSON-lines protocol between the addon and the core.

use copilot_core::context::{ContextSnapshot, Mode};
use copilot_core::error::CoreError;
use copilot_core::highlight::Highlight;
use copilot_core::llm::LlmAnswer;
use copilot_core::protocol::{dispatch, llm_response, Dispatch, PROTOCOL_VERSION};
use copilot_core::router::Router;
use serde_json::{json, Value};

fn reply_json(d: Dispatch) -> Value {
    match d {
        Dispatch::Reply(r) => serde_json::to_value(r).unwrap(),
        Dispatch::Llm { .. } => panic!("expected an immediate reply"),
    }
}

#[test]
fn ping_gives_pong_with_versions() {
    let v = reply_json(dispatch(&Router::new(), r#"{"type":"ping","id":1}"#));
    assert_eq!(v["type"], "pong");
    assert_eq!(v["id"], 1);
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["protocol"], PROTOCOL_VERSION);
    assert_eq!(PROTOCOL_VERSION, 1);
}

#[test]
fn router_question_is_answered_at_once() {
    let line = json!({
        "v": 1, "id": 7, "type": "ask", "question": "how do I extrude?",
        "context": {"mode": "EDIT_MESH", "selected_count": 1,
                    "active_object": {"name": "Cube", "type": "MESH"},
                    "edit_counts": {"verts": 4, "edges": 4, "faces": 1}}
    })
    .to_string();
    let v = reply_json(dispatch(&Router::new(), &line));
    assert_eq!(v["type"], "answer");
    assert_eq!(v["v"], 1);
    assert_eq!(v["id"], 7);
    assert_eq!(v["source"], "router");
    assert_eq!(v["highlight"]["kind"], "viewport_point");
    assert_eq!(v["highlight"]["keys"], json!(["E"]));
    assert_eq!(v["usage"]["cost_usd"], 0.0);
    assert!(v["usage"]["latency_ms"].as_f64().unwrap() >= 0.0);
    assert!(v.get("code").is_none());
}

#[test]
fn open_question_goes_to_the_llm_with_its_context() {
    let line = r#"{"v":1,"id":9,"type":"ask","question":"how do I make a donut?","context":{"mode":"SCULPT"}}"#;
    match dispatch(&Router::new(), line) {
        Dispatch::Llm {
            id,
            question,
            context,
        } => {
            assert_eq!(id, 9);
            assert_eq!(question, "how do I make a donut?");
            assert_eq!(context.mode, Mode::Other("SCULPT".into()));
        }
        Dispatch::Reply(_) => panic!("expected the LLM path"),
    }
}

#[test]
fn missing_context_fields_take_defaults() {
    let line = r#"{"type":"ask","id":3,"question":"undo"}"#;
    let v = reply_json(dispatch(&Router::new(), line));
    assert_eq!(v["source"], "router");
    let ctx: ContextSnapshot = serde_json::from_str("{}").unwrap();
    assert_eq!(ctx.mode, Mode::Other(String::new()));
}

#[test]
fn bad_lines_give_an_error_reply_with_the_id_if_known() {
    let v = reply_json(dispatch(&Router::new(), "not json"));
    assert_eq!(v["source"], "error");
    assert_eq!(v["code"], "bad_request");
    assert_eq!(v["id"], Value::Null);

    let v = reply_json(dispatch(&Router::new(), r#"{"type":"ask","id":4}"#));
    assert_eq!(v["code"], "bad_request");
    assert_eq!(v["id"], 4);

    let v = reply_json(dispatch(
        &Router::new(),
        r#"{"type":"ask","id":5,"question":"   "}"#,
    ));
    assert_eq!(v["code"], "bad_request");
    assert_eq!(v["id"], 5);
}

#[test]
fn llm_results_become_answer_lines() {
    let answer = LlmAnswer {
        text: "Use a Subdivision Surface modifier.".into(),
        highlight: Highlight::PropertiesTab {
            tab: "MODIFIER".into(),
        },
        model: "grok-4.3".into(),
        tokens: Default::default(),
        cost_usd: Some(0.002),
    };
    let v = serde_json::to_value(llm_response(11, Ok(answer), 1234.5)).unwrap();
    assert_eq!(v["id"], 11);
    assert_eq!(v["source"], "llm");
    assert_eq!(v["usage"]["latency_ms"], 1234.5);
    assert_eq!(v["usage"]["model"], "grok-4.3");
    assert_eq!(v["usage"]["cost_usd"], 0.002);
    assert_eq!(v["highlight"]["tab"], "MODIFIER");

    let v = serde_json::to_value(llm_response(12, Err(CoreError::MissingApiKey), 0.1)).unwrap();
    assert_eq!(v["source"], "error");
    assert_eq!(v["code"], "missing_key");
    assert_eq!(
        v["text"],
        "Set XAI_API_KEY to enable open questions. Shortcut answers still work."
    );
    assert_eq!(v["highlight"]["kind"], "none");
}
