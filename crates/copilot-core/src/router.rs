//! The System 1 keyword router: instant, offline answers for common questions.
//!
//! The router normalizes the question, finds the intent whose keyword phrase
//! matches with the most words, and checks the mode precondition. Questions
//! that start with "why" or have more than [`MAX_TOKENS`] words go to the LLM,
//! because a keyword answer would miss their point.

use crate::context::{ContextSnapshot, Mode};
use crate::highlight::Highlight;

/// Questions with more words than this go to the LLM.
pub const MAX_TOKENS: usize = 12;

/// Words dropped before matching.
const STOP_WORDS: &[&str] = &["a", "an", "the"];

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
}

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
    },
    Intent {
        id: "inset",
        title: "Inset faces",
        phrases: &["inset"],
        mode: ModeNeed::EditMesh,
        keys: &["I"],
        steps: "Select faces, press I, move the mouse inward, click to confirm.",
        show: Show::ViewportPoint,
    },
    Intent {
        id: "bevel",
        title: "Bevel",
        phrases: &["bevel", "rounded edges", "round edges", "chamfer"],
        mode: ModeNeed::EditMesh,
        keys: &["Ctrl", "B"],
        steps: "Select edges, press Ctrl+B, move the mouse, scroll for more segments, click.",
        show: Show::ViewportPoint,
    },
    Intent {
        id: "loop_cut",
        title: "Loop cut",
        phrases: &["loop cut", "loopcut", "edge loop"],
        mode: ModeNeed::EditMesh,
        keys: &["Ctrl", "R"],
        steps: "Press Ctrl+R, hover an edge to preview the loop, click, then slide and click.",
        show: Show::Key,
    },
    Intent {
        id: "knife",
        title: "Knife",
        phrases: &["knife", "cut across"],
        mode: ModeNeed::EditMesh,
        keys: &["K"],
        steps: "Press K, click points along the cut, press Enter to confirm.",
        show: Show::Key,
    },
    Intent {
        id: "grab",
        title: "Move (grab)",
        phrases: &["move", "grab", "translate"],
        mode: ModeNeed::Any,
        keys: &["G"],
        steps: "Press G, move the mouse, click to confirm. Press X, Y or Z to lock an axis.",
        show: Show::Key,
    },
    Intent {
        id: "rotate",
        title: "Rotate",
        phrases: &["rotate", "rotation"],
        mode: ModeNeed::Any,
        keys: &["R"],
        steps: "Press R, move the mouse, click to confirm. Press X, Y or Z to lock an axis.",
        show: Show::Key,
    },
    Intent {
        id: "scale",
        title: "Scale",
        phrases: &["scale", "resize", "make bigger", "make smaller"],
        mode: ModeNeed::Any,
        keys: &["S"],
        steps: "Press S, move the mouse, click to confirm. Type a number for an exact factor.",
        show: Show::Key,
    },
    Intent {
        id: "toggle_edit_mode",
        title: "Switch between Object Mode and Edit Mode",
        phrases: &["edit mode", "object mode", "switch mode"],
        mode: ModeNeed::Any,
        keys: &["Tab"],
        steps: "Hover the 3D viewport and press Tab.",
        show: Show::Key,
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
        show: Show::Key,
    },
    Intent {
        id: "select_all",
        title: "Select all or none",
        phrases: &["select all", "select everything", "deselect"],
        mode: ModeNeed::Any,
        keys: &["A"],
        steps: "Press A to select all. Press Alt+A to select none.",
        show: Show::Key,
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
        mode: ModeNeed::Any,
        keys: &["Shift", "A"],
        steps: "Hover the 3D viewport, press Shift+A, pick Mesh and the shape.",
        show: Show::Key,
    },
    Intent {
        id: "delete",
        title: "Delete",
        phrases: &["delete", "remove", "erase"],
        mode: ModeNeed::Any,
        keys: &["X"],
        steps: "Press X and pick what to delete (or press Delete).",
        show: Show::Key,
    },
    Intent {
        id: "duplicate",
        title: "Duplicate",
        phrases: &["duplicate", "copy", "clone"],
        mode: ModeNeed::Any,
        keys: &["Shift", "D"],
        steps: "Press Shift+D, move the copy, click to place it.",
        show: Show::Key,
    },
    Intent {
        id: "join",
        title: "Join objects",
        phrases: &["join", "combine objects", "merge objects"],
        mode: ModeNeed::Object,
        keys: &["Ctrl", "J"],
        steps: "Select the objects, the target last (active), press Ctrl+J.",
        show: Show::Key,
    },
    Intent {
        id: "separate",
        title: "Separate",
        phrases: &["separate", "split mesh", "detach"],
        mode: ModeNeed::EditMesh,
        keys: &["P"],
        steps: "Select the part, press P, pick Selection.",
        show: Show::Key,
    },
    Intent {
        id: "merge",
        title: "Merge vertices",
        phrases: &["merge", "weld", "collapse"],
        mode: ModeNeed::EditMesh,
        keys: &["M"],
        steps: "Select the vertices, press M, pick At Center or By Distance.",
        show: Show::ViewportPoint,
    },
    Intent {
        id: "shade_smooth",
        title: "Shade smooth",
        phrases: &["shade smooth", "smooth shading", "smooth shade"],
        mode: ModeNeed::Object,
        keys: &["Right-click"],
        steps: "Right-click the object in the 3D viewport and pick Shade Smooth.",
        show: Show::Key,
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
        mode: ModeNeed::Any,
        keys: &["Numpad ."],
        steps: "Hover the 3D viewport and press Numpad . (period).",
        show: Show::Key,
    },
    Intent {
        id: "toggle_sidebar",
        title: "Sidebar (N panel)",
        phrases: &["sidebar", "n panel", "side panel"],
        mode: ModeNeed::Any,
        keys: &["N"],
        steps: "Hover the 3D viewport and press N.",
        show: Show::Key,
    },
    Intent {
        id: "undo",
        title: "Undo",
        phrases: &["undo", "go back", "revert"],
        mode: ModeNeed::Any,
        keys: &["Ctrl", "Z"],
        steps: "Press Ctrl+Z. Press Ctrl+Shift+Z to redo.",
        show: Show::Key,
    },
    Intent {
        id: "add_modifier",
        title: "Add a modifier",
        phrases: &["modifier", "modifiers", "add modifier"],
        mode: ModeNeed::Any,
        keys: &[],
        steps: "In the Properties editor open the Modifier tab (wrench), click Add Modifier.",
        show: Show::PropertiesTab("MODIFIER"),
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
        show: Show::Key,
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
    pub fn route(&self, question: &str, context: &ContextSnapshot) -> Option<IntentMatch> {
        let tokens = normalize(question);
        if tokens.is_empty() || tokens.len() > MAX_TOKENS || tokens[0] == "why" {
            return None;
        }
        let mut best: Option<(&Intent, usize)> = None;
        for intent in INTENTS {
            let score = intent
                .phrases
                .iter()
                .filter_map(|phrase| phrase_score(&tokens, phrase))
                .max()
                .unwrap_or(0);
            if score > 0 && best.is_none_or(|(_, best_score)| score > best_score) {
                best = Some((intent, score));
            }
        }
        best.map(|(intent, _)| answer(intent, context.mode()))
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

/// The word count of `phrase` if its words appear in a row in `tokens`.
fn phrase_score(tokens: &[String], phrase: &str) -> Option<usize> {
    let words: Vec<&str> = phrase.split(' ').collect();
    tokens
        .windows(words.len())
        .any(|window| window.iter().zip(&words).all(|(t, w)| t == w))
        .then_some(words.len())
}

fn keys_of(intent: &Intent) -> Vec<String> {
    intent.keys.iter().map(|key| key.to_string()).collect()
}

fn answer(intent: &Intent, mode: &Mode) -> IntentMatch {
    let mode_ok = match intent.mode {
        ModeNeed::Any => true,
        ModeNeed::Object => *mode == Mode::Object,
        ModeNeed::EditMesh => *mode == Mode::EditMesh,
    };
    if !mode_ok {
        return wrong_mode(intent, mode);
    }
    let text = if intent.keys.is_empty() {
        format!("{}: {}", intent.title, intent.steps)
    } else {
        format!(
            "{}: press {}. {}",
            intent.title,
            intent.keys.join("+"),
            intent.steps
        )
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
    };
    IntentMatch {
        intent_id: intent.id,
        mode_ok,
        text,
        highlight,
    }
}

fn wrong_mode(intent: &Intent, mode: &Mode) -> IntentMatch {
    let (target, from_other_mode_by_tab) = match intent.mode {
        ModeNeed::EditMesh => ("Edit Mode", *mode == Mode::Object),
        _ => ("Object Mode", *mode == Mode::EditMesh),
    };
    let (text, highlight) = if from_other_mode_by_tab {
        (
            format!(
                "{} works in {target}. First press Tab to enter {target}, then: {}",
                intent.title, intent.steps
            ),
            Highlight::Key {
                keys: vec!["Tab".to_string()],
            },
        )
    } else {
        (
            format!(
                "{} works in {target}. First switch to {target} with the mode menu in the \
                 3D viewport header, then: {}",
                intent.title, intent.steps
            ),
            Highlight::None,
        )
    };
    IntentMatch {
        intent_id: intent.id,
        mode_ok: false,
        text,
        highlight,
    }
}
