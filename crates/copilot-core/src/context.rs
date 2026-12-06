//! The Blender context snapshot that the addon sends with each question.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    /// The mesh select mode (`VERT`, `EDGE`, `FACE`), only in `EDIT_MESH`.
    pub select_mode: Vec<String>,
    /// The area and region under the mouse ("Ask here").
    pub hover: Option<Hover>,
    /// The last operators, newest last.
    pub recent_operators: Vec<RecentOperator>,
    /// A counter that goes up each time an operator runs. Not sent to the LLM.
    pub op_seq: u64,
    /// Details of the selected objects.
    pub selection: Option<Selection>,
    /// The area types of the screen.
    pub areas: Vec<String>,
}

/// The area and region under the mouse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Hover {
    /// `Area.type`.
    pub area: Option<String>,
    /// `Area.ui_type`.
    pub ui_type: Option<String>,
    /// `Region.type`.
    pub region: Option<String>,
}

/// One entry of `wm.operators`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RecentOperator {
    /// The `bl_idname`, for example `MESH_OT_merge`.
    pub id: String,
    /// The operator name.
    pub name: String,
}

/// Details of the selected objects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Selection {
    /// Object type → count.
    pub types: BTreeMap<String, u32>,
    /// The modifier types of the active object.
    pub modifiers: Vec<String>,
    /// Material slots of the active object.
    pub material_slots: u32,
    /// Material slots that hold a material.
    pub materials: u32,
}

/// The longest string kept in a snapshot, in chars.
pub const MAX_STRING_CHARS: usize = 64;
const MAX_RECENT_OPERATORS: usize = 5;
const MAX_MODIFIERS: usize = 8;
const MAX_AREAS: usize = 12;
const MAX_TYPES: usize = 8;
const MAX_SELECT_MODE: usize = 3;

fn cut(text: &mut String) {
    if let Some((index, _)) = text.char_indices().nth(MAX_STRING_CHARS) {
        text.truncate(index);
    }
}

fn cut_opt(text: &mut Option<String>) {
    if let Some(text) = text {
        cut(text);
    }
}

fn cut_list(list: &mut Vec<String>, max: usize) {
    list.truncate(max);
    list.iter_mut().for_each(cut);
}

/// Drops nulls, empty strings, empty lists and empty objects.
fn prune(value: &mut Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Array(items) => {
            items.retain_mut(prune);
            !items.is_empty()
        }
        Value::Object(map) => {
            map.retain(|_, v| prune(v));
            !map.is_empty()
        }
        _ => true,
    }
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

/// The longest button description stored as a question.
const MAX_DESCRIBE_CHARS: usize = 64;

impl Button {
    /// The question stored in memory for a button ask with an empty
    /// question: "About the button: <label, else tool, else operator, else
    /// prop>", at most 64 chars.
    pub fn describe(&self) -> String {
        let name = [&self.label, &self.tool, &self.operator, &self.prop]
            .into_iter()
            .filter_map(|field| field.as_deref().map(str::trim))
            .find(|s| !s.is_empty());
        let text = match name {
            Some(name) => format!("About the button: {name}"),
            None => "About the button".to_string(),
        };
        text.chars().take(MAX_DESCRIBE_CHARS).collect()
    }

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

    /// Cuts every list and string to its cap. The core calls it on each
    /// snapshot it reads; the addon caps too.
    pub fn cap(&mut self) {
        if let Some(object) = &mut self.active_object {
            cut(&mut object.name);
            cut(&mut object.object_type);
        }
        if let Mode::Other(name) = &mut self.mode {
            cut(name);
        }
        cut_opt(&mut self.editor);
        cut_opt(&mut self.properties_tab);
        cut_opt(&mut self.last_operator);
        if let Some(button) = &mut self.button {
            cut_opt(&mut button.operator);
            cut_opt(&mut button.tool);
            cut_opt(&mut button.prop);
            cut_opt(&mut button.label);
        }
        cut_list(&mut self.select_mode, MAX_SELECT_MODE);
        if let Some(hover) = &mut self.hover {
            cut_opt(&mut hover.area);
            cut_opt(&mut hover.ui_type);
            cut_opt(&mut hover.region);
        }
        let extra = self
            .recent_operators
            .len()
            .saturating_sub(MAX_RECENT_OPERATORS);
        self.recent_operators.drain(..extra);
        for operator in &mut self.recent_operators {
            cut(&mut operator.id);
            cut(&mut operator.name);
        }
        if let Some(selection) = &mut self.selection {
            let types = std::mem::take(&mut selection.types);
            selection.types = types
                .into_iter()
                .take(MAX_TYPES)
                .map(|(mut key, count)| {
                    cut(&mut key);
                    (key, count)
                })
                .collect();
            cut_list(&mut selection.modifiers, MAX_MODIFIERS);
        }
        cut_list(&mut self.areas, MAX_AREAS);
    }

    /// The snapshot as compact JSON for the LLM: no nulls, no empty fields,
    /// no `op_seq`. Recent operators are ids only; `last_operator` and a
    /// `hover.ui_type` equal to `hover.area` are dropped as repeats.
    pub fn prompt_json(&self) -> String {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Value::Object(map) = &mut value {
            map.remove("op_seq");
            if !self.recent_operators.is_empty() {
                map.remove("last_operator");
                let ids = self
                    .recent_operators
                    .iter()
                    .map(|op| Value::String(op.id.clone()))
                    .collect();
                map.insert("recent_operators".to_string(), Value::Array(ids));
            }
            if let Some(Value::Object(hover)) = map.get_mut("hover") {
                if hover.get("ui_type") == hover.get("area") {
                    hover.remove("ui_type");
                }
            }
        }
        prune(&mut value);
        value.to_string()
    }

    /// The scene summary that goes with each CLI question: at most
    /// [`SCENE_SUMMARY_CHARS`] chars (about 256 tokens). Fields in priority
    /// order; when the text is too long, fields go from the end of the list.
    pub fn scene_summary(&self) -> String {
        const ORDER: &[&str] = &[
            "mode",
            "active_object",
            "selected_count",
            "edit_counts",
            "select_mode",
            "hover",
            "editor",
            "properties_tab",
            "button",
            "recent_operators",
            "selection",
            "areas",
        ];
        let value: Value = serde_json::from_str(&self.prompt_json()).unwrap_or(Value::Null);
        let Value::Object(mut map) = value else {
            return "{}".to_string();
        };
        if let Some(Value::Array(ops)) = map.get_mut("recent_operators") {
            let extra = ops.len().saturating_sub(5);
            ops.drain(..extra);
        }
        if let Some(Value::Object(selection)) = map.get_mut("selection") {
            selection.retain(|k, _| k == "modifiers" || k == "materials");
        }
        let mut fields: Vec<(String, Value)> = ORDER
            .iter()
            .filter_map(|k| map.remove(*k).map(|v| (k.to_string(), v)))
            .collect();
        loop {
            let object: serde_json::Map<String, Value> = fields.iter().cloned().collect();
            let text = Value::Object(object).to_string();
            if text.chars().count() <= SCENE_SUMMARY_CHARS || fields.len() <= 1 {
                return text;
            }
            fields.pop();
        }
    }
}

/// The most chars of the scene summary of a CLI question.
pub const SCENE_SUMMARY_CHARS: usize = 1024;
