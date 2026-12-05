//! The highlight contract shared by the router and the LLM path.

use serde::{Deserialize, Serialize};

/// What the addon highlights in Blender after an answer.
///
/// The addon builds only these highlights. A ring on one Properties tab is
/// not possible: Blender's Python API gives no rectangle for a single tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Highlight {
    /// A key label in the 3D viewport and a status-bar hint.
    Key {
        /// The keys to press together, for example `["Ctrl", "B"]`.
        keys: Vec<String>,
    },
    /// A ring at the selection centre in the 3D viewport, plus a key label.
    ViewportPoint {
        /// The keys to press together.
        keys: Vec<String>,
    },
    /// An outline of the Properties tab column, a status hint and a
    /// "Show me" button that switches to the tab.
    PropertiesTab {
        /// The `SpaceProperties.context` identifier, for example `MODIFIER`.
        tab: String,
    },
    /// An outline of a whole editor area.
    Editor {
        /// The `Area.type` identifier, for example `VIEW_3D`.
        area_type: String,
    },
    /// No highlight.
    #[default]
    None,
}
