//! Tests for the context snapshot v2: new fields, defaults, caps and the
//! JSON sent to the LLM.

use std::collections::BTreeMap;

use copilot_core::context::{
    Button, ContextSnapshot, Hover, Mode, RecentOperator, Selection, MAX_STRING_CHARS,
};
use serde_json::json;

#[test]
fn v2_fields_are_read() {
    let ctx: ContextSnapshot = serde_json::from_value(json!({
        "mode": "EDIT_MESH",
        "select_mode": ["FACE"],
        "hover": {"area": "VIEW_3D", "ui_type": "VIEW_3D", "region": "TOOLS"},
        "button": {"operator": "wm.tool_set_by_id", "tool": "builtin.extrude_region",
                   "prop": null, "label": "Extrude Region"},
        "recent_operators": [{"id": "MESH_OT_select_all", "name": "(De)select All"}],
        "op_seq": 14,
        "selection": {"types": {"MESH": 1}, "modifiers": ["SUBSURF"],
                      "material_slots": 1, "materials": 1},
        "areas": ["VIEW_3D", "PROPERTIES"]
    }))
    .unwrap();
    assert_eq!(ctx.mode, Mode::EditMesh);
    assert_eq!(ctx.select_mode, vec!["FACE"]);
    assert_eq!(ctx.hover.as_ref().unwrap().region.as_deref(), Some("TOOLS"));
    assert_eq!(
        ctx.button.as_ref().unwrap().tool.as_deref(),
        Some("builtin.extrude_region")
    );
    assert_eq!(ctx.recent_operators[0].id, "MESH_OT_select_all");
    assert_eq!(ctx.op_seq, 14);
    let selection = ctx.selection.as_ref().unwrap();
    assert_eq!(selection.types["MESH"], 1);
    assert_eq!(selection.modifiers, vec!["SUBSURF"]);
    assert_eq!(selection.materials, 1);
    assert_eq!(ctx.areas.len(), 2);
}

