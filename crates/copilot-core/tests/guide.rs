//! Tests for multi-step guides: checks, the skip rule, OperatorRanSince,
//! Back and Next with the fingerprint, recipes and LLM steps.

use copilot_core::context::{
    ActiveObject, ContextSnapshot, EditCounts, Mode, RecentOperator, Selection,
};
use copilot_core::guide::{from_llm, recipe, ActiveGuide, Check, Guide, Step, MAX_STEPS};
use copilot_core::highlight::Highlight;
use serde_json::json;

/// The factory cube in Object Mode: one material, Properties tab OBJECT.
fn cube() -> ContextSnapshot {
    ContextSnapshot {
        mode: Mode::Object,
        active_object: Some(ActiveObject {
            name: "Cube".into(),
            object_type: "MESH".into(),
        }),
        selected_count: 1,
        properties_tab: Some("OBJECT".into()),
        selection: Some(Selection {
            material_slots: 1,
            materials: 1,
            ..Selection::default()
        }),
        op_seq: 7,
        ..ContextSnapshot::default()
    }
}

/// The factory cube after Tab: Edit Mode, all 6 faces selected, VERT mode.
fn cube_edit() -> ContextSnapshot {
    ContextSnapshot {
        mode: Mode::EditMesh,
        edit_counts: Some(EditCounts {
            verts: 8,
            edges: 12,
            faces: 6,
        }),
        select_mode: vec!["VERT".into()],
        ..cube()
    }
}

fn top_face() -> ContextSnapshot {
    ContextSnapshot {
        edit_counts: Some(EditCounts {
            verts: 4,
            edges: 4,
            faces: 1,
        }),
        select_mode: vec!["FACE".into()],
        ..cube_edit()
    }
}

fn ran(mut ctx: ContextSnapshot, op: &str, seq: u64) -> ContextSnapshot {
    ctx.recent_operators.push(RecentOperator {
        id: op.into(),
        name: op.into(),
    });
    ctx.op_seq = seq;
    ctx
}

fn step(text: &str, check: Option<Check>) -> Step {
    Step {
        text: text.into(),
        highlight: Highlight::None,
        done_when: check,
    }
}

/// Recipe rule: per step, "before" (the state the previous step leaves on
/// the default cube) is not done and "after" is done.
#[test]
fn make_point_recipe_before_and_after() {
    let guide = recipe("make_point").unwrap();
    assert_eq!(guide.steps.len(), 3);
    assert!(guide.steps[2].text.contains('M'));
    let rows = [
        (cube(), cube_edit()),
        (cube_edit(), top_face()),
        // Step 3 starts at op_seq 7; the same op_seq is not "ran since".
        (
            ran(top_face(), "MESH_OT_merge", 7),
            ran(top_face(), "MESH_OT_merge", 8),
        ),
    ];
    for (i, (before, after)) in rows.iter().enumerate() {
        let check = guide.steps[i].done_when.as_ref().unwrap();
        assert!(!check.holds(before, 7), "step {} before", i + 1);
        assert!(check.holds(after, 7), "step {} after", i + 1);
    }
    // Scaling to 0 is accepted too.
    let check = guide.steps[2].done_when.as_ref().unwrap();
    assert!(check.holds(&ran(top_face(), "TRANSFORM_OT_resize", 8), 7));
    assert!(!check.holds(&ran(top_face(), "MESH_OT_select_all", 8), 7));
}

#[test]
fn add_material_recipe_before_and_after() {
    let guide = recipe("add_material").unwrap();
    assert_eq!(guide.steps.len(), 3);
    let tab = guide.steps[0].done_when.as_ref().unwrap();
    assert!(!tab.holds(&cube(), 0));
    let mut on_tab = cube();
    on_tab.properties_tab = Some("MATERIAL".into());
    assert!(tab.holds(&on_tab, 0));
    let materials = guide.steps[1].done_when.as_ref().unwrap();
    let mut bare = on_tab.clone();
    bare.selection = Some(Selection::default());
    assert!(!materials.holds(&bare, 0));
    assert!(materials.holds(&on_tab, 0));
    assert!(guide.steps[2].done_when.is_none());
}

#[test]
fn every_recipe_check_is_valid_and_a_recipe_never_ends_on_a_state_check() {
    for id in ["make_point", "add_material"] {
        let guide = recipe(id).unwrap();
        for s in &guide.steps {
            if let Some(check) = &s.done_when {
                assert!(check.is_valid(), "{id}: {check:?}");
            }
        }
        let last = guide.steps.last().unwrap();
        assert!(last.done_when.as_ref().is_none_or(|c| !c.is_state()));
    }
    assert!(recipe("extrude").is_none());
}

#[test]
fn start_skips_only_leading_state_steps_that_hold() {
    // On the default cube in Edit Mode, make_point skips step 1 only.
    let g = ActiveGuide::start("g1".into(), recipe("make_point").unwrap(), &cube_edit());
    assert_eq!(g.step(), 2);
    // In Object Mode nothing is skipped.
    let g = ActiveGuide::start("g1".into(), recipe("make_point").unwrap(), &cube());
    assert_eq!(g.step(), 1);
    // Action steps are never skipped, even when the operator is newest.
    let ctx = ran(top_face(), "MESH_OT_merge", 9);
    let g = ActiveGuide::start("g1".into(), recipe("make_point").unwrap(), &ctx);
    assert_eq!(g.step(), 3);
    // A step with no check stops the skip.
    let guide = Guide {
        title: "t".into(),
        steps: vec![
            step("a", None),
            step("b", Some(Check::Mode("OBJECT".into()))),
        ],
    };
    assert_eq!(ActiveGuide::start("g".into(), guide, &cube()).step(), 1);
}

