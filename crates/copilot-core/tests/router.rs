//! Tests for the System 1 keyword router.

use copilot_core::context::{ActiveObject, Button, ContextSnapshot, EditCounts, Mode};
use copilot_core::highlight::Highlight;
use copilot_core::router::Router;

fn ctx(mode: Mode) -> ContextSnapshot {
    ContextSnapshot {
        mode,
        ..ContextSnapshot::default()
    }
}

fn ctx_with(mode: Mode, object_type: &str) -> ContextSnapshot {
    ContextSnapshot {
        mode,
        active_object: Some(ActiveObject {
            name: "Thing".to_string(),
            object_type: object_type.to_string(),
        }),
        selected_count: 1,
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
        ("merge", "merge vertices", "weld these", e.clone()),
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
        ("apply_scale", "apply scale", "apply transforms", o.clone()),
        (
            "proportional_editing",
            "turn on proportional editing",
            "how do I use soft selection",
            o.clone(),
        ),
        (
            "snapping",
            "how do I snap to the grid",
            "turn on snapping",
            o.clone(),
        ),
        (
            "subdivide",
            "subdivide this face",
            "how do I subdivide",
            e.clone(),
        ),
        (
            "fill_face",
            "fill the hole",
            "how do I make a face",
            e.clone(),
        ),
        (
            "bridge_loops",
            "bridge edge loops",
            "how do I bridge two loops",
            e.clone(),
        ),
        (
            "hide_unhide",
            "hide this object",
            "unhide everything",
            o.clone(),
        ),
        (
            "local_view",
            "local view",
            "isolate the selected object",
            o.clone(),
        ),
        (
            "xray",
            "toggle x-ray",
            "how do I see through the mesh",
            o.clone(),
        ),
        (
            "wireframe",
            "wireframe view",
            "show the wireframe",
            o.clone(),
        ),
        (
            "cursor_to_selected",
            "cursor to selected",
            "snap the cursor to the selection",
            o.clone(),
        ),
        ("set_origin", "set origin", "origin to geometry", o.clone()),
        (
            "parent",
            "make it the parent",
            "how do I parent objects",
            o.clone(),
        ),
        (
            "camera_view",
            "camera view",
            "look through the camera",
            o.clone(),
        ),
        (
            "render_image",
            "render an image",
            "how do I render",
            o.clone(),
        ),
        (
            "add_material",
            "add a material",
            "give it a color",
            o.clone(),
        ),
        ("uv_unwrap", "uv unwrap", "how do I unwrap this", e.clone()),
        (
            "select_linked",
            "select linked",
            "select connected faces",
            e.clone(),
        ),
        (
            "loop_select",
            "select an edge loop",
            "loop select",
            e.clone(),
        ),
        ("rename", "rename the object", "change the name", o.clone()),
        (
            "search_menu",
            "search for a command",
            "open the search menu",
            o.clone(),
        ),
        ("make_point", "make it pointy", "sharp tip", o.clone()),
        ("shade_flat", "flat shading", "low poly look", o.clone()),
        (
            "front_view",
            "front view",
            "look at it from the front",
            o.clone(),
        ),
        ("select_part", "box select", "select the top", e.clone()),
        (
            "save_render",
            "save the render",
            "save the picture",
            o.clone(),
        ),
        (
            "save_file",
            "save my work",
            "how do I save the file",
            o.clone(),
        ),
        (
            "subdivision_surface",
            "make the cube smoother",
            "add a subdivision surface",
            o,
        ),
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
fn two_different_intents_go_to_the_llm() {
    let router = Router::new();
    for question in [
        "delete modifier",
        "how do I delete a modifier",
        "how do I undo a delete",
        "how do I undo a merge",
        "how do I remove a loop cut",
        "how do I copy a modifier to another object",
    ] {
        let hit = router.route(question, &ctx(Mode::EditMesh));
        assert!(hit.is_none(), "{question:?} gave {hit:?}");
    }
}

#[test]
fn an_uncovered_target_word_goes_to_the_llm() {
    let router = Router::new();
    for question in [
        "how do I rotate the view",
        "how do I move the camera",
        "scale the uv",
        "delete a keyframe",
        "move a node",
        "duplicate the material",
        "rotate the bone",
        "extrude a curve",
        "move the viewport",
        "how do I move the origin",
        "move the pivot point",
        "move the cursor",
        "scale the texture",
        "rotate the image",
        "copy the scene",
        "join vertices",
    ] {
        let hit = router.route(question, &ctx(Mode::EditMesh));
        assert!(hit.is_none(), "{question:?} gave {hit:?}");
    }
    // A target word inside the matched phrase is fine.
    let hit = router.route("center view", &ctx(Mode::Object)).unwrap();
    assert_eq!(hit.intent_id, "frame_selected");
    let hit = router.route("add a modifier", &ctx(Mode::Object)).unwrap();
    assert_eq!(hit.intent_id, "add_modifier");
}

#[test]
fn review_examples_get_the_right_intent_or_the_llm() {
    let router = Router::new();
    let e = ctx(Mode::EditMesh);
    assert_eq!(
        router.route("remove doubles", &e).unwrap().intent_id,
        "merge"
    );
    assert_eq!(
        router.route("merge by distance", &e).unwrap().intent_id,
        "merge"
    );
    // v2: the loop_select intent answers what the PoC sent to the LLM.
    assert_eq!(
        router
            .route("how do I select an edge loop", &e)
            .unwrap()
            .intent_id,
        "loop_select"
    );
    assert_eq!(
        router.route("add an edge loop", &e).unwrap().intent_id,
        "loop_cut"
    );
}

#[test]
fn other_edit_modes_go_to_the_llm_for_mesh_tools() {
    let router = Router::new();
    for question in ["how do I extrude", "bevel", "merge vertices"] {
        let hit = router.route(
            question,
            &ctx_with(Mode::Other("EDIT_CURVE".into()), "CURVE"),
        );
        assert!(hit.is_none(), "{question:?} gave {hit:?}");
    }
}

#[test]
fn tab_hint_only_for_a_mesh() {
    let router = Router::new();
    for context in [ctx_with(Mode::Object, "CAMERA"), ctx(Mode::Object)] {
        let hit = router.route("how do I extrude", &context).unwrap();
        assert!(!hit.mode_ok);
        assert!(
            hit.text
                .contains("1. Select a mesh object first.\n2. Press Tab"),
            "{}",
            hit.text
        );
        assert_eq!(hit.highlight, Highlight::None);
    }
}

#[test]
fn a_wrong_mode_answers_with_tab_first() {
    let router = Router::new();
    let hit = router
        .route("how do I extrude?", &ctx_with(Mode::Object, "MESH"))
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

#[test]
fn each_new_intent_has_a_negative_case() {
    let router = Router::new();
    let e = ctx(Mode::EditMesh);
    let o = ctx(Mode::Object);
    let cases: &[(&str, &str, &ContextSnapshot)] = &[
        ("proportional_editing", "edit mode", &o),
        ("snapping", "snap the cursor to selected", &o),
        ("subdivide", "subdivision surface modifier", &o),
        ("fill_face", "make faces look flat", &o),
        ("bridge_loops", "add an edge loop", &e),
        ("hide_unhide", "show the sidebar", &o),
        ("local_view", "rotate the view", &o),
        ("xray", "lock the x axis", &o),
        ("wireframe", "wireframe modifier", &o),
        ("cursor_to_selected", "move the cursor", &o),
        ("set_origin", "move the origin", &o),
        ("parent", "parent the bone", &o),
        ("camera_view", "move the camera", &o),
        ("render_image", "rotate the image", &o),
        ("add_material", "paint it", &o),
        ("uv_unwrap", "scale the uv", &e),
        ("select_linked", "select all", &e),
        ("loop_select", "add a loop cut", &e),
        ("rename", "change the color", &o),
        ("search_menu", "find the sidebar", &o),
        ("make_point", "make it smaller", &o),
        ("shade_flat", "shade smooth", &o),
    ];
    for (id, question, context) in cases {
        let hit = router.route(question, context);
        assert!(
            hit.as_ref().is_none_or(|h| h.intent_id != *id),
            "{question:?} must not give {id}, got {hit:?}"
        );
    }
}

#[test]
fn target_words_inside_new_phrases_are_covered() {
    let router = Router::new();
    let o = ctx(Mode::Object);
    let e = ctx(Mode::EditMesh);
    for (question, id, context) in [
        ("camera view", "camera_view", &o),
        ("set origin", "set_origin", &o),
        ("add material", "add_material", &o),
        ("uv unwrap", "uv_unwrap", &e),
    ] {
        assert_eq!(router.route(question, context).unwrap().intent_id, id);
    }
    assert!(router.route("move the camera", &o).is_none());
}

fn with_button(mode: Mode, operator: Option<&str>, tool: Option<&str>) -> ContextSnapshot {
    ContextSnapshot {
        mode,
        button: Some(Button {
            operator: operator.map(str::to_string),
            tool: tool.map(str::to_string),
            prop: None,
            label: Some("Some Button".into()),
        }),
        ..ContextSnapshot::default()
    }
}

#[test]
fn a_toolbar_tool_routes_to_its_intent_and_outlines_the_toolbar() {
    let router = Router::new();
    let context = with_button(
        Mode::EditMesh,
        Some("wm.tool_set_by_id"),
        Some("builtin.extrude_region"),
    );
    for question in [
        "",
        "what is this?",
        "what does this do",
        "about this button",
    ] {
        let hit = router
            .route(question, &context)
            .unwrap_or_else(|| panic!("no intent for {question:?}"));
        assert_eq!(hit.intent_id, "extrude");
        assert!(hit.text.contains("press E"), "{}", hit.text);
        assert_eq!(
            hit.highlight,
            Highlight::Region {
                area_type: "VIEW_3D".into(),
                region_type: "TOOLS".into(),
                keys: vec!["E".into()],
            }
        );
    }
    for (tool, id) in [
        ("builtin.extrude_along_normals", "extrude"),
        ("builtin.inset_faces", "inset"),
        ("builtin.bevel", "bevel"),
        ("builtin.loop_cut", "loop_cut"),
        ("builtin.knife", "knife"),
        ("builtin.move", "grab"),
        ("builtin.rotate", "rotate"),
        ("builtin.scale", "scale"),
    ] {
        let context = with_button(Mode::EditMesh, Some("wm.tool_set_by_id"), Some(tool));
        assert_eq!(router.route("", &context).unwrap().intent_id, id, "{tool}");
    }
}

#[test]
fn an_unmapped_or_missing_tool_goes_to_the_llm() {
    let router = Router::new();
    let no_tool = with_button(Mode::EditMesh, Some("wm.tool_set_by_id"), None);
    assert!(router.route("", &no_tool).is_none());
    let cursor = with_button(
        Mode::Object,
        Some("WM_OT_tool_set_by_id"),
        Some("builtin.cursor"),
    );
    let hit = router.route("what is this", &cursor);
    assert!(
        hit.as_ref()
            .is_none_or(|h| h.intent_id != "cursor_to_selected"),
        "{hit:?}"
    );
    assert!(hit.is_none());
}

#[test]
fn a_button_operator_routes_in_both_id_forms() {
    let router = Router::new();
    for operator in ["mesh.extrude_region_move", "MESH_OT_extrude_region_move"] {
        let context = with_button(Mode::EditMesh, Some(operator), None);
        let hit = router.route("", &context).unwrap();
        assert_eq!(hit.intent_id, "extrude", "{operator}");
    }
    let context = with_button(Mode::Object, Some("object.shade_flat"), None);
    assert_eq!(router.route("", &context).unwrap().intent_id, "shade_flat");
    let unknown = with_button(Mode::Object, Some("object.unknown_thing"), None);
    assert!(router.route("", &unknown).is_none());
}

#[test]
fn a_real_question_with_a_button_routes_by_its_words() {
    let router = Router::new();
    let context = with_button(Mode::EditMesh, Some("mesh.bevel"), None);
    let hit = router.route("how do I extrude", &context).unwrap();
    assert_eq!(hit.intent_id, "extrude");
}

#[test]
fn a_guard_rejected_loose_match_blocks_the_router() {
    let router = Router::new();
    let e = ctx_with(Mode::EditMesh, "MESH");
    // The PoC router gives add_modifier and bevel here.
    for question in [
        "make the modifier smaller",
        "make the bevel smaller",
        "make the view smaller",
        "make the texture smaller",
        "make the image smaller",
    ] {
        let hit = router.route(question, &e);
        assert!(hit.is_none(), "{question:?} gave {hit:?}");
    }
    // Positive control: a part word in the gap is fine.
    let hit = router.route("make the top smaller", &e).unwrap();
    assert_eq!(hit.intent_id, "scale");
    assert!(hit.text.contains("top"), "{}", hit.text);
    assert!(hit.text.contains('S'), "{}", hit.text);
}

#[test]
fn an_exact_phrase_over_a_blocked_loose_span_wins() {
    let router = Router::new();
    // "make ~ flat" (scale) finds make .. flat with the gap "faces look",
    // which the guard rejects. shade_flat's exact phrase spans the same
    // tokens, so it wins instead of the block.
    let hit = router
        .route("make faces look flat", &ctx_with(Mode::Object, "MESH"))
        .unwrap();
    assert_eq!(hit.intent_id, "shade_flat");
    // The loose phrase itself works with a part word in the gap.
    let hit = router
        .route("make the bottom flat", &ctx_with(Mode::EditMesh, "MESH"))
        .unwrap();
    assert_eq!(hit.intent_id, "scale");
    assert!(hit.text.contains("bottom"), "{}", hit.text);
}

#[test]
fn an_exact_phrase_over_its_own_intents_blocked_loose_span_wins() {
    let router = Router::new();
    // "save ~ image" (save_render) finds save .. image with the gap
    // "rendered", which the guard rejects. save_render's own exact phrase
    // "save rendered image" spans the same tokens, so it routes.
    let hit = router
        .route("save rendered image", &ctx(Mode::Object))
        .unwrap();
    assert_eq!(hit.intent_id, "save_render");
}

#[test]
fn smoother_names_the_subdivision_surface_in_the_modifier_tab() {
    let router = Router::new();
    for mode in [Mode::Object, Mode::EditMesh] {
        for question in [
            "make the cube smoother",
            "how do I make it smoother",
            "add a subdivision surface modifier",
        ] {
            let hit = router
                .route(question, &ctx_with(mode.clone(), "MESH"))
                .unwrap_or_else(|| panic!("no intent for {question:?}"));
            assert_eq!(hit.intent_id, "subdivision_surface", "{question:?}");
            assert!(hit.mode_ok);
            assert!(hit.text.contains("Subdivision Surface"), "{}", hit.text);
            assert_eq!(
                hit.highlight,
                Highlight::PropertiesTab {
                    tab: "MODIFIER".to_string()
                }
            );
        }
    }
    // Smooth shading stays its own intent.
    let hit = router.route("shade smooth", &ctx(Mode::Object)).unwrap();
    assert_eq!(hit.intent_id, "shade_smooth");
}

#[test]
fn smooth_questions_about_shading_normals_vertices_or_brushes_are_not_subdivision() {
    let router = Router::new();
    for question in [
        "shade it smooth",
        "shade the object smooth",
        "make the shading smoother",
        "auto smooth",
        "smooth normals",
        "make the normals smoother",
        "smooth vertices",
        "smooth the mesh",
        "smoothen the vertices",
        "smooth brush",
        "make the brush smoother",
    ] {
        for mode in [Mode::Object, Mode::EditMesh] {
            let hit = router.route(question, &ctx_with(mode.clone(), "MESH"));
            assert!(
                hit.as_ref()
                    .is_none_or(|h| h.intent_id != "subdivision_surface"),
                "{question:?} in {mode:?} gave {hit:?}"
            );
        }
    }
}

// -- Windows newbie demo findings (docs/validation/v2-findings.md) -------------

fn edit_ctx(selected_faces: Option<u32>) -> ContextSnapshot {
    ContextSnapshot {
        edit_counts: selected_faces.map(|faces| EditCounts {
            verts: faces * 4,
            edges: faces * 4,
            faces,
        }),
        ..ctx_with(Mode::EditMesh, "MESH")
    }
}

#[test]
fn f1_part_words_in_a_row_fill_the_part_slot() {
    let router = Router::new();
    let hit = router
        .route("how do I make the middle ring bigger?", &edit_ctx(Some(1)))
        .unwrap();
    assert_eq!(hit.intent_id, "scale");
    assert!(hit.text.contains("middle ring"), "{}", hit.text);
    let hit = router
        .route("how do I pick only the bottom corners?", &edit_ctx(Some(1)))
        .unwrap();
    assert_eq!(hit.intent_id, "select_part");
    assert!(hit.text.contains("bottom corners"), "{}", hit.text);
}

#[test]
fn f2_pointy_at_the_bottom_names_the_bottom_face() {
    let hit = Router::new()
        .route("how do I make it pointy at the bottom?", &edit_ctx(Some(1)))
        .unwrap();
    assert_eq!(hit.intent_id, "make_point");
    assert!(hit.text.contains("bottom face"), "{}", hit.text);
    assert!(!hit.text.contains("top"), "{}", hit.text);
}

#[test]
fn f3_new_intents_have_their_keys_and_highlights() {
    let router = Router::new();
    let o = ctx_with(Mode::Object, "MESH");
    let front = router
        .route("how do I look at it from the front?", &o)
        .unwrap();
    assert_eq!(front.intent_id, "front_view");
    assert!(front.text.contains("Numpad 1"), "{}", front.text);
    let select = router
        .route("how do I select the top?", &edit_ctx(Some(1)))
        .unwrap();
    assert!(
        select.text.contains("Alt+Z") && select.text.contains("B"),
        "{}",
        select.text
    );
    let picture = router
        .route("how do I take a picture of my gem?", &o)
        .unwrap();
    assert_eq!(picture.intent_id, "render_image");
    assert!(picture.text.contains("Output"), "{}", picture.text);
    let save_render = router.route("how do I save the picture?", &o).unwrap();
    assert!(
        save_render.text.contains("Shift+Alt+S"),
        "{}",
        save_render.text
    );
    let save = router.route("how do I save my work?", &o).unwrap();
    assert_eq!(save.intent_id, "save_file");
    assert!(save.text.contains("Ctrl+S"), "{}", save.text);
    assert_eq!(
        save.highlight,
        Highlight::Key {
            keys: vec!["Ctrl".to_string(), "S".to_string()]
        }
    );
}

#[test]
fn f5_edit_mode_answers_say_how_to_select_when_nothing_is_selected() {
    let router = Router::new();
    let none = router
        .route("how do I extrude?", &edit_ctx(Some(0)))
        .unwrap();
    assert!(none.text.contains("Shift+click"), "{}", none.text);
    let unknown = router.route("how do I extrude?", &edit_ctx(None)).unwrap();
    assert!(unknown.text.contains("Shift+click"), "{}", unknown.text);
    let some = router
        .route("how do I extrude?", &edit_ctx(Some(1)))
        .unwrap();
    assert!(!some.text.contains("Shift+click"), "{}", some.text);
    // Object Mode answers get no hint.
    let object = router
        .route("how do I scale?", &ctx_with(Mode::Object, "MESH"))
        .unwrap();
    assert!(!object.text.contains("Shift+click"), "{}", object.text);
}

#[test]
fn f7_answers_give_the_key_once() {
    let router = Router::new();
    let e = edit_ctx(Some(1));
    let o = ctx_with(Mode::Object, "MESH");
    for (question, ctx, key) in [
        ("how do I extrude?", &e, "E"),
        ("how do I scale?", &o, "S"),
        ("how do I bevel?", &e, "Ctrl+B"),
        ("how do I merge?", &e, "M"),
        ("shade flat", &o, "Right-click"),
    ] {
        let text = router.route(question, ctx).unwrap().text;
        let count = text.matches(&format!("ress {key}")).count()
            + text.matches(&format!("{key} the")).count();
        assert_eq!(count, 1, "{question:?}: {text}");
    }
}

#[test]
fn f8_a_direction_word_names_the_axis_and_the_sign() {
    let router = Router::new();
    let e = edit_ctx(Some(1));
    for (question, axis, sign) in [
        ("how do I move the point down?", "Z", "-"),
        ("move it up", "Z", ""),
        ("move it left", "X", "-"),
        ("move it to the right", "X", ""),
    ] {
        let hit = router.route(question, &e).unwrap();
        assert_eq!(hit.intent_id, "grab", "{question:?}");
        assert!(
            hit.text.contains(&format!("then {axis}")),
            "{question:?}: {}",
            hit.text
        );
        assert!(
            hit.text.contains(&format!("type {sign}1")),
            "{question:?}: {}",
            hit.text
        );
    }
    let plain = router.route("how do I move it?", &e).unwrap();
    assert!(plain.text.contains("X, Y or Z"), "{}", plain.text);
}