#[test]
fn v1_snapshots_take_defaults() {
    let ctx: ContextSnapshot =
        serde_json::from_str(r#"{"mode":"OBJECT","selected_count":1}"#).unwrap();
    assert!(ctx.select_mode.is_empty());
    assert!(ctx.hover.is_none());
    assert!(ctx.button.is_none());
    assert!(ctx.recent_operators.is_empty());
    assert_eq!(ctx.op_seq, 0);
    assert!(ctx.selection.is_none());
    assert!(ctx.areas.is_empty());
}

fn long(n: usize) -> String {
    "é".repeat(n)
}

#[test]
fn caps_cut_lists_and_strings() {
    let mut ctx = ContextSnapshot {
        select_mode: vec!["VERT".into(), "EDGE".into(), "FACE".into(), "X".into()],
        recent_operators: (0..9)
            .map(|i| RecentOperator {
                id: format!("OP_{i}"),
                name: long(100),
            })
            .collect(),
        selection: Some(Selection {
            types: (0..12).map(|i| (format!("T{i:02}"), 1)).collect(),
            modifiers: (0..20).map(|i| format!("M{i}")).collect(),
            material_slots: 2,
            materials: 1,
        }),
        areas: (0..30).map(|i| format!("A{i}")).collect(),
        editor: Some(long(200)),
        ..ContextSnapshot::default()
    };
    ctx.cap();
    assert_eq!(ctx.select_mode.len(), 3);
    // The newest operators (the last ones) stay.
    assert_eq!(ctx.recent_operators.len(), 5);
    assert_eq!(ctx.recent_operators[0].id, "OP_4");
    assert_eq!(ctx.recent_operators[4].id, "OP_8");
    assert_eq!(
        ctx.recent_operators[0].name.chars().count(),
        MAX_STRING_CHARS
    );
    let selection = ctx.selection.as_ref().unwrap();
    assert_eq!(selection.types.len(), 8);
    assert_eq!(selection.modifiers.len(), 8);
    assert_eq!(ctx.areas.len(), 12);
    assert_eq!(
        ctx.editor.as_ref().unwrap().chars().count(),
        MAX_STRING_CHARS
    );
    assert_eq!(MAX_STRING_CHARS, 64);
}

#[test]
fn prompt_json_drops_empty_fields_and_op_seq() {
    let ctx = ContextSnapshot {
        mode: Mode::Object,
        op_seq: 9,
        selected_count: 1,
        ..ContextSnapshot::default()
    };
    let text = ctx.prompt_json();
    assert!(!text.contains("op_seq"), "{text}");
    assert!(!text.contains("null"), "{text}");
    assert!(!text.contains("[]"), "{text}");
    assert!(!text.contains("hover"), "{text}");
    assert!(text.contains(r#""mode":"OBJECT""#), "{text}");
}

#[test]
fn a_snapshot_at_every_cap_fits_the_prompt_budget() {
    let ops = [
        ("MESH_OT_select_all", "(De)select All"),
        ("MESH_OT_extrude_region_move", "Extrude Region and Move"),
        ("TRANSFORM_OT_resize", "Resize"),
        ("MESH_OT_bevel", "Bevel"),
        ("MESH_OT_loopcut_slide", "Loop Cut and Slide"),
    ];
    let mut ctx = ContextSnapshot {
        mode: Mode::EditMesh,
        active_object: Some(copilot_core::context::ActiveObject {
            name: "Cube".into(),
            object_type: "MESH".into(),
        }),
        selected_count: 1,
        edit_counts: Some(copilot_core::context::EditCounts {
            verts: 4,
            edges: 4,
            faces: 1,
        }),
        select_mode: vec!["VERT".into(), "EDGE".into(), "FACE".into()],
        editor: Some("VIEW_3D".into()),
        properties_tab: Some("MODIFIER".into()),
        last_operator: Some("MESH_OT_loopcut_slide".into()),
        hover: Some(Hover {
            area: Some("VIEW_3D".into()),
            ui_type: Some("VIEW_3D".into()),
            region: Some("TOOLS".into()),
        }),
        button: Some(Button {
            operator: Some("wm.tool_set_by_id".into()),
            tool: Some("builtin.extrude_region".into()),
            prop: None,
            label: Some("Extrude Region".into()),
        }),
        recent_operators: ops
            .iter()
            .map(|(id, name)| RecentOperator {
                id: id.to_string(),
                name: name.to_string(),
            })
            .collect(),
        op_seq: 14,
        selection: Some(Selection {
            types: [
                "MESH", "CURVE", "LIGHT", "CAMERA", "EMPTY", "ARMATURE", "LATTICE", "FONT",
            ]
            .iter()
            .map(|t| (t.to_string(), 1))
            .collect::<BTreeMap<_, _>>(),
            modifiers: [
                "SUBSURF", "BEVEL", "MIRROR", "ARRAY", "SOLIDIFY", "BOOLEAN", "DECIMATE", "SKIN",
            ]
            .iter()
            .map(|m| m.to_string())
            .collect(),
            material_slots: 3,
            materials: 2,
        }),
        areas: [
            "VIEW_3D",
            "PROPERTIES",
            "OUTLINER",
            "DOPESHEET",
            "TIMELINE",
            "IMAGE",
            "NODE",
            "TEXT",
            "INFO",
            "CONSOLE",
            "GRAPH",
            "NLA",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect(),
    };
    ctx.cap();
    let text = ctx.prompt_json();
    assert!(text.len() <= 900, "{} chars: {text}", text.len());
}

#[test]
fn a_button_describes_itself_by_label_then_tool_then_operator_then_prop() {
    use copilot_core::context::Button;
    let b = |op: &str, tool: &str, prop: &str, label: &str| Button {
        operator: Some(op.into()).filter(|s: &String| !s.is_empty()),
        tool: Some(tool.into()).filter(|s: &String| !s.is_empty()),
        prop: Some(prop.into()).filter(|s: &String| !s.is_empty()),
        label: Some(label.into()).filter(|s: &String| !s.is_empty()),
    };
    assert_eq!(
        b("mesh.x", "t", "p", "Extrude").describe(),
        "About the button: Extrude"
    );
    assert_eq!(
        b("mesh.x", "builtin.extrude", "", " ").describe(),
        "About the button: builtin.extrude"
    );
    assert_eq!(
        b("mesh.x", "", "p", "").describe(),
        "About the button: mesh.x"
    );
    assert_eq!(
        b("", "", "object.location", "").describe(),
        "About the button: object.location"
    );
    assert_eq!(Button::default().describe(), "About the button");
    assert!(b("", "", "", &"L".repeat(300)).describe().chars().count() <= 64);
}