#[test]
fn progress_checks_the_current_step_and_operator_ran_since() {
    let mut g = ActiveGuide::start("g1".into(), recipe("make_point").unwrap(), &cube());
    assert_eq!(g.step(), 1);
    assert!(!g.progress(&cube()));
    assert_eq!(g.step(), 1);
    g.progress(&cube_edit());
    assert_eq!(g.step(), 2, "6 faces selected: step 2 stays");
    g.progress(&top_face());
    assert_eq!(g.step(), 3);
    // The operator was already newest at the step start: not done.
    assert!(!g.progress(&ran(top_face(), "MESH_OT_merge", 7)));
    assert_eq!(g.step(), 3);
    assert!(g.progress(&ran(top_face(), "MESH_OT_merge", 8)));
    assert!(g.is_done());
}

#[test]
fn goto_clamps_and_rearms_on_a_changed_fingerprint() {
    let mut g = ActiveGuide::start("g1".into(), recipe("make_point").unwrap(), &cube());
    g.goto(9, &cube());
    assert_eq!(g.step(), 3);
    g.goto(0, &cube());
    assert_eq!(g.step(), 1);
    // Back to step 1 while in Edit Mode: Mode(EDIT_MESH) holds, but the
    // step stays until the user changes something.
    let mut g = ActiveGuide::start("g1".into(), recipe("make_point").unwrap(), &cube_edit());
    assert_eq!(g.step(), 2);
    g.goto(1, &cube_edit());
    assert_eq!(g.step(), 1);
    g.progress(&cube_edit());
    assert_eq!(g.step(), 1, "no change since Back");
    let mut changed = cube_edit();
    changed.select_mode = vec!["EDGE".into()];
    g.progress(&changed);
    assert_eq!(g.step(), 2);
}

#[test]
fn goto_an_operator_step_stores_the_op_seq_of_its_context() {
    let mut g = ActiveGuide::start("g1".into(), recipe("make_point").unwrap(), &cube());
    g.goto(3, &ran(top_face(), "MESH_OT_merge", 7));
    assert_eq!(g.step(), 3);
    assert!(!g.progress(&ran(top_face(), "MESH_OT_merge", 7)));
    assert_eq!(g.step(), 3);
    assert!(g.progress(&ran(top_face(), "MESH_OT_merge", 8)));
}

#[test]
fn progress_after_next_checks_the_new_step() {
    let mut g = ActiveGuide::start("g1".into(), recipe("make_point").unwrap(), &cube());
    g.goto(2, &cube_edit());
    assert_eq!(g.step(), 2);
    g.progress(&top_face());
    assert_eq!(g.step(), 3);
}

#[test]
fn checks_read_from_llm_json() {
    let check: Check =
        serde_json::from_value(json!({"selected_faces": {"min": 1, "max": 1}})).unwrap();
    assert_eq!(
        check,
        Check::SelectedFaces {
            min: 1,
            max: Some(1)
        }
    );
    let check: Check = serde_json::from_value(json!({"selected_verts": {"min": 1}})).unwrap();
    assert_eq!(check, Check::SelectedVerts { min: 1, max: None });
    let check: Check = serde_json::from_value(json!({"materials": {"min": 1}})).unwrap();
    assert_eq!(check, Check::Materials { min: 1 });
    let check: Check =
        serde_json::from_value(json!({"operator_ran_since": ["MESH_OT_merge"]})).unwrap();
    assert!(!check.is_state());
    // All is depth 1 and holds state checks only.
    let nested = Check::All(vec![Check::All(vec![Check::Mode("OBJECT".into())])]);
    assert!(!nested.is_valid());
    let action = Check::All(vec![Check::OperatorRanSince(vec!["X".into()])]);
    assert!(!action.is_valid());
}

#[test]
fn llm_steps_are_validated() {
    let steps = vec![
        json!({"text": "Press Tab.", "highlight": {"kind": "key", "keys": ["Tab"]},
               "done_when": {"mode": "EDIT_MESH"}}),
        json!({"text": "Press E.", "highlight": {"kind": "sparkle"}}),
    ];
    let guide = from_llm("Extrude it", &steps, &cube()).unwrap();
    assert_eq!(guide.steps.len(), 2);
    assert_eq!(guide.steps[1].highlight, Highlight::None);
    assert!(guide.steps[0].done_when.is_some());

    // A check on step 1 that already holds at the ask is removed.
    let guide = from_llm("q", &steps, &cube_edit()).unwrap();
    assert!(guide.steps[0].done_when.is_none());

    // Too many steps, no steps, a bad check or a missing text: no guide.
    let many: Vec<_> = (0..=MAX_STEPS)
        .map(|i| json!({"text": format!("s{i}")}))
        .collect();
    assert!(from_llm("q", &many, &cube()).is_none());
    assert!(from_llm("q", &[], &cube()).is_none());
    assert!(from_llm(
        "q",
        &[json!({"text": "a", "done_when": {"teleport": 1}})],
        &cube()
    )
    .is_none());
    assert!(from_llm("q", &[json!({"highlight": {"kind": "none"}})], &cube()).is_none());
    let nested = json!({"text": "a", "done_when": {"all": [{"all": [{"mode": "OBJECT"}]}]}});
    assert!(from_llm("q", &[nested], &cube()).is_none());
}
