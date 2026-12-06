//! The System 1 keyword router: instant, offline answers for common questions.
//!
//! The router normalizes the question, finds the intent whose keyword phrase
//! matches with the most words, and checks the mode precondition. Questions
//! that start with "why" or have more than [`MAX_TOKENS`] words go to the LLM,
//! because a keyword answer would miss their point.
//!
//! Beginner words: a phrase with `~` ("make ~ smaller") is loose. Its words
//! match in order with up to [`MAX_GAP`] words in the `~` gap, but only part
//! words ("top", "bottom", ...) and filler words ("it", "this", ...) may sit
//! there. When the words are found but the gap holds any other word, the
//! match is rejected and blocks the router (the question goes to the LLM),
//! unless an exact phrase (of any intent, its own too) spans the same tokens
//! or more.
//! A part word in the question fills the intent's part steps.
//!
//! "Ask Copilot about this": an empty question, "what is this", "what does
//! this do" or "about this button" with a button in the context routes by the
//! button's toolbar tool, then by its operator.

use crate::context::{Button, ContextSnapshot, Mode};
use crate::highlight::Highlight;

/// Questions with more words than this go to the LLM.
pub const MAX_TOKENS: usize = 12;

/// The most words a loose phrase allows in its `~` gap.
pub const MAX_GAP: usize = 2;

/// Words dropped before matching: articles and "my" ("round my edges" is
/// "round edges").
const STOP_WORDS: &[&str] = &["a", "an", "the", "my"];

/// Words that name another target than the shortcut's own (the view, the
/// camera, a modifier, ...). A question that holds one outside the matched
/// phrase goes to the LLM: "rotate the view" is not R.
const TARGET_WORDS: &[&str] = &[
    "view",
    "views",
    "viewport",
    "camera",
    "cameras",
    "modifier",
    "modifiers",
    "keyframe",
    "keyframes",
    "uv",
    "uvs",
    "node",
    "nodes",
    "material",
    "materials",
    "bone",
    "bones",
    "curve",
    "curves",
    "origin",
    "pivot",
    "cursor",
    "texture",
    "textures",
    "image",
    "images",
    "scene",
    "scenes",
    "animation",
    "shade",
    "shading",
    "normal",
    "normals",
    "brush",
    "brushes",
];

/// Position words: they may sit in a loose gap and fill the part slot.
const PART_WORDS: &[&str] = &[
    "top", "bottom", "middle", "side", "sides", "front", "back", "edge", "edges", "corner",
    "corners", "ring", "rings",
];

/// Words that may sit in a loose gap and carry no meaning there.
const FILLER_WORDS: &[&str] = &[
    "it", "this", "that", "my", "object", "cube", "mesh", "shape", "whole", "only",
];

/// Questions that ask about the button in the context.
const BUTTON_QUESTIONS: &[&str] = &["", "what is this", "what does this do", "about this button"];

/// The operator of a toolbar button; its tool id is in `button.tool`.
const TOOL_SET_OPERATOR: &str = "wm.tool_set_by_id";

/// The mode an intent needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModeNeed {
    Any,
    Object,
    EditMesh,
}

/// The kind of highlight an intent gives when the mode is right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Show {
    Key,
    ViewportPoint,
    PropertiesTab(&'static str),
    /// An outline of a region (`area_type`, `region_type`) with the keys.
    Region(&'static str, &'static str),
}

/// A phrase with its own keys or steps ("make ~ taller" is S, then Z).
#[derive(Debug)]
struct Variant {
    phrase: &'static str,
    steps: Option<&'static str>,
    part_steps: Option<&'static str>,
}

/// One entry of the intent table.
#[derive(Debug)]
struct Intent {
    id: &'static str,
    title: &'static str,
    phrases: &'static [&'static str],
    mode: ModeNeed,
    keys: &'static [&'static str],
    steps: &'static str,
    show: Show,
    /// Steps with a `{part}` slot, used when the question names a part.
    part_steps: Option<&'static str>,
    variants: &'static [Variant],
    /// Toolbar tool ids (`builtin.*`).
    tools: &'static [&'static str],
    /// Operator ids in the `mesh.x` form.
    operators: &'static [&'static str],
    /// Steps with `{axis}`, `{sign}` and `{dir}` slots, used when the
    /// question names a direction (up, down, left, right).
    direction_steps: Option<&'static str>,
}

const BASE: Intent = Intent {
    id: "",
    title: "",
    phrases: &[],
    mode: ModeNeed::Any,
    keys: &[],
    steps: "",
    show: Show::Key,
    part_steps: None,
    variants: &[],
    tools: &[],
    operators: &[],
    direction_steps: None,
};

