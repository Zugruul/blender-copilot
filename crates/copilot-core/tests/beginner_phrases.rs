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
    // Windows newbie demo (docs/validation/v2-findings.md F1-F3), exact words.
    (
        "how do I change the shape of the cube?",
        O,
        0,
        true,
        "toggle_edit_mode",
    ),
    (
        "how do I look at it from the front?",
        O,
        0,
        true,
        "front_view",
    ),
    ("how do I make the middle ring bigger?", E, 0, true, "scale"),
    (
        "how do I pick only the bottom corners?",
        E,
        0,
        true,
        "select_part",
    ),
    (
        "how do I make it pointy at the bottom?",
        E,
        0,
        true,
        "make_point",
    ),
    ("how do I select the top?", E, 0, true, "select_part"),
    (
        "how do I take a picture of my gem?",
        O,
        0,
        true,
        "render_image",
    ),
    ("how do I save the picture?", O, 0, true, "save_render"),
    ("how do I save my work?", O, 0, true, "save_file"),
    ("front view", O, 0, true, "front_view"),
    ("box select", E, 0, true, "select_part"),
    ("save the render", O, 0, true, "save_render"),
    ("save file", O, 0, true, "save_file"),
    // A filler word between the phrase words (review round 1 finding 4).
    ("save my picture", O, 0, true, "save_render"),
    ("save my render", O, 0, true, "save_render"),
    ("render my image", O, 0, true, "render_image"),
    ("how do I save this image?", O, 0, true, "save_render"),
    ("save my file", O, 0, true, "save_file"),
    // The class: "my" between a verb and its object (sweep of every two-word phrase).
    ("how do I round my edges?", E, 0, true, "bevel"),
    ("select my faces", E, 0, true, "select_mode"),
    ("join my objects", O, 0, true, "join"),
    ("apply my scale", O, 0, true, "apply_scale"),
    ("reset my scale", O, 0, true, "apply_scale"),
    ("unwrap my uv", E, 0, true, "uv_unwrap"),
    ("change my color", O, 0, true, "add_material"),
    ("set my origin", O, 0, true, "set_origin"),
    ("take my picture", O, 0, true, "render_image"),
    ("make my modifier smaller", O, 0, true, "llm"),
    // Negative rows for the demo words.
    ("change the shape of the brush", O, 0, true, "llm"),
    ("look at the front of the camera", O, 0, true, "llm"),
    ("save the material", O, 0, true, "llm"),
    ("select the top of the modifier stack", E, 0, true, "llm"),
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
                other => panic!("set-up turn did not get a reply: {other:?}"),
            }
        }
        let got = match dispatch(&session, &line(1, question, mode)) {
            Dispatch::Llm(_) => "llm".to_string(),
            Dispatch::Voice(_) => "voice".to_string(),
            Dispatch::Task(_) => "task".to_string(),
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

/// Every question of the newbie demo reaches a router intent without a key.
#[test]
fn every_newbie_demo_question_reaches_the_router_without_a_key() {
    let demo: &[(&str, &str)] = &[
        ("how do I change the shape of the cube?", O),
        ("how do I look at it from the front?", O),
        ("how do I cut a ring around the middle?", E),
        ("how do I make a loop cut?", E),
        ("how do I make the middle ring bigger?", E),
        ("how do I resize it?", E),
        ("how do I pick only the bottom corners?", E),
        ("how do I make it pointy at the bottom?", E),
        ("how do I merge these corners into one point?", E),
        ("how do I move the point down?", E),
        ("how do I select the top?", E),
        ("how do I make the top smaller?", E),
        ("how do I leave edit mode?", E),
        ("how do I make the faces look flat?", O),
        ("how do I give it a color?", O),
        ("how do I take a picture of my gem?", O),
        ("how do I save the picture?", O),
        ("how do I save my work?", O),
    ];
    let mut misses = Vec::new();
    for (question, mode) in demo {
        let session = Session::new(KeySource::Fixed(None));
        match dispatch(&session, &line(1, question, mode)) {
            Dispatch::Reply(r) => {
                let v = serde_json::to_value(r).unwrap();
                if v["source"] != "router" {
                    misses.push(format!("{question:?}: {}", v["text"]));
                }
            }
            other => misses.push(format!("{question:?}: {other:?}")),
        }
    }
    assert!(misses.is_empty(), "\n{}", misses.join("\n"));
}
