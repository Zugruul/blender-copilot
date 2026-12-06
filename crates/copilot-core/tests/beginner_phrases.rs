//! Beginner words: questions asked by a learner who does not know Blender's
//! words, with the intent (or guide, or "llm") they must reach.
//!
//! Rows come from plan section 6a and the Windows newbie demo (a low-poly
//! jewel). Each row: question, mode, stored turns before the question,
//! whether an API key is set, the expected intent or "llm".

use copilot_core::llm::KeySource;
use copilot_core::protocol::{dispatch, Dispatch};
use copilot_core::session::Session;
use serde_json::json;

const E: &str = "EDIT_MESH";
const O: &str = "OBJECT";

/// (question, mode, turns, key, expected)
const ROWS: &[(&str, &str, usize, bool, &str)] = &[
    // Section 6a table.
    ("make the top smaller", E, 0, true, "scale"),
    ("shrink the top", E, 0, true, "scale"),
    ("make it thinner", O, 0, true, "scale"),
    ("make it pointy", O, 0, true, "make_point"),
    ("make a point", O, 0, true, "make_point"),
    ("sharp tip", O, 0, true, "make_point"),
    ("cut a ring around the middle", E, 0, true, "loop_cut"),
    ("add a line around", E, 0, true, "loop_cut"),
    ("cut around", E, 0, true, "loop_cut"),
    ("make faces look flat", O, 0, true, "shade_flat"),
    ("faceted look", O, 0, true, "shade_flat"),
    ("low poly look", O, 0, true, "shade_flat"),
    ("flat shading", O, 0, true, "shade_flat"),
    ("give it a color", O, 0, true, "add_material"),
    ("colour it", O, 0, true, "add_material"),
    ("change the color", O, 0, true, "add_material"),
    ("make it taller", O, 0, true, "scale"),
    ("stretch it up", O, 0, true, "scale"),
    ("pull the top up", E, 0, true, "grab"),
    ("make the bottom flat", E, 0, true, "scale"),
    // Jewel steps.
    ("add a cylinder", O, 0, true, "add_object"),
    ("merge the top", E, 0, true, "merge"),
    // Negative rows: the gap holds a target word or another intent's word.
    ("make the view smaller", E, 0, true, "llm"),
    ("make the texture smaller", E, 0, true, "llm"),
    ("make the modifier smaller", E, 0, true, "llm"),
    ("make the image smaller", E, 0, true, "llm"),
    ("make the bevel smaller", E, 0, true, "llm"),
    // Vague words stay with the LLM.
    ("paint it", O, 0, true, "llm"),
    ("vertex color", O, 0, true, "llm"),
    // Follow-ups.
    ("and in Edit Mode?", O, 1, true, "llm"),
    ("and in Edit Mode?", O, 0, true, "toggle_edit_mode"),
    ("and in Edit Mode?", O, 1, false, "toggle_edit_mode"),
];

fn line(id: u64, question: &str, mode: &str) -> String {
    json!({"v": 2, "id": id, "type": "ask", "question": question,
           "context": {"mode": mode, "active_object": {"name": "Cube", "type": "MESH"},
                       "selected_count": 1}})
    .to_string()
}

#[test]
fn beginner_rows_reach_their_intent() {
    let mut failures = Vec::new();
    for (question, mode, turns, key, expected) in ROWS {
        let keys = KeySource::Fixed(key.then(|| "k".to_string()));
        let session = Session::new(keys);
        for n in 0..*turns {
            // A stored router turn before the question.
            match dispatch(&session, &line(100 + n as u64, "how do I extrude", E)) {
                Dispatch::Reply(_) => {}
                Dispatch::Llm(_) => panic!("set-up turn went to the LLM"),
            }
        }
        let got = match dispatch(&session, &line(1, question, mode)) {
            Dispatch::Llm(_) => "llm".to_string(),
            Dispatch::Reply(r) => {
                let v = serde_json::to_value(r).unwrap();
                v["intent"].as_str().unwrap_or("none").to_string()
            }
        };
        if got != *expected {
            failures.push(format!(
                "{question:?} ({mode}, {turns} turns, key {key}): {got}, want {expected}"
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