/// The intent table. On a tie, the earlier intent wins.
const INTENTS: &[Intent] = &[
    Intent {
        id: "extrude",
        title: "Extrude",
        phrases: &["extrude", "extrusion", "pull out face"],
        mode: ModeNeed::EditMesh,
        keys: &["E"],
        steps: "Select faces or edges, press E, move the mouse, click to confirm.",
        show: Show::ViewportPoint,
        tools: &["builtin.extrude_region", "builtin.extrude_along_normals"],
        operators: &[
            "mesh.extrude_region_move",
            "view3d.edit_mesh_extrude_move_normal",
            "mesh.extrude_region",
            "mesh.extrude_context_move",
        ],
        ..BASE
    },
    Intent {
        id: "inset",
        title: "Inset faces",
        phrases: &["inset"],
        mode: ModeNeed::EditMesh,
        keys: &["I"],
        steps: "Select faces, press I, move the mouse inward, click to confirm.",
        show: Show::ViewportPoint,
        tools: &["builtin.inset_faces"],
        operators: &["mesh.inset"],
        ..BASE
    },
    Intent {
        id: "bevel",
        title: "Bevel",
        phrases: &["bevel", "rounded edges", "round edges", "chamfer"],
        mode: ModeNeed::EditMesh,
        keys: &["Ctrl", "B"],
        steps: "Select edges, press Ctrl+B, move the mouse, scroll for more segments, click.",
        show: Show::ViewportPoint,
        tools: &["builtin.bevel"],
        operators: &["mesh.bevel"],
        ..BASE
    },
    Intent {
        id: "loop_cut",
        title: "Loop cut",
        phrases: &[
            "loop cut",
            "loopcut",
            "add edge loop",
            "cut ring around",
            "ring around",
            "add line around",
            "cut around",
        ],
        mode: ModeNeed::EditMesh,
        keys: &["Ctrl", "R"],
        steps: "Press Ctrl+R, hover a side edge to preview the loop, click, then press Enter \
                (or slide and click).",
        tools: &["builtin.loop_cut"],
        operators: &["mesh.loopcut_slide", "mesh.loopcut"],
        ..BASE
    },
    Intent {
        id: "knife",
        title: "Knife",
        phrases: &["knife", "cut across"],
        mode: ModeNeed::EditMesh,
        keys: &["K"],
        steps: "Press K, click points along the cut, press Enter to confirm.",
        tools: &["builtin.knife"],
        operators: &["mesh.knife_tool"],
        ..BASE
    },
    Intent {
        id: "grab",
        title: "Move (grab)",
        phrases: &["move", "grab", "translate"],
        keys: &["G"],
        steps: "Press G, move the mouse, click to confirm. Press X, Y or Z to lock an axis.",
        variants: &[Variant {
            phrase: "pull ~ up",
            steps: Some("Press G, then Z, move the mouse up, click to confirm."),
            part_steps: Some(
                "In Edit Mode (Tab), select the {part} face, press G, then Z, move the mouse \
                 up, click to confirm.",
            ),
        }],
        tools: &["builtin.move"],
        operators: &["transform.translate"],
        direction_steps: Some(
            "Press G, then {axis}, move the mouse {dir} or type {sign}1 to move 1 m {dir}, then \
             press Enter.",
        ),
        ..BASE
    },
    Intent {
        id: "rotate",
        title: "Rotate",
        phrases: &["rotate", "rotation"],
        keys: &["R"],
        steps: "Press R, move the mouse, click to confirm. Press X, Y or Z to lock an axis.",
        tools: &["builtin.rotate"],
        operators: &["transform.rotate"],
        ..BASE
    },
    Intent {
        id: "scale",
        title: "Scale",
        phrases: &[
            "scale",
            "resize",
            "shrink",
            "make ~ bigger",
            "make ~ smaller",
            "make ~ thinner",
        ],
        keys: &["S"],
        steps: "Press S, move the mouse, click to confirm. Type a number for an exact factor.",
        part_steps: Some(
            "In Edit Mode (Tab), select the {part} face, press S, move the mouse inward, click \
             to confirm.",
        ),
        variants: &[
            Variant {
                phrase: "make ~ taller",
                steps: Some("Press S, then Z, move the mouse up, click to confirm."),
                part_steps: None,
            },
            Variant {
                phrase: "stretch ~ up",
                steps: Some("Press S, then Z, move the mouse up, click to confirm."),
                part_steps: None,
            },
            Variant {
                phrase: "make ~ flat",
                steps: Some("Press S, then Z, then 0, then Enter: the selection becomes flat."),
                part_steps: Some(
                    "In Edit Mode (Tab), select the {part} loop, press S, then Z, then 0, then \
                     Enter: the {part} becomes flat.",
                ),
            },
        ],
        tools: &["builtin.scale"],
        operators: &["transform.resize"],
        ..BASE
    },
    Intent {
        id: "toggle_edit_mode",
        title: "Switch between Object Mode and Edit Mode",
        phrases: &[
            "edit mode",
            "object mode",
            "switch mode",
            "change shape",
            "edit shape",
        ],
        keys: &["Tab"],
        steps: "Hover the 3D viewport and press Tab.",
        operators: &["object.editmode_toggle", "object.mode_set"],
        ..BASE
    },
    Intent {
        id: "select_mode",
        title: "Vertex, edge or face select",
        phrases: &[
            "vertex select",
            "edge select",
            "face select",
            "select vertices",
            "select edges",
            "select faces",
            "selection mode",
        ],
        mode: ModeNeed::EditMesh,
        keys: &["1", "2", "3"],
        steps: "Press 1 for vertices, 2 for edges, 3 for faces (number row, not the numpad).",
        operators: &["mesh.select_mode"],
        ..BASE
    },
    Intent {
        id: "select_all",
        title: "Select all or none",
        phrases: &["select all", "select everything", "deselect"],
        keys: &["A"],
        steps: "Press A to select all. Press Alt+A to select none.",
        operators: &["mesh.select_all", "object.select_all"],
        ..BASE
    },
    Intent {
        id: "add_object",
        title: "Add an object",
        phrases: &[
            "add object",
            "new object",
            "add mesh",
            "add cube",
            "add sphere",
            "add plane",
            "add cylinder",
        ],
        keys: &["Shift", "A"],
        steps: "Hover the 3D viewport, press Shift+A, pick Mesh and the shape.",
        operators: &[
            "mesh.primitive_cube_add",
            "mesh.primitive_uv_sphere_add",
            "mesh.primitive_plane_add",
            "mesh.primitive_cylinder_add",
        ],
        ..BASE
    },
    Intent {
        id: "delete",
        title: "Delete",
        phrases: &["delete", "remove", "erase"],
        keys: &["X"],
        steps: "Press X and pick what to delete (or press Delete).",
        operators: &["object.delete", "mesh.delete"],
        ..BASE
    },
    Intent {
        id: "duplicate",
        title: "Duplicate",
        phrases: &["duplicate", "copy", "clone"],
        keys: &["Shift", "D"],
        steps: "Press Shift+D, move the copy, click to place it.",
        operators: &["object.duplicate_move", "mesh.duplicate_move"],
        ..BASE
    },
    Intent {
        id: "join",
        title: "Join objects",
        phrases: &[
            "join objects",
            "join two objects",
            "combine objects",
            "merge objects",
        ],
        mode: ModeNeed::Object,
        keys: &["Ctrl", "J"],
        steps: "Select the objects, the target last (active), press Ctrl+J.",
        operators: &["object.join"],
        ..BASE
    },
    Intent {
        id: "separate",
        title: "Separate",
        phrases: &["separate", "split mesh", "detach"],
        mode: ModeNeed::EditMesh,
        keys: &["P"],
        steps: "Select the part, press P, pick Selection.",
        operators: &["mesh.separate"],
        ..BASE
    },
    Intent {
        id: "merge",
        title: "Merge vertices",
        phrases: &[
            "merge",
            "weld",
            "collapse",
            "remove doubles",
            "merge by distance",
        ],
        mode: ModeNeed::EditMesh,
        keys: &["M"],
        steps: "Select the vertices, press M, pick At Center or By Distance.",
        show: Show::ViewportPoint,
        operators: &["mesh.merge", "mesh.remove_doubles"],
        ..BASE
    },
    Intent {
        id: "shade_smooth",
        title: "Shade smooth",
        phrases: &["shade smooth", "smooth shading", "smooth shade"],
        mode: ModeNeed::Object,
        keys: &["Right-click"],
        steps: "Right-click the object in the 3D viewport and pick Shade Smooth.",
        operators: &["object.shade_smooth"],
        ..BASE
    },
    Intent {
        id: "frame_selected",
        title: "Frame selected",
        phrases: &[
            "frame selected",
            "zoom to selected",
            "focus on",
            "center view",
        ],
        keys: &["Numpad ."],
        steps: "Hover the 3D viewport and press Numpad . (period).",
        operators: &["view3d.view_selected"],
        ..BASE
    },
    Intent {
        id: "toggle_sidebar",
        title: "Sidebar (N panel)",
        phrases: &["sidebar", "n panel", "side panel"],
        keys: &["N"],
        steps: "Hover the 3D viewport and press N.",
        ..BASE
    },
    Intent {
        id: "undo",
        title: "Undo",
        phrases: &["undo", "go back", "revert"],
        keys: &["Ctrl", "Z"],
        steps: "Press Ctrl+Z. Press Ctrl+Shift+Z to redo.",
        operators: &["ed.undo"],
        ..BASE
    },
    Intent {
        id: "add_modifier",
        title: "Add a modifier",
        phrases: &["modifier", "modifiers", "add modifier"],
        steps: "In the Properties editor open the Modifier tab (wrench), click Add Modifier.",
        show: Show::PropertiesTab("MODIFIER"),
        operators: &["object.modifier_add"],
        ..BASE
    },
    Intent {
        id: "subdivision_surface",
        title: "Subdivision Surface",
        phrases: &[
            "smoother",
            "subdivision surface",
            "subdivision surface modifier",
            "subsurf",
        ],
        mode: ModeNeed::Any,
        keys: &[],
        steps: "In the Properties editor open the Modifier tab (wrench), click Add Modifier > \
                Generate > Subdivision Surface. Raise Levels for a smoother shape.",
        show: Show::PropertiesTab("MODIFIER"),
        operators: &["object.subdivision_set"],
        ..BASE
    },
    Intent {
        id: "apply_scale",
        title: "Apply scale",
        phrases: &[
            "apply scale",
            "apply transform",
            "apply transforms",
            "reset scale",
        ],
        mode: ModeNeed::Object,
        keys: &["Ctrl", "A"],
        steps: "Press Ctrl+A and pick Scale.",
        operators: &["object.transform_apply"],
        ..BASE
    },
    Intent {
        id: "proportional_editing",
        title: "Proportional editing",
        phrases: &[
            "proportional editing",
            "proportional edit",
            "soft selection",
        ],
        keys: &["O"],
        steps: "Press O to turn it on or off. While you move, scroll to change the falloff \
                radius.",
        ..BASE
    },
    Intent {
        id: "snapping",
        title: "Snapping",
        phrases: &["snap", "snapping", "magnet"],
        keys: &["Shift", "Tab"],
        steps: "Press Shift+Tab to turn snapping on or off, or click the magnet in the 3D \
                viewport header. Hold Ctrl while you move to snap for one move.",
        ..BASE
    },
    Intent {
        id: "subdivide",
        title: "Subdivide",
        phrases: &["subdivide"],
        mode: ModeNeed::EditMesh,
        keys: &["Right-click"],
        steps: "Select faces or edges, right-click in the 3D viewport and pick Subdivide.",
        operators: &["mesh.subdivide"],
        ..BASE
    },
    Intent {
        id: "fill_face",
        title: "Fill (make a face)",
        phrases: &["fill", "fill hole", "make face", "create face"],
        mode: ModeNeed::EditMesh,
        keys: &["F"],
        steps: "Select the vertices or edges around the hole, press F.",
        operators: &["mesh.edge_face_add", "mesh.fill"],
        ..BASE
    },
    Intent {
        id: "bridge_loops",
        title: "Bridge edge loops",
        phrases: &["bridge", "bridge edge loops", "connect loops"],
        mode: ModeNeed::EditMesh,
        steps: "Select two edge loops, open the Edge menu in the 3D viewport header and pick \
                Bridge Edge Loops.",
        show: Show::Region("VIEW_3D", "HEADER"),
        operators: &["mesh.bridge_edge_loops"],
        ..BASE
    },
    Intent {
        id: "hide_unhide",
        title: "Hide and unhide",
        phrases: &["hide", "unhide", "show hidden", "reveal"],
        keys: &["H"],
        steps: "Press H to hide the selection. Press Alt+H to show everything again.",
        operators: &[
            "mesh.hide",
            "mesh.reveal",
            "object.hide_view_set",
            "object.hide_view_clear",
        ],
        ..BASE
    },
    Intent {
        id: "local_view",
        title: "Local view",
        phrases: &["local view", "isolate"],
        keys: &["Numpad /"],
        steps: "Select the object, hover the 3D viewport and press Numpad / (slash). Press it \
                again to go back.",
        operators: &["view3d.localview"],
        ..BASE
    },
    Intent {
        id: "xray",
        title: "X-ray",
        phrases: &["x ray", "xray", "see through"],
        keys: &["Alt", "Z"],
        steps: "Hover the 3D viewport and press Alt+Z to see through the mesh.",
        operators: &["view3d.toggle_xray"],
        ..BASE
    },
    Intent {
        id: "wireframe",
        title: "Wireframe shading",
        phrases: &[
            "wireframe",
            "wire frame",
            "wireframe view",
            "wireframe mode",
        ],
        keys: &["Shift", "Z"],
        steps: "Hover the 3D viewport and press Shift+Z to switch wireframe on or off.",
        operators: &["view3d.toggle_shading"],
        ..BASE
    },
    Intent {
        id: "cursor_to_selected",
        title: "Cursor to selected",
        phrases: &["cursor to selected", "cursor to selection", "snap cursor"],
        keys: &["Shift", "S"],
        steps: "Select something, press Shift+S and pick Cursor to Selected.",
        operators: &["view3d.snap_cursor_to_selected"],
        ..BASE
    },
    Intent {
        id: "set_origin",
        title: "Set origin",
        phrases: &["set origin", "origin to geometry", "origin to center"],
        mode: ModeNeed::Object,
        keys: &["Right-click"],
        steps: "Right-click the object in the 3D viewport, pick Set Origin, then Origin to \
                Geometry (or another option).",
        operators: &["object.origin_set"],
        ..BASE
    },
    Intent {
        id: "parent",
        title: "Parent objects",
        phrases: &["parent", "parenting", "make parent"],
        mode: ModeNeed::Object,
        keys: &["Ctrl", "P"],
        steps: "Select the child objects, then the parent last (active), press Ctrl+P and \
                pick Object.",
        operators: &["object.parent_set"],
        ..BASE
    },
    Intent {
        id: "camera_view",
        title: "Camera view",
        phrases: &[
            "camera view",
            "look through camera",
            "view through camera",
            "active camera",
        ],
        keys: &["Numpad 0"],
        steps: "Hover the 3D viewport and press Numpad 0.",
        operators: &["view3d.view_camera"],
        ..BASE
    },
    Intent {
        id: "render_image",
        title: "Render an image",
        phrases: &[
            "render",
            "render image",
            "render ~ image",
            "rendering",
            "take picture",
            "make picture",
        ],
        keys: &["F12"],
        steps: "Set the image size in the Output tab of the Properties editor. Press F12: the \
                image opens in a new window; use Image > Save As to keep it.",
        operators: &["render.render"],
        ..BASE
    },
    Intent {
        id: "add_material",
        title: "Add a material (color)",
        phrases: &[
            "add material",
            "new material",
            "give ~ color",
            "give ~ colour",
            "color it",
            "colour it",
            "change color",
            "change colour",
        ],
        steps: "In the Properties editor open the Material tab (red sphere), click New if no \
                material is listed, then click Base Color and pick a color.",
        show: Show::PropertiesTab("MATERIAL"),
        operators: &["material.new"],
        ..BASE
    },
    Intent {
        id: "uv_unwrap",
        title: "UV unwrap",
        phrases: &["uv unwrap", "unwrap", "unwrap uv", "uv unwrapping"],
        mode: ModeNeed::EditMesh,
        keys: &["U"],
        steps: "Select the faces (A for all), press U and pick Unwrap.",
        operators: &["uv.unwrap"],
        ..BASE
    },
    Intent {
        id: "select_linked",
        title: "Select linked",
        phrases: &["select linked", "select connected", "linked"],
        mode: ModeNeed::EditMesh,
        keys: &["L"],
        steps: "Hover a part and press L, or select one element and press Ctrl+L.",
        operators: &["mesh.select_linked", "mesh.select_linked_pick"],
        ..BASE
    },
    Intent {
        id: "loop_select",
        title: "Select an edge loop",
        phrases: &["loop select", "select loop", "select edge loop"],
        mode: ModeNeed::EditMesh,
        keys: &["Alt", "Click"],
        steps: "Hold Alt and click an edge of the loop. Add Shift to add another loop.",
        operators: &["mesh.loop_select"],
        ..BASE
    },
    Intent {
        id: "rename",
        title: "Rename",
        phrases: &["rename", "change name"],
        keys: &["F2"],
        steps: "Hover the 3D viewport, press F2, type the new name, press Enter.",
        ..BASE
    },
    Intent {
        id: "search_menu",
        title: "Search for a command",
        phrases: &["search", "search menu", "find command"],
        keys: &["F3"],
        steps: "Press F3, type part of the command name, pick it from the list.",
        operators: &["wm.search_menu"],
        ..BASE
    },
    Intent {
        id: "make_point",
        title: "Make a point",
        phrases: &["make ~ pointy", "make point", "sharp tip", "pointy"],
        keys: &["M"],
        steps: "Press Tab for Edit Mode. Press Alt+A, then 3 for face select, click the top \
                face. Press M and pick At Center: the face becomes one point.",
        part_steps: Some(
            "Press Tab for Edit Mode. Press Alt+A, then 3 for face select, click the {part} \
             face. Press M and pick At Center: the face becomes one point.",
        ),
        ..BASE
    },
    Intent {
        id: "shade_flat",
        title: "Shade flat (faceted look)",
        phrases: &[
            "shade flat",
            "flat shading",
            "flat shade",
            "faceted look",
            "faceted",
            "low poly look",
            "make faces look flat",
        ],
        mode: ModeNeed::Object,
        keys: &["Right-click"],
        steps: "Right-click the object in the 3D viewport and pick Shade Flat.",
        operators: &["object.shade_flat"],
        ..BASE
    },
    Intent {
        id: "front_view",
        title: "View from the front",
        phrases: &[
            "front view",
            "from front",
            "view from front",
            "look from front",
        ],
        keys: &["Numpad 1"],
        steps: "Hover the 3D viewport and press Numpad 1. Numpad 3 is the side, Numpad 7 the \
                top, Ctrl+Numpad 1 the back. No numpad: click the -Y circle of the axis gizmo \
                at the top right of the viewport.",
        operators: &["view3d.view_axis"],
        ..BASE
    },
    Intent {
        id: "select_part",
        title: "Select part of the mesh",
        phrases: &[
            "box select",
            "select part",
            "select top",
            "select bottom",
            "select side",
            "select corners",
            "select ~ corners",
            "pick ~ corners",
            "pick ~ top",
            "pick ~ bottom",
            "select only",
            "pick only",
        ],
        mode: ModeNeed::EditMesh,
        keys: &["B"],
        steps: "Press 1, 2 or 3 for vertex, edge or face select. Click one, Shift+click to add \
                more, or press B and drag a box. Press Alt+Z (X-ray) first to also get the \
                hidden back side.",
        part_steps: Some(
            "Press Alt+Z (X-ray) so the hidden back side is picked too, press B and drag a box \
             around the {part}. Or click one and Shift+click to add more.",
        ),
        tools: &["builtin.select_box"],
        operators: &["view3d.select_box"],
        ..BASE
    },
    Intent {
        id: "save_render",
        title: "Save the rendered picture",
        phrases: &[
            "save picture",
            "save render",
            "save rendered image",
            "save image",
            "save ~ picture",
            "save ~ render",
            "save ~ image",
        ],
        keys: &["Shift", "Alt", "S"],
        steps: "In the render window (F11 shows it again), open Image > Save As \
                (Shift+Alt+S), pick a folder and a name, click Save As Image.",
        operators: &["image.save_as"],
        ..BASE
    },
    Intent {
        id: "save_file",
        title: "Save your work",
        phrases: &[
            "save",
            "save work",
            "save file",
            "save project",
            "save blend file",
        ],
        keys: &["Ctrl", "S"],
        steps: "Press Ctrl+S. The first time, pick a folder and a name, then click Save. Ctrl+S \
                again saves over it.",
        operators: &["wm.save_mainfile"],
        ..BASE
    },
];

