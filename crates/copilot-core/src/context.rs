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
}

impl ContextSnapshot {
    /// The interaction mode.
    pub fn mode(&self) -> &Mode {
        &self.mode
    }
}
