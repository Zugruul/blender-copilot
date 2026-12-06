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
    /// An outline of one region of an area, with an optional key label.
    Region {
        /// The `Area.type` identifier, for example `VIEW_3D`.
        area_type: String,
        /// The `Region.type`; one of [`REGION_TYPES`].
        region_type: String,
        /// The keys of the optional key label.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<String>,
    },
    /// An outline of the area the question came from ("Ask here").
    HoverArea,
    /// No highlight.
    #[default]
    None,
}

/// The region types a [`Highlight::Region`] may name.
pub const REGION_TYPES: &[&str] = &[
    "HEADER",
    "TOOL_HEADER",
    "TOOLS",
    "UI",
    "WINDOW",
    "NAVIGATION_BAR",
];

impl Highlight {
    /// The highlight, or [`Highlight::None`] when it names a region type
    /// that is not in [`REGION_TYPES`].
    pub fn validated(self) -> Highlight {
        match &self {
            Highlight::Region { region_type, .. }
                if !REGION_TYPES.contains(&region_type.as_str()) =>
            {
                Highlight::None
            }
            _ => self,
        }
    }

    /// Reads a highlight from JSON. An unknown kind or a bad field gives
    /// [`Highlight::None`].
    pub fn from_value(value: &serde_json::Value) -> Highlight {
        serde_json::from_value::<Highlight>(value.clone())
            .map(Highlight::validated)
            .unwrap_or_default()
    }
}