/// A router answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentMatch {
    /// The intent identifier, for example `extrude`.
    pub intent_id: &'static str,
    /// `false` when the current mode does not allow the action.
    pub mode_ok: bool,
    /// The answer text: keys and short steps, or the mode change to do first.
    pub text: String,
    /// What the addon highlights.
    pub highlight: Highlight,
}

/// The System 1 keyword router.
#[derive(Debug, Default)]
pub struct Router {
    _private: (),
}

/// Where a phrase matched in the question.
#[derive(Debug, Clone, Copy)]
struct Hit {
    span: Span,
    /// `true` for an exact phrase (no `~`).
    exact: bool,
    /// The variant whose phrase matched, if any.
    variant: Option<&'static Variant>,
}

/// The matches of one intent.
struct IntentHits {
    intent: &'static Intent,
    accepted: Vec<Hit>,
    /// Loose matches whose gap held a word other than a part or filler word.
    rejected: Vec<Span>,
}

impl Router {
    /// Creates a router over the built-in intent table.
    pub fn new() -> Self {
        Router { _private: () }
    }

    /// The identifiers of all intents, in table order.
    pub fn intent_ids(&self) -> Vec<&'static str> {
        INTENTS.iter().map(|intent| intent.id).collect()
    }

    /// Routes a question. `None` means: ask the LLM.
    ///
    /// The router answers only when exactly one intent matches. A match that
    /// lies inside a longer phrase of another intent does not count ("apply
    /// scale" is not "scale"). A target word outside the matched phrase, a
    /// loose phrase with a wrong word in its gap, a mesh tool in another
    /// edit mode, a "why" question or a long question also go to the LLM.
    pub fn route(&self, question: &str, context: &ContextSnapshot) -> Option<IntentMatch> {
        let tokens = normalize(question);
        if let Some(button) = context.button.as_ref().filter(|b| b.is_readable()) {
            if BUTTON_QUESTIONS.contains(&tokens.join(" ").as_str()) {
                return route_button(button, context);
            }
        }
        if tokens.is_empty() || tokens.len() > MAX_TOKENS || tokens[0] == "why" {
            return None;
        }
        let all: Vec<IntentHits> = INTENTS
            .iter()
            .map(|intent| match_intent(intent, &tokens))
            .filter(|hits| !hits.accepted.is_empty() || !hits.rejected.is_empty())
            .collect();
        let blocked = all.iter().any(|hits| {
            hits.rejected.iter().any(|loose| {
                !all.iter().any(|other| {
                    other
                        .accepted
                        .iter()
                        .any(|hit| hit.exact && hit.span.contains(loose))
                })
            })
        });
        if blocked {
            return None;
        }
        let survivors: Vec<&IntentHits> = all
            .iter()
            .filter(|hits| {
                hits.accepted.iter().any(|hit| {
                    !all.iter().any(|other| {
                        other.intent.id != hits.intent.id
                            && other.accepted.iter().any(|o| o.span.covers(&hit.span))
                    })
                })
            })
            .collect();
        let [hits] = survivors.as_slice() else {
            return None;
        };
        let uncovered_target = tokens.iter().enumerate().any(|(i, token)| {
            TARGET_WORDS.contains(&token.as_str())
                && !hits.accepted.iter().any(|hit| hit.span.holds(i))
        });
        if uncovered_target {
            return None;
        }
        let best = hits.accepted.iter().max_by_key(|hit| hit.span.len)?;
        let part = part_run(&tokens);
        let direction = best
            .variant
            .is_none()
            .then(|| direction_of(&tokens))
            .flatten();
        answer(
            hits.intent,
            context,
            best.variant,
            part.as_deref(),
            direction,
        )
        .map(|mut found| {
            found.text = format_steps(&found.text);
            found
        })
    }
}

