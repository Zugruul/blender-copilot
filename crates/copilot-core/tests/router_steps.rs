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

#[test]
fn a_lead_in_goes_with_the_next_action_and_a_note_is_its_own_line() {
    assert_eq!(
        format_steps(
            "Save your work: press Ctrl+S. The first time, pick a folder and a name, click Save. \
             Ctrl+S again saves over it."
        ),
        "Save your work:\n1. Press Ctrl+S.\n2. The first time, pick a folder and a name.\n3. \
         Click Save.\n4. Ctrl+S again saves over it."
    );
    assert_eq!(
        format_steps(
            "View from the front: hover the 3D viewport and press Numpad 1. Numpad 3 is the side, \
             Numpad 7 the top. No numpad: click the -Y circle of the axis gizmo."
        ),
        "View from the front:\n1. Hover the 3D viewport and press Numpad 1.\n2. Numpad 3 is \
         the side, Numpad 7 the top.\n3. No numpad: click the -Y circle of the axis gizmo."
    );
}

#[test]
fn an_intro_that_says_works_in_and_a_long_title_stay_heads() {
    let text = format_steps(
        "Select part of the mesh works in Edit Mode. First press Tab to enter Edit Mode, then: \
         press B and drag a box around the top. Or click one and Shift+click to add more.",
    );
    assert_eq!(
        text,
        "Select part of the mesh works in Edit Mode.\n1. Press Tab to enter Edit Mode.\n2. Press \
         B and drag a box around the top, or click one and Shift+click to add more."
    );
    assert_eq!(
        format_steps(
            "Switch between Object Mode and Edit Mode: hover the 3D viewport and press Tab."
        ),
        "Switch between Object Mode and Edit Mode: hover the 3D viewport and press Tab."
    );
    assert_eq!(
        format_steps("Render an image: set the size in the Output tab. Press F12; use Image > Save As to keep it."),
        "Render an image:\n1. Set the size in the Output tab.\n2. Press F12.\n3. Use Image > \
         Save As to keep it."
    );
}
