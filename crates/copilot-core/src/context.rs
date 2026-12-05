//! The Blender context snapshot that the addon sends with each question.

use serde::{Deserialize, Serialize};

/// The Blender interaction mode (`bpy.context.mode`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Mode {
    /// `OBJECT`.
    Object,
    /// `EDIT_MESH`.
    EditMesh,
    /// Any other mode, with its Blender identifier (empty when unknown).
    Other(String),
}

impl Default for Mode {
    fn default() -> Self {
        Mode::Other(String::new())
    }
}

impl From<String> for Mode {
    fn from(value: String) -> Self {
        match value.as_str() {
            "OBJECT" => Mode::Object,
            "EDIT_MESH" => Mode::EditMesh,
            _ => Mode::Other(value),
        }
    }
}

impl From<Mode> for String {
    fn from(value: Mode) -> Self {
        match value {
            Mode::Object => "OBJECT".to_string(),
            Mode::EditMesh => "EDIT_MESH".to_string(),
            Mode::Other(other) => other,
        }
    }
}

/// The active object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ActiveObject {
    /// The object name.
    pub name: String,
    /// The object type, for example `MESH` or `CAMERA`.
    #[serde(rename = "type")]
    pub object_type: String,
}

/// Selected element counts in Edit Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EditCounts {
    /// Selected vertices.
    pub verts: u32,
    /// Selected edges.
    pub edges: u32,
    /// Selected faces.
    pub faces: u32,
}

/// What the addon knows about Blender when the user asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ContextSnapshot {
    /// The interaction mode.
    pub mode: Mode,
    /// The active object, if any.
    pub active_object: Option<ActiveObject>,
    /// The number of selected objects.
    pub selected_count: u32,
    /// Selected element counts, only in Edit Mode.
    pub edit_counts: Option<EditCounts>,
    /// The editor of the panel (`Area.type`).
    pub editor: Option<String>,
    /// The active tab of the first Properties editor.
    pub properties_tab: Option<String>,
    /// The `bl_idname` of the last registered operator.
    pub last_operator: Option<String>,
    /// The button the user right-clicked ("Ask Copilot about this").
    pub button: Option<Button>,
}

/// The button under the mouse when the user asked about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Button {
    /// The button's operator, as `mesh.x` or `MESH_OT_x`.
    pub operator: Option<String>,
    /// The toolbar tool id, for example `builtin.extrude_region`.
    pub tool: Option<String>,
    /// The data path of the button's property.
    pub prop: Option<String>,
    /// The button label.
    pub label: Option<String>,
}

impl Button {
    /// `true` when the button names an operator, a tool or a label.
    pub fn is_readable(&self) -> bool {
        [&self.operator, &self.tool, &self.label]
            .iter()
            .any(|field| field.as_deref().is_some_and(|s| !s.trim().is_empty()))
    }
}

impl ContextSnapshot {
    /// The interaction mode.
    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    /// `true` when the snapshot holds a readable button.
    pub fn has_button(&self) -> bool {
        self.button.as_ref().is_some_and(Button::is_readable)
    }
}