/// First words of a step: a clause that starts with one begins a new step.
const ACTION_WORDS: &[&str] = &[
    "press",
    "hold",
    "select",
    "click",
    "move",
    "drag",
    "hover",
    "type",
    "scroll",
    "pick",
    "choose",
    "open",
    "go",
    "use",
    "enter",
    "set",
    "add",
    "release",
    "switch",
    "right-click",
    "double-click",
    "shift+click",
    "ctrl+click",
    "find",
    "check",
    "turn",
    "change",
    "rotate",
    "scale",
    "grab",
    "slide",
    "apply",
    "save",
    "delete",
    "join",
    "merge",
    "fill",
    "leave",
    "exit",
    "tap",
    "give",
    "name",
    "start",
    "keep",
    "look",
    "zoom",
    "hide",
    "show",
    "snap",
    "duplicate",
    "render",
    "put",
    "drop",
];

/// Leading words that only join steps ("First press Tab", "then click").
const JOIN_WORDS: &[&str] = &["first", "then", "and"];

fn strip_joins(clause: &str) -> &str {
    let mut clause = clause.trim();
    loop {
        let lower = clause.to_lowercase();
        let Some(word) = JOIN_WORDS
            .iter()
            .find(|w| lower.starts_with(*w) && lower[w.len()..].starts_with([' ', ':']))
        else {
            return clause;
        };
        clause = clause[word.len()..].trim_start_matches([' ', ':']);
    }
}

