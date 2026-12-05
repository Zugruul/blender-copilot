//! Tests for the System 1 keyword router.

use copilot_core::context::{ContextSnapshot, Mode};
use copilot_core::highlight::Highlight;
use copilot_core::router::Router;

fn ctx(mode: Mode) -> ContextSnapshot {
    ContextSnapshot {
        mode,
        ..ContextSnapshot::default()
    }
}

/// Two phrasings per intent, each asked in a mode where the intent is valid.
fn cases() -> Vec<(&'static str, &'static str, &'static str, Mode)> {
    let e = Mode::EditMesh;
    let o = Mode::Object;
    vec![
        (
            "extrude",
            "how do I extrude?",
            "Extrude this face",
            e.clone(),
        ),
        ("inset", "how to inset a face", "inset faces", e.clone()),
        (
            "bevel",
            "How do I bevel an edge?",
            "make rounded edges",
            e.clone(),
        ),
        (
            "loop_cut",
            "add a loop cut",
            "how do I add an edge loop",
            e.clone(),
        ),
        ("knife", "use the knife", "knife tool please", e.clone()),
        ("grab", "how do I move it", "grab the vertex", o.clone()),
        ("rotate", "rotate the cube", "change rotation", o.clone()),
        (
            "scale",
            "how do I scale this",
            "resize the object",
            o.clone(),
        ),
        (
            "toggle_edit_mode",
            "go to edit mode",
            "back to object mode",
            o.clone(),
        ),
        (
            "select_mode",
            "face select",
            "how do I select vertices",
            e.clone(),
        ),
        ("select_all", "select all", "deselect everything", o.clone()),
        (
            "add_object",
            "add a cube",
            "how do I add a new object",
            o.clone(),
        ),
        ("delete", "delete this", "remove the object", o.clone()),
        ("duplicate", "duplicate it", "make a copy", o.clone()),
        ("join", "join two objects", "combine objects", o.clone()),
        ("separate", "separate this part", "split mesh", e.clone()),
        ("merge", "merge vertices", "weld these", e),
        (
            "shade_smooth",
            "shade smooth",
            "how do I get smooth shading",
            o.clone(),
        ),
        (
            "frame_selected",
            "frame selected",
            "zoom to selected",
            o.clone(),
        ),
        (
            "toggle_sidebar",
            "open the sidebar",
            "show the N-panel",
            o.clone(),
        ),
        ("undo", "undo that", "go back one step", o.clone()),
        (
            "add_modifier",
            "add a modifier",
            "where are modifiers?",
            o.clone(),
        ),
        ("apply_scale", "apply scale", "apply transforms", o),
    ]
}

#[test]
fn every_intent_is_hit_by_two_phrasings() {
    let router = Router::new();
    let all = cases();
    for (id, first, second, mode) in &all {
        for question in [first, second] {
            let hit = router
                .route(question, &ctx(mode.clone()))
                .unwrap_or_else(|| panic!("no intent for {question:?}"));
            assert_eq!(hit.intent_id, *id, "question {question:?}");
            assert!(hit.mode_ok, "question {question:?} in {mode:?}");
            assert!(!hit.text.is_empty());
        }
    }
    // Every intent of the table has a test case.
    let mut tested: Vec<&str> = all.iter().map(|c| c.0).collect();
    tested.sort_unstable();
    let mut ids = router.intent_ids();
    ids.sort_unstable();
    assert_eq!(tested, ids);
    assert!(
        ids.len() >= 20,
        "plan asks for ~20 intents, got {}",
        ids.len()
    );
}

#[test]
fn a_question_without_keywords_goes_to_the_llm() {
    let router = Router::new();
    assert!(router
        .route("how do I make a donut?", &ctx(Mode::Object))
        .is_none());
    assert!(router.route("", &ctx(Mode::Object)).is_none());
}

#[test]
fn why_questions_and_long_questions_go_to_the_llm() {
    let router = Router::new();
    assert!(router
        .route("why does extrude look wrong", &ctx(Mode::EditMesh))
        .is_none());
    let long = "I tried to extrude but then the whole thing went dark and the normals look \
                flipped what now";
    assert!(router.route(long, &ctx(Mode::EditMesh)).is_none());
}

#[test]
fn the_longer_phrase_wins() {
    let router = Router::new();
    let hit = router.route("apply scale", &ctx(Mode::Object)).unwrap();
    assert_eq!(hit.intent_id, "apply_scale");
    let hit = router.route("merge objects", &ctx(Mode::Object)).unwrap();
    assert_eq!(hit.intent_id, "join");
}

#[test]
fn a_tie_goes_to_the_earlier_intent_in_the_table() {
    let router = Router::new();
    // "delete" and "modifier" both match one word; delete comes first in the table.
    let ids = router.intent_ids();
    let pos = |id: &str| ids.iter().position(|i| *i == id).unwrap();
    assert!(pos("delete") < pos("add_modifier"));
    let hit = router.route("delete modifier", &ctx(Mode::Object)).unwrap();
    assert_eq!(hit.intent_id, "delete");
}

#[test]
fn a_wrong_mode_answers_with_tab_first() {
    let router = Router::new();
    let hit = router
        .route("how do I extrude?", &ctx(Mode::Object))
        .unwrap();
    assert_eq!(hit.intent_id, "extrude");
    assert!(!hit.mode_ok);
    assert!(hit.text.contains("Tab"), "{}", hit.text);
    assert_eq!(
        hit.highlight,
        Highlight::Key {
            keys: vec!["Tab".to_string()]
        }
    );

    let hit = router.route("join objects", &ctx(Mode::EditMesh)).unwrap();
    assert!(!hit.mode_ok);
    assert!(hit.text.contains("Object Mode"), "{}", hit.text);

    let hit = router
        .route("extrude", &ctx(Mode::Other("SCULPT".into())))
        .unwrap();
    assert!(!hit.mode_ok);
    assert!(hit.text.contains("Edit Mode"), "{}", hit.text);
}

#[test]
fn highlights_follow_the_plan() {
    let router = Router::new();
    let hit = router.route("extrude", &ctx(Mode::EditMesh)).unwrap();
    assert_eq!(
        hit.highlight,
        Highlight::ViewportPoint {
            keys: vec!["E".to_string()]
        }
    );
    let hit = router.route("add a modifier", &ctx(Mode::Object)).unwrap();
    assert_eq!(
        hit.highlight,
        Highlight::PropertiesTab {
            tab: "MODIFIER".to_string()
        }
    );
    let hit = router.route("bevel", &ctx(Mode::EditMesh)).unwrap();
    assert_eq!(
        hit.highlight,
        Highlight::ViewportPoint {
            keys: vec!["Ctrl".to_string(), "B".to_string()]
        }
    );
}
