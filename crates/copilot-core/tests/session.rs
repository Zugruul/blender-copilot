//! Tests for the session: memory across asks, follow-ups and late LLM
//! replies.

use copilot_core::error::CoreError;
use copilot_core::highlight::Highlight;
use copilot_core::llm::{KeySource, LlmAnswer};
use copilot_core::protocol::{dispatch, Dispatch, LlmJob};
use copilot_core::session::Session;
use serde_json::{json, Value};

fn with_key() -> Session {
    Session::new(KeySource::Fixed(Some("k".into())))
}

fn ask_line(id: u64, question: &str, mode: &str) -> String {
    json!({"v": 2, "id": id, "type": "ask", "question": question,
           "context": {"mode": mode, "active_object": {"name": "Cube", "type": "MESH"}}})
    .to_string()
}

fn reply(d: Dispatch) -> Value {
    match d {
        Dispatch::Reply(r) => serde_json::to_value(r).unwrap(),
        Dispatch::Llm(job) => panic!("expected a reply, got the LLM for {:?}", job.question),
    }
}

fn job(d: Dispatch) -> LlmJob {
    match d {
        Dispatch::Llm(job) => job,
        Dispatch::Reply(r) => panic!("expected the LLM path, got {r:?}"),
    }
}

fn llm_ok(text: &str) -> Result<LlmAnswer, CoreError> {
    Ok(LlmAnswer {
        text: text.to_string(),
        highlight: Highlight::None,
        model: "grok-4.3".into(),
        tokens: Default::default(),
        cost_usd: Some(0.001),
        steps: None,
    })
}

#[test]
fn router_answers_are_stored_and_reported() {
    let s = with_key();
    let v = reply(dispatch(&s, &ask_line(1, "how do I extrude", "EDIT_MESH")));
    assert_eq!(v["memory"]["turns"], 1);
    assert_eq!(v["memory"]["budget"], 1200);
    let v = reply(dispatch(&s, &ask_line(2, "how do I bevel", "EDIT_MESH")));
    assert_eq!(v["memory"]["turns"], 2);
    assert!(v["memory"]["tokens"].as_u64().unwrap() > 0);
}

#[test]
fn reset_clears_the_memory() {
    let s = with_key();
    reply(dispatch(&s, &ask_line(1, "how do I extrude", "EDIT_MESH")));
    reply(dispatch(&s, r#"{"type":"reset","id":2}"#));
    let v = reply(dispatch(&s, &ask_line(3, "how do I bevel", "EDIT_MESH")));
    assert_eq!(v["memory"]["turns"], 1);
}

#[test]
fn an_llm_job_carries_the_history_oldest_first() {
    let s = with_key();
    reply(dispatch(&s, &ask_line(1, "how do I extrude", "EDIT_MESH")));
    reply(dispatch(&s, &ask_line(2, "how do I bevel", "EDIT_MESH")));
    let j = job(dispatch(
        &s,
        &ask_line(3, "how do I make a donut", "OBJECT"),
    ));
    assert_eq!(j.history.len(), 2);
    assert_eq!(j.history[0].question, "how do I extrude");
    assert_eq!(j.history[1].question, "how do I bevel");
}

#[test]
fn a_reply_after_reset_is_shown_but_not_stored() {
    let s = with_key();
    let j = job(dispatch(
        &s,
        &ask_line(1, "how do I make a donut", "OBJECT"),
    ));
    reply(dispatch(&s, r#"{"type":"reset","id":2}"#));
    let v = serde_json::to_value(s.finish_llm(j, llm_ok("Make a torus."), 10.0)).unwrap();
    assert_eq!(v["source"], "llm");
    assert_eq!(v["text"], "Make a torus.");
    assert_eq!(v["memory"]["turns"], 0);
}

#[test]
fn errors_are_not_stored() {
    let s = with_key();
    let j = job(dispatch(
        &s,
        &ask_line(1, "how do I make a donut", "OBJECT"),
    ));
    let v = serde_json::to_value(s.finish_llm(j, Err(CoreError::Timeout), 10.0)).unwrap();
    assert_eq!(v["code"], "timeout");
    let j = job(dispatch(&s, &ask_line(2, "how do I make a mug", "OBJECT")));
    assert!(j.history.is_empty());
}

#[test]
fn turns_are_stored_in_question_order_in_both_finish_orders() {
    for a_first in [true, false] {
        let s = with_key();
        let a = job(dispatch(&s, &ask_line(1, "question A donut", "OBJECT")));
        let b = job(dispatch(&s, &ask_line(2, "question B mug", "OBJECT")));
        assert!(b.ask_seq > a.ask_seq);
        if a_first {
            s.finish_llm(a, llm_ok("answer A"), 1.0);
            s.finish_llm(b, llm_ok("answer B"), 1.0);
        } else {
            s.finish_llm(b, llm_ok("answer B"), 1.0);
            s.finish_llm(a, llm_ok("answer A"), 1.0);
        }
        let next = job(dispatch(&s, &ask_line(3, "question C vase", "OBJECT")));
        let questions: Vec<&str> = next.history.iter().map(|t| t.question.as_str()).collect();
        assert_eq!(
            questions,
            ["question A donut", "question B mug"],
            "a_first={a_first}"
        );
    }
}

#[test]
fn a_follow_up_with_memory_and_a_key_goes_to_the_llm() {
    let s = with_key();
    reply(dispatch(&s, &ask_line(1, "how do I extrude", "OBJECT")));
    let j = job(dispatch(&s, &ask_line(2, "and in Edit Mode?", "OBJECT")));
    assert_eq!(j.history.len(), 1);
    let j = job(dispatch(&s, &ask_line(3, "what about edit mode", "OBJECT")));
    assert_eq!(j.history.len(), 1);
}

#[test]
fn a_follow_up_without_memory_or_key_stays_with_the_router() {
    let s = with_key();
    let v = reply(dispatch(&s, &ask_line(1, "and in Edit Mode?", "OBJECT")));
    assert_eq!(v["source"], "router");

    let s = Session::new(KeySource::Fixed(None));
    reply(dispatch(&s, &ask_line(1, "how do I extrude", "OBJECT")));
    let v = reply(dispatch(&s, &ask_line(2, "and in Edit Mode?", "OBJECT")));
    assert_eq!(v["source"], "router");
}

#[test]
fn session_debug_never_shows_the_key_or_turn_text() {
    let s = Session::new(KeySource::Fixed(Some("secret-key-xyz".into())));
    reply(dispatch(&s, &ask_line(1, "how do I extrude", "EDIT_MESH")));
    let debug = format!("{s:?}");
    assert!(!debug.contains("secret-key-xyz"), "{debug}");
    assert!(!debug.contains("extrude"), "{debug}");
}