fn is_action(clause: &str) -> bool {
    let first = clause
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    ACTION_WORDS.contains(&first.trim_end_matches([',', '.', ':']))
}

/// Splits `text` at each separator outside brackets; the ". " of a list
/// number ("4. ") does not split.
fn split_top(text: &str, seps: &[&str]) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < text.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            if let Some(sep) = seps.iter().find(|sep| text[i..].starts_with(**sep)) {
                // "4. " that starts a part is a list number, not a sentence end.
                let list_number = sep.starts_with('.')
                    && i > start
                    && text[start..i].trim().bytes().all(|b| b.is_ascii_digit());
                if !list_number {
                    parts.push(text[start..i + sep.trim_end().len()].to_string());
                    i += sep.len();
                    start = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    parts.push(text[start..].to_string());
    parts
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

fn as_step(clause: &str) -> String {
    let clause = clause.trim().trim_end_matches([',', ':', '.', ';']).trim();
    let mut chars = clause.chars();
    let first = chars
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    format!("{first}{}.", chars.as_str())
}

/// Shapes a router answer as short numbered steps, one action each:
/// "Extrude: Select faces, press E, click." becomes "Extrude:\n1. Select
/// faces.\n2. Press E.\n3. Click.". A first sentence that is no action
/// stays as an intro line. Text with fewer than 2 actions, or that is
/// numbered already, stays as it is.
pub fn format_steps(text: &str) -> String {
    let text = text.trim();
    if text.starts_with("1. ") || text.contains("\n1. ") {
        return text.to_string();
    }
    let (mut head, body) = match text.split_once(": ") {
        Some((before, after))
            if !before.contains(['.', ','])
                && before.split_whitespace().count() <= 8
                && before.starts_with(|c: char| c.is_uppercase()) =>
        {
            (Some(format!("{before}:")), after)
        }
        _ => (None, text),
    };
    let mut steps: Vec<String> = Vec::new();
    for (n, sentence) in split_top(body, &[". "]).iter().enumerate() {
        let sentence = sentence.trim_end_matches('.');
        let opening = strip_joins(sentence);
        if n == 0 && head.is_none() && (!is_action(opening) || sentence.contains(" works in ")) {
            head = Some(format!("{sentence}."));
            continue;
        }
        if let (Some(rest), Some(last)) = (sentence.strip_prefix("Or "), steps.last_mut()) {
            // "Or click one": another way to do the step before.
            last.pop();
            last.push_str(", or ");
            last.push_str(rest);
            last.push('.');
            continue;
        }
        let clauses = split_top(sentence, &[", ", ": ", "; "]);
        if sentence.starts_with("To ") || !clauses.iter().any(|c| is_action(strip_joins(c))) {
            // A note ("Ctrl+S again saves over it") is a line of its own.
            steps.push(as_step(sentence));
            continue;
        }
        let mut lead = String::new();
        for (k, raw) in clauses.iter().enumerate() {
            let clause = strip_joins(raw);
            if clause.is_empty() {
                continue;
            }
            if is_action(clause) {
                let step = if lead.is_empty() {
                    clause.to_string()
                } else {
                    format!("{lead}{clause}")
                };
                steps.push(as_step(&step));
                lead.clear();
            } else if k == 0 || !lead.is_empty() || steps.is_empty() {
                // A lead-in ("The first time,") goes with the next action.
                lead.push_str(raw.trim().trim_end_matches(';'));
                lead.push(' ');
            } else if let Some(last) = steps.last_mut() {
                // Not an action ("then Z"): it stays with the step, in its own words.
                last.pop();
                last.push_str(", ");
                last.push_str(raw.trim().trim_end_matches([',', ':', '.', ';']));
                last.push('.');
            }
        }
    }
    if steps.len() < 2 {
        return text.to_string();
    }
    let mut out = head.map(|h| vec![h]).unwrap_or_default();
    out.extend(
        steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {s}", i + 1)),
    );
    out.join("\n")
}

/// Words that say nothing about the action; [`Router::suggest`] skips them.
const VAGUE_WORDS: &[&str] = &[
    "how", "do", "i", "can", "you", "what", "is", "it", "this", "that", "with", "my", "get", "to",
    "of", "on", "in", "at", "for", "and", "or", "me", "make", "want", "please", "where", "blender",
    "about",
];

/// The most intents [`Router::suggest`] names.
pub const MAX_SUGGESTIONS: usize = 3;

/// `true` when two words share their first 4 letters (both 4 or more
/// letters long) or are equal: "rounder" and "round".
fn similar(a: &str, b: &str) -> bool {
    a == b || (a.len() >= 4 && b.len() >= 4 && a.get(..4) == b.get(..4))
}

impl Router {
    /// Up to [`MAX_SUGGESTIONS`] intents that share words with the question,
    /// most shared words first, as "Bevel (Ctrl+B)". For a question the
    /// router did not answer.
    pub fn suggest(&self, question: &str) -> Vec<String> {
        let words: Vec<String> = normalize(question)
            .into_iter()
            .filter(|w| !VAGUE_WORDS.contains(&w.as_str()))
            .collect();
        let mut scored: Vec<(usize, usize, &Intent)> = INTENTS
            .iter()
            .enumerate()
            .filter_map(|(order, intent)| {
                let title = intent.title.to_lowercase();
                let vocabulary: Vec<&str> = intent
                    .phrases
                    .iter()
                    .flat_map(|p| p.split(' '))
                    .chain(title.split(|c: char| !c.is_alphanumeric()))
                    .filter(|w| !w.is_empty() && *w != "~")
                    .collect();
                let score = words
                    .iter()
                    .filter(|w| vocabulary.iter().any(|v| similar(w, v)))
                    .count();
                (score > 0).then_some((score, order, intent))
            })
            .collect();
        scored.sort_by_key(|&(score, order, _)| (std::cmp::Reverse(score), order));
        scored
            .into_iter()
            .take(MAX_SUGGESTIONS)
            .map(|(_, _, intent)| {
                if intent.keys.is_empty() {
                    intent.title.to_string()
                } else {
                    format!("{} ({})", intent.title, intent.keys.join("+"))
                }
            })
            .collect()
    }
}

/// Routes a question about a button: by toolbar tool, then by operator.
fn route_button(button: &Button, context: &ContextSnapshot) -> Option<IntentMatch> {
    if let Some(tool) = button.tool.as_deref().filter(|t| !t.is_empty()) {
        if let [intent] = only(|intent| intent.tools.contains(&tool)).as_slice() {
            let mut hit = answer(intent, context, None, None, None)?;
            if hit.mode_ok {
                hit.highlight = Highlight::Region {
                    area_type: "VIEW_3D".to_string(),
                    region_type: "TOOLS".to_string(),
                    keys: keys_of(intent),
                };
            }
            return Some(hit);
        }
    }
    let operator = normalize_operator(button.operator.as_deref()?);
    if operator == TOOL_SET_OPERATOR {
        return None;
    }
    match only(|intent| intent.operators.contains(&operator.as_str())).as_slice() {
        [intent] => answer(intent, context, None, None, None),
        _ => None,
    }
}

fn only(pred: impl Fn(&Intent) -> bool) -> Vec<&'static Intent> {
    INTENTS.iter().filter(|intent| pred(intent)).collect()
}

/// `MESH_OT_extrude_region_move` → `mesh.extrude_region_move`; a dotted id
/// stays as it is (lowercased).
pub fn normalize_operator(id: &str) -> String {
    match id.split_once("_OT_") {
        Some((module, name)) => format!("{}.{}", module.to_lowercase(), name),
        None => id.trim().to_lowercase(),
    }
}

/// Where a phrase matched: `len` tokens from `start` (a loose phrase's gap
/// words included).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    start: usize,
    len: usize,
}

