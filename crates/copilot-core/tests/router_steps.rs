//! Router answers come as short numbered steps, one action each, like the
//! LLM answers.

use copilot_core::context::{ActiveObject, ContextSnapshot, Mode};
use copilot_core::router::{format_steps, Router};

fn ctx(mode: Mode) -> ContextSnapshot {
    ContextSnapshot {
        mode,
        active_object: Some(ActiveObject {
            name: "Cube".into(),
            object_type: "MESH".into(),
        }),
        ..ContextSnapshot::default()
    }
}

#[test]
fn a_comma_list_becomes_numbered_steps() {
    assert_eq!(
        format_steps("Extrude: Select faces or edges, press E, move the mouse, click to confirm."),
        "Extrude:\n1. Select faces or edges.\n2. Press E.\n3. Move the mouse.\n4. Click to confirm."
    );
}

#[test]
fn the_wrong_mode_answer_keeps_its_intro_line() {
    assert_eq!(
        format_steps(
            "Extrude works in Edit Mode. First press Tab to enter Edit Mode, then: Select faces \
             or edges, press E, move the mouse, click to confirm."
        ),
        "Extrude works in Edit Mode.\n1. Press Tab to enter Edit Mode.\n2. Select faces or \
         edges.\n3. Press E.\n4. Move the mouse.\n5. Click to confirm."
    );
}

#[test]
fn a_bracket_and_a_then_stay_with_their_step() {
    assert_eq!(
        format_steps(
            "Loop cut: Press Ctrl+R, hover a side edge to preview the loop, click, then press \
             Enter (or slide and click)."
        ),
        "Loop cut:\n1. Press Ctrl+R.\n2. Hover a side edge to preview the loop.\n3. Click.\n4. \
         Press Enter (or slide and click)."
    );
}

#[test]
fn a_key_prefix_and_the_select_hint_are_steps_too() {
    assert_eq!(
        format_steps("Inset faces: press I. Select faces, move the mouse inward, click to confirm. To select: click, Shift+click to add, B to drag a box, A for all."),
        "Inset faces:\n1. Press I.\n2. Select faces.\n3. Move the mouse inward.\n4. Click to \
         confirm.\n5. To select: click, Shift+click to add, B to drag a box, A for all."
    );
}

#[test]
fn a_single_action_or_numbered_text_stays() {
    assert_eq!(format_steps("Delete: press X."), "Delete: press X.");
    let numbered = "1. Press Tab.\n2. Press 3.";
    assert_eq!(format_steps(numbered), numbered);
}

#[test]
fn each_step_is_short() {
    let text = format_steps(
        "Bevel: Select edges, press Ctrl+B, move the mouse, scroll for more segments, click.",
    );
    for line in text.lines().skip(1) {
        assert!(line.split_whitespace().count() <= 13, "{line}");
    }
}

#[test]
fn routed_answers_come_as_numbered_steps() {
    let router = Router::new();
    let m = router
        .route("how do I extrude?", &ctx(Mode::EditMesh))
        .unwrap();
    assert!(m.text.starts_with("Extrude:\n1. "), "{}", m.text);
    let m = router
        .route("how do I extrude?", &ctx(Mode::Object))
        .unwrap();
    assert!(
        m.text
            .starts_with("Extrude works in Edit Mode.\n1. Press Tab"),
        "{}",
        m.text
    );
}
