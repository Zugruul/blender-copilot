//! Tests for the session: memory across asks, follow-ups and late LLM
//! replies.

use copilot_core::error::CoreError;
use copilot_core::highlight::Highlight;
use copilot_core::llm::{KeySource, LlmAnswer};
use copilot_core::protocol::{dispatch, Dispatch, LlmJob};
use copilot_core::provider::ProviderId;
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
        Dispatch::Voice(job) => panic!("expected a reply, got {job:?}"),
        Dispatch::Task(task) => panic!("expected a reply, got {task:?}"),
    }
}

fn job(d: Dispatch) -> LlmJob {
    match d {
        Dispatch::Llm(job) => job,
        other => panic!("expected the LLM path, got {other:?}"),
    }
}

fn llm_ok(text: &str) -> Result<LlmAnswer, CoreError> {
    Ok(LlmAnswer {
        text: text.to_string(),
        highlight: Highlight::None,
        provider: ProviderId::Xai,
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
    assert_eq!(v["memory"]["budget"], 6000);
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

fn llm_guide(text: &str) -> Result<LlmAnswer, CoreError> {
    Ok(LlmAnswer {
        steps: Some(vec![
            json!({"text": format!("{text} one")}),
            json!({"text": format!("{text} two")}),
        ]),
        ..llm_ok(text).unwrap()
    })
}

fn guide_id(v: &Value) -> String {
    v["guide"]["id"].as_str().unwrap().to_string()
}

#[test]
fn a_recipe_question_starts_a_router_guide() {
    let s = with_key();
    let v = reply(dispatch(&s, &ask_line(1, "make it pointy", "OBJECT")));
    assert_eq!(v["intent"], "make_point");
    assert_eq!(v["guide"]["step"], 1);
    assert_eq!(v["guide"]["total"], 3);
    assert_eq!(v["guide"]["steps"].as_array().unwrap().len(), 3);
    let id = guide_id(&v);
    let progress = json!({"type": "progress", "id": 2, "guide": id,
                          "context": {"mode": "EDIT_MESH", "select_mode": ["VERT"],
                                      "edit_counts": {"verts": 8, "edges": 12, "faces": 6}}});
    let v = reply(dispatch(&s, &progress.to_string()));
    assert_eq!(v["type"], "guide_step");
    assert_eq!(v["step"], 2);
    assert_eq!(v["done"], false);
    assert!(v.get("stale").is_none());
    let goto = json!({"type": "guide_goto", "id": 3, "guide": id, "step": 1,
                      "context": {"mode": "EDIT_MESH"}});
    let v = reply(dispatch(&s, &goto.to_string()));
    assert_eq!(v["step"], 1);
    let cancel = json!({"type": "guide_cancel", "id": 4, "guide": id});
    let v = reply(dispatch(&s, &cancel.to_string()));
    assert_eq!(v["done"], true);
    assert_eq!(v["cancelled"], true);
    let v = reply(dispatch(&s, &cancel.to_string()));
    assert_eq!(v["stale"], true);
}

#[test]
fn a_guide_finishes_and_then_is_stale() {
    let s = with_key();
    let v = reply(dispatch(&s, &ask_line(1, "make it pointy", "EDIT_MESH")));
    let id = guide_id(&v);
    // Already in Edit Mode: step 1 is skipped.
    assert_eq!(v["guide"]["step"], 2);
    let face = json!({"mode": "EDIT_MESH", "select_mode": ["FACE"], "op_seq": 3,
                      "edit_counts": {"verts": 4, "edges": 4, "faces": 1}});
    let v = reply(dispatch(
        &s,
        &json!({"type": "progress", "id": 2, "guide": id, "context": face}).to_string(),
    ));
    assert_eq!(v["step"], 3);
    let merged = json!({"mode": "EDIT_MESH", "select_mode": ["VERT"], "op_seq": 4,
                        "recent_operators": [{"id": "MESH_OT_merge", "name": "Merge"}],
                        "edit_counts": {"verts": 1, "edges": 0, "faces": 0}});
    let v = reply(dispatch(
        &s,
        &json!({"type": "progress", "id": 3, "guide": id, "context": merged}).to_string(),
    ));
    assert_eq!(v["done"], true);
    assert!(v.get("cancelled").is_none());
    let v = reply(dispatch(
        &s,
        &json!({"type": "progress", "id": 4, "guide": id, "context": {}}).to_string(),
    ));
    assert_eq!(v["stale"], true);
}

#[test]
fn reset_clears_the_guide() {
    let s = with_key();
    let v = reply(dispatch(&s, &ask_line(1, "make it pointy", "OBJECT")));
    let id = guide_id(&v);
    reply(dispatch(&s, r#"{"type":"reset","id":2}"#));
    let v = reply(dispatch(
        &s,
        &json!({"type": "guide_cancel", "id": 3, "guide": id}).to_string(),
    ));
    assert_eq!(v["stale"], true);
}

#[test]
fn an_llm_guide_installs_and_a_late_one_never_replaces_a_router_guide() {
    let s = with_key();
    let j = job(dispatch(
        &s,
        &ask_line(1, "how do I make a donut", "OBJECT"),
    ));
    let v = serde_json::to_value(s.finish_llm(j, llm_guide("donut"), 1.0)).unwrap();
    assert_eq!(v["guide"]["total"], 2);

    let s = with_key();
    let j = job(dispatch(
        &s,
        &ask_line(1, "how do I make a donut", "OBJECT"),
    ));
    let router = reply(dispatch(&s, &ask_line(2, "make it pointy", "OBJECT")));
    let v = serde_json::to_value(s.finish_llm(j, llm_guide("donut"), 1.0)).unwrap();
    assert_eq!(v["text"], "donut", "the text still shows");
    assert!(v.get("guide").is_none(), "{v}");
    let cancel = json!({"type": "guide_cancel", "id": 3, "guide": guide_id(&router)});
    assert_eq!(reply(dispatch(&s, &cancel.to_string()))["cancelled"], true);
}

#[test]
fn an_llm_guide_after_cancel_or_reset_is_not_installed() {
    for stop in [
        r#"{"type":"reset","id":9}"#.to_string(),
        "cancel".to_string(),
    ] {
        let s = with_key();
        let router = reply(dispatch(&s, &ask_line(1, "make it pointy", "OBJECT")));
        let j = job(dispatch(
            &s,
            &ask_line(2, "how do I make a donut", "OBJECT"),
        ));
        let line = if stop == "cancel" {
            json!({"type": "guide_cancel", "id": 9, "guide": guide_id(&router)}).to_string()
        } else {
            stop.clone()
        };
        reply(dispatch(&s, &line));
        let v = serde_json::to_value(s.finish_llm(j, llm_guide("donut"), 1.0)).unwrap();
        assert!(v.get("guide").is_none(), "{stop}: {v}");
    }
}

#[test]
fn the_newest_llm_guide_wins_in_both_finish_orders() {
    for a_first in [true, false] {
        let s = with_key();
        let a = job(dispatch(&s, &ask_line(1, "question A donut", "OBJECT")));
        let b = job(dispatch(&s, &ask_line(2, "question B mug", "OBJECT")));
        let (va, vb) = if a_first {
            let va = serde_json::to_value(s.finish_llm(a, llm_guide("A"), 1.0)).unwrap();
            let vb = serde_json::to_value(s.finish_llm(b, llm_guide("B"), 1.0)).unwrap();
            (va, vb)
        } else {
            let vb = serde_json::to_value(s.finish_llm(b, llm_guide("B"), 1.0)).unwrap();
            let va = serde_json::to_value(s.finish_llm(a, llm_guide("A"), 1.0)).unwrap();
            (va, vb)
        };
        let b_id = guide_id(&vb);
        if !a_first {
            assert!(va.get("guide").is_none(), "A must not install after B");
        }
        let cancel = json!({"type": "guide_cancel", "id": 5, "guide": b_id});
        assert_eq!(
            reply(dispatch(&s, &cancel.to_string()))["cancelled"],
            true,
            "a_first={a_first}"
        );
    }
}

#[test]
fn f4_no_key_and_no_intent_answers_at_once_with_did_you_mean() {
    let s = Session::new(KeySource::Fixed(None));
    let v = reply(dispatch(
        &s,
        &ask_line(1, "how do I round off the corners?", "EDIT_MESH"),
    ));
    assert_eq!(v["code"], "missing_key");
    let text = v["text"].as_str().unwrap();
    assert!(text.contains("Did you mean: Bevel (Ctrl+B)"), "{text}");
    assert!(text.contains("setx XAI_API_KEY"), "{text}");
    // No word in common: no suggestion, the key help stays.
    let v = reply(dispatch(
        &s,
        &ask_line(2, "what is the meaning of life?", "OBJECT"),
    ));
    assert_eq!(v["code"], "missing_key");
    assert!(!v["text"].as_str().unwrap().contains("Did you mean"), "{v}");
    // "blender" is in every question; it must not suggest "save blend file".
    let v = reply(dispatch(
        &s,
        &ask_line(4, "write me a haiku about blender", "OBJECT"),
    ));
    assert!(!v["text"].as_str().unwrap().contains("Did you mean"), "{v}");
    // With a key the question still goes to the LLM.
    let _ = job(dispatch(
        &with_key(),
        &ask_line(3, "how do I round off the corners?", "EDIT_MESH"),
    ));
}

// -- Providers -------------------------------------------------------------------

fn ask_with(id: u64, question: &str, provider: &str, model: Option<&str>) -> String {
    let mut line = json!({"v": 2, "id": id, "type": "ask", "question": question,
        "context": {"mode": "OBJECT"}, "llm": {"provider": provider}});
    if let Some(model) = model {
        line["llm"]["model"] = json!(model);
    }
    line.to_string()
}

fn only_anthropic() -> Session {
    Session::new(KeySource::Only(vec![(ProviderId::Anthropic, "k".into())]))
}

#[test]
fn the_llm_job_carries_the_chosen_provider_and_model() {
    let s = only_anthropic();
    let j = job(dispatch(
        &s,
        &ask_with(
            1,
            "why is my normal map inverted?",
            "anthropic",
            Some("claude-sonnet-5-5"),
        ),
    ));
    assert_eq!(j.choice.provider, ProviderId::Anthropic);
    assert_eq!(j.choice.model, "claude-sonnet-5-5");
}

#[test]
fn no_key_for_the_chosen_provider_names_it_and_the_router_still_answers() {
    let s = only_anthropic();
    let v = reply(dispatch(
        &s,
        &ask_with(1, "why is my normal map inverted?", "openai", None),
    ));
    assert_eq!(v["code"], "missing_key");
    let text = v["text"].as_str().unwrap();
    assert!(
        text.contains("OpenAI") && text.contains("OPENAI_API_KEY"),
        "{text}"
    );
    let v = reply(dispatch(
        &s,
        &ask_with(2, "how do I extrude?", "openai", None),
    ));
    assert_eq!(v["source"], "router");
}

#[test]
fn an_unknown_provider_is_a_bad_request() {
    let v = reply(dispatch(&with_key(), &ask_with(1, "why?", "gemini", None)));
    assert_eq!(v["code"], "bad_request");
}

#[test]
fn status_lists_each_provider_with_its_key_state_and_models_but_no_key() {
    let s = Session::new(KeySource::Only(vec![(
        ProviderId::Xai,
        "secret-xyz".into(),
    )]));
    let v = reply(dispatch(&s, r#"{"v":2,"type":"status","id":7}"#));
    assert_eq!(v["type"], "status");
    assert_eq!(v["id"], 7);
    let providers = v["providers"].as_array().unwrap();
    let ids: Vec<&str> = providers
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["xai", "anthropic", "openai"]);
    let keys: Vec<bool> = providers
        .iter()
        .map(|p| p["key"].as_bool().unwrap())
        .collect();
    assert_eq!(keys, [true, false, false]);
    assert_eq!(providers[1]["env_var"], "ANTHROPIC_API_KEY");
    assert_eq!(providers[1]["default_model"], "claude-haiku-5-5");
    assert!(providers[2]["models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m == "gpt-6-luna"));
    assert!(!v.to_string().contains("secret-xyz"));
}

#[test]
fn llm_answers_carry_session_totals_per_provider() {
    let s = Session::new(KeySource::Fixed(Some("k".into())));
    let a = job(dispatch(
        &s,
        &ask_with(1, "why is the sky blue in eevee?", "xai", None),
    ));
    s.finish_llm(a, llm_ok("one"), 100.0);
    let b = job(dispatch(
        &s,
        &ask_with(2, "why is my render black?", "anthropic", None),
    ));
    let mut answer = llm_ok("two").unwrap();
    answer.provider = ProviderId::Anthropic;
    answer.model = "claude-haiku-5-5".into();
    answer.cost_usd = Some(0.0005);
    let v = serde_json::to_value(s.finish_llm(b, Ok(answer), 300.0)).unwrap();
    let totals = v["totals"].as_array().unwrap();
    assert_eq!(totals.len(), 2, "{v}");
    assert_eq!(totals[0]["provider"], "xai");
    assert_eq!(totals[0]["answers"], 1);
    assert!((totals[0]["cost_usd"].as_f64().unwrap() - 0.001).abs() < 1e-12);
    assert_eq!(totals[1]["provider"], "anthropic");
    assert!((totals[1]["latency_ms"].as_f64().unwrap() - 300.0).abs() < 1e-9);
    assert_eq!(v["usage"]["provider"], "anthropic");
    // A reset starts a new chat but keeps the session totals.
    s.reset();
    let c = job(dispatch(&s, &ask_with(3, "why is it slow?", "xai", None)));
    let v = serde_json::to_value(s.finish_llm(c, llm_ok("three"), 50.0)).unwrap();
    assert_eq!(v["totals"][0]["answers"], 2);
}

// -- A button ask in memory (review round 1 finding 3) ----------------------------

fn button_line(id: u64, button: Value) -> String {
    json!({"v": 2, "id": id, "type": "ask", "question": "",
           "context": {"mode": "OBJECT", "button": button}})
    .to_string()
}

#[test]
fn a_button_ask_is_remembered_with_a_question_that_names_the_button() {
    let s = with_key();
    // The router answers the toolbar tool.
    let v = reply(dispatch(
        &s,
        &button_line(
            1,
            json!({"operator": "wm.tool_set_by_id",
                               "tool": "builtin.extrude_region"}),
        ),
    ));
    assert_eq!(v["source"], "router");
    let follow = job(dispatch(
        &s,
        &ask_line(2, "and what does inset do?", "OBJECT"),
    ));
    let question = &follow.history[0].question;
    assert!(question.contains("builtin.extrude_region"), "{question:?}");
    assert!(question.starts_with("About the button:"), "{question:?}");

    // The LLM answers a button the router does not know.
    let s = with_key();
    let asked = job(dispatch(
        &s,
        &button_line(3, json!({"operator": "mesh.foo_bar", "label": "Foo Bar"})),
    ));
    let _ = s.finish_llm(asked, llm_ok("Foo Bar does foo."), 1.0);
    let follow = job(dispatch(&s, &ask_line(4, "and why?", "OBJECT")));
    assert_eq!(follow.history[0].question, "About the button: Foo Bar");
}

#[test]
fn next_on_the_last_step_finishes_the_guide_as_done() {
    let s = with_key();
    let v = reply(dispatch(&s, &ask_line(1, "make it pointy", "EDIT_MESH")));
    let id = guide_id(&v);
    let total = v["guide"]["total"].as_u64().unwrap();
    // A step far past the end only clamps to the last step.
    let far = json!({"type": "guide_goto", "id": 2, "guide": id, "step": total + 5,
                     "context": {"mode": "EDIT_MESH"}});
    let v = reply(dispatch(&s, &far.to_string()));
    assert_eq!(
        (v["step"].as_u64(), v["done"].as_bool()),
        (Some(total), Some(false))
    );
    // Next on the last step (step total + 1) ends it as done, not cancelled.
    let next = json!({"type": "guide_goto", "id": 3, "guide": id, "step": total + 1,
                      "context": {"mode": "EDIT_MESH"}});
    let v = reply(dispatch(&s, &next.to_string()));
    assert_eq!(v["done"], true);
    assert_ne!(v["cancelled"], true, "{v}");
    assert!(v.get("stale").is_none());
    let v = reply(dispatch(&s, &next.to_string()));
    assert_eq!(v["stale"], true);
}