impl Span {
    fn end(&self) -> usize {
        self.start + self.len
    }

    fn holds(&self, index: usize) -> bool {
        (self.start..self.end()).contains(&index)
    }

    /// `true` when `self` is longer than `other` and contains it.
    fn covers(&self, other: &Span) -> bool {
        self.len > other.len && self.contains(other)
    }

    /// `true` when `self` spans the same tokens as `other` or more.
    fn contains(&self, other: &Span) -> bool {
        self.start <= other.start && other.end() <= self.end()
    }
}

/// Lowercases, replaces punctuation with spaces and drops stop words.
fn normalize(question: &str) -> Vec<String> {
    question
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !STOP_WORDS.contains(word))
        .map(str::to_string)
        .collect()
}

/// The accepted and rejected matches of every phrase of `intent`.
fn match_intent(intent: &'static Intent, tokens: &[String]) -> IntentHits {
    let mut hits = IntentHits {
        intent,
        accepted: Vec::new(),
        rejected: Vec::new(),
    };
    let phrases = intent
        .phrases
        .iter()
        .map(|phrase| (*phrase, None))
        .chain(intent.variants.iter().map(|v| (v.phrase, Some(v))));
    for (phrase, variant) in phrases {
        for (span, gap_ok) in phrase_spans(tokens, phrase) {
            if gap_ok {
                hits.accepted.push(Hit {
                    span,
                    exact: !phrase.contains('~'),
                    variant,
                });
            } else {
                hits.rejected.push(span);
            }
        }
    }
    hits
}

/// Every place where `phrase` appears, with `true` when its gap (if any)
/// holds only part and filler words.
///
/// Exact words must follow each other; a `~` allows 0 to [`MAX_GAP`] words
/// before the next word. The nearest next word is taken.
fn phrase_spans(tokens: &[String], phrase: &str) -> Vec<(Span, bool)> {
    let words: Vec<&str> = phrase.split(' ').collect();
    let mut spans = Vec::new();
    for start in 0..tokens.len() {
        if let Some((end, gap_ok)) = match_at(tokens, &words, start) {
            spans.push((
                Span {
                    start,
                    len: end - start,
                },
                gap_ok,
            ));
        }
    }
    spans
}

/// Matches `words` from `start`. Returns the end index and whether every gap
/// word is a part or filler word.
fn match_at(tokens: &[String], words: &[&str], start: usize) -> Option<(usize, bool)> {
    let mut at = start;
    let mut gap_ok = true;
    let mut words = words.iter().peekable();
    while let Some(word) = words.next() {
        if *word == "~" {
            let next = words.next()?;
            let found =
                (0..=MAX_GAP).find(|skip| tokens.get(at + skip) == Some(&next.to_string()))?;
            gap_ok &= tokens[at..at + found]
                .iter()
                .all(|t| PART_WORDS.contains(&t.as_str()) || FILLER_WORDS.contains(&t.as_str()));
            at += found + 1;
        } else {
            if tokens.get(at).map(String::as_str) != Some(*word) {
                return None;
            }
            at += 1;
        }
    }
    Some((at, gap_ok))
}

/// `true` for an edit mode other than `EDIT_MESH` (`EDIT_CURVE`, ...).
fn is_other_edit_mode(mode: &Mode) -> bool {
    matches!(mode, Mode::Other(name) if name.starts_with("EDIT_"))
}

fn keys_of(intent: &Intent) -> Vec<String> {
    intent.keys.iter().map(|key| key.to_string()).collect()
}

/// The first run of part words in the question: "middle ring", "bottom
/// corners", "top".
fn part_run(tokens: &[String]) -> Option<String> {
    let is_part = |t: &String| PART_WORDS.contains(&t.as_str());
    let start = tokens.iter().position(is_part)?;
    let run: Vec<&str> = tokens[start..]
        .iter()
        .take_while(|t| is_part(t))
        .map(String::as_str)
        .collect();
    Some(run.join(" "))
}

/// A direction word of the question: (axis key, sign of a typed number,
/// the word).
type Direction = (&'static str, &'static str, &'static str);

const DIRECTIONS: &[Direction] = &[
    ("Z", "", "up"),
    ("Z", "-", "down"),
    ("X", "-", "left"),
    ("X", "", "right"),
];

fn direction_of(tokens: &[String]) -> Option<Direction> {
    DIRECTIONS
        .iter()
        .find(|(_, _, word)| tokens.iter().any(|t| t == word))
        .copied()
}

/// The hint added to an Edit Mode answer that asks for a selection when
/// nothing is selected.
const SELECT_HINT: &str = " To select: click, Shift+click to add, B to drag a box, A for all.";

/// `true` when the snapshot shows no selected element (or no counts).
fn nothing_selected(context: &ContextSnapshot) -> bool {
    context
        .edit_counts
        .as_ref()
        .is_none_or(|counts| counts.verts == 0 && counts.faces == 0 && counts.edges == 0)
}

/// `true` when the steps already name the keys ("press E", "Right-click").
fn steps_name_keys(steps: &str, keys: &str) -> bool {
    steps
        .to_lowercase()
        .contains(&format!("press {}", keys.to_lowercase()))
        || (keys.len() > 1 && steps.contains(keys))
}

/// The steps for the matched phrase and the part word of the question.
fn steps_for(intent: &Intent, variant: Option<&Variant>, part: Option<&str>) -> String {
    let part_steps = match variant {
        Some(v) => v.part_steps,
        None => intent.part_steps,
    };
    match (part, part_steps) {
        (Some(part), Some(steps)) => steps.replace("{part}", part),
        _ => variant
            .and_then(|v| v.steps)
            .unwrap_or(intent.steps)
            .to_string(),
    }
}

fn answer(
    intent: &Intent,
    context: &ContextSnapshot,
    variant: Option<&Variant>,
    part: Option<&str>,
    direction: Option<Direction>,
) -> Option<IntentMatch> {
    let mode = context.mode();
    if intent.mode == ModeNeed::EditMesh && is_other_edit_mode(mode) {
        // The tool may work here too (E extrudes curve points); the LLM knows.
        return None;
    }
    let mode_ok = match intent.mode {
        ModeNeed::Any => true,
        ModeNeed::Object => *mode == Mode::Object,
        ModeNeed::EditMesh => *mode == Mode::EditMesh,
    };
    let mut steps = match (direction, intent.direction_steps) {
        (Some((axis, sign, dir)), Some(template)) => template
            .replace("{axis}", axis)
            .replace("{sign}", sign)
            .replace("{dir}", dir),
        _ => steps_for(intent, variant, part),
    };
    if !mode_ok {
        return Some(wrong_mode(intent, context, &steps));
    }
    if intent.mode == ModeNeed::EditMesh
        && steps.to_lowercase().contains("select")
        && !steps.contains("Shift+click")
        && nothing_selected(context)
    {
        steps.push_str(SELECT_HINT);
    }
    let keys = intent.keys.join("+");
    let text = if keys.is_empty() || steps_name_keys(&steps, &keys) {
        format!("{}: {}", intent.title, steps)
    } else {
        format!("{}: press {}. {}", intent.title, keys, steps)
    };
    let highlight = match intent.show {
        Show::Key => Highlight::Key {
            keys: keys_of(intent),
        },
        Show::ViewportPoint => Highlight::ViewportPoint {
            keys: keys_of(intent),
        },
        Show::PropertiesTab(tab) => Highlight::PropertiesTab {
            tab: tab.to_string(),
        },
        Show::Region(area_type, region_type) => Highlight::Region {
            area_type: area_type.to_string(),
            region_type: region_type.to_string(),
            keys: keys_of(intent),
        },
    };
    Some(IntentMatch {
        intent_id: intent.id,
        mode_ok,
        text,
        highlight,
    })
}

fn wrong_mode(intent: &Intent, context: &ContextSnapshot, steps: &str) -> IntentMatch {
    let mode = context.mode();
    let tab = || Highlight::Key {
        keys: vec!["Tab".to_string()],
    };
    let (text, highlight) = match intent.mode {
        ModeNeed::EditMesh if *mode == Mode::Object => {
            let is_mesh = context
                .active_object
                .as_ref()
                .is_some_and(|object| object.object_type == "MESH");
            if is_mesh {
                (
                    format!(
                        "{} works in Edit Mode. First press Tab to enter Edit Mode, then: {}",
                        intent.title, steps
                    ),
                    tab(),
                )
            } else {
                (
                    format!(
                        "{} works in Edit Mode on a mesh. Select a mesh object first, then \
                         press Tab to enter Edit Mode, then: {}",
                        intent.title, steps
                    ),
                    Highlight::None,
                )
            }
        }
        ModeNeed::Object if *mode == Mode::EditMesh || is_other_edit_mode(mode) => (
            format!(
                "{} works in Object Mode. First press Tab to enter Object Mode, then: {}",
                intent.title, steps
            ),
            tab(),
        ),
        _ => {
            let target = match intent.mode {
                ModeNeed::EditMesh => "Edit Mode",
                _ => "Object Mode",
            };
            (
                format!(
                    "{} works in {target}. First switch to {target} with the mode menu in the \
                     3D viewport header, then: {}",
                    intent.title, steps
                ),
                Highlight::None,
            )
        }
    };
    IntentMatch {
        intent_id: intent.id,
        mode_ok: false,
        text,
        highlight,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Class sweep: a loose phrase that a change adds or widens must not
    /// send an exact phrase of another intent to the LLM. Every exact phrase,
    /// alone or in a question frame, routes to its own intent.
    #[test]
    fn every_exact_phrase_routes_to_its_own_intent_in_a_question_frame() {
        let router = Router::new();
        let context = ContextSnapshot {
            mode: Mode::Object,
            ..ContextSnapshot::default()
        };
        let mut wrong = Vec::new();
        for intent in INTENTS {
            let exact = intent
                .phrases
                .iter()
                .copied()
                .chain(intent.variants.iter().map(|v| v.phrase))
                .filter(|phrase| !phrase.contains('~'));
            for phrase in exact {
                for frame in ["{}", "how do I {}?", "can you {} please"] {
                    let question = frame.replace("{}", phrase);
                    let got = router.route(&question, &context).map(|hit| hit.intent_id);
                    if got != Some(intent.id) {
                        wrong.push(format!("{question:?} gave {got:?}, not {}", intent.id));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
