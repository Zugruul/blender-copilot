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
        phrases: &["loop cut", "loopcut", "add edge loop"],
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
        phrases: &[
            "join objects",
            "join two objects",
            "combine objects",
            "merge objects",
        ],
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
    ///
    /// The router answers only when exactly one intent matches. A match that
    /// lies inside a longer phrase of another intent does not count ("apply
    /// scale" is not "scale"). A target word outside the matched phrase, a
    /// mesh tool in another edit mode, a "why" question or a long question
    /// also go to the LLM.
    pub fn route(&self, question: &str, context: &ContextSnapshot) -> Option<IntentMatch> {
        let tokens = normalize(question);
        if tokens.is_empty() || tokens.len() > MAX_TOKENS || tokens[0] == "why" {
            return None;
        }
        let matches: Vec<(&Intent, Vec<Span>)> = INTENTS
            .iter()
            .map(|intent| (intent, phrase_spans(&tokens, intent.phrases)))
            .filter(|(_, spans)| !spans.is_empty())
            .collect();
        let survivors: Vec<&(&Intent, Vec<Span>)> = matches
            .iter()
            .filter(|(intent, spans)| {
                spans.iter().any(|span| {
                    !matches.iter().any(|(other, other_spans)| {
                        other.id != intent.id && other_spans.iter().any(|o| o.covers(span))
                    })
                })
            })
            .collect();
        let [(intent, spans)] = survivors.as_slice() else {
            return None;
        };
        let uncovered_target = tokens.iter().enumerate().any(|(i, token)| {
            TARGET_WORDS.contains(&token.as_str()) && !spans.iter().any(|span| span.holds(i))
        });
        if uncovered_target {
            return None;
        }
        answer(intent, context)
    }
}

/// Where a phrase matched: `len` tokens from `start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    start: usize,
    len: usize,
}

impl Span {
    fn holds(&self, index: usize) -> bool {
        (self.start..self.start + self.len).contains(&index)
    }

    /// `true` when `self` is longer than `other` and contains it.
    fn covers(&self, other: &Span) -> bool {
        self.len > other.len
            && self.start <= other.start
            && other.start + other.len <= self.start + self.len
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

/// Every place where one of `phrases` appears, its words in a row.
fn phrase_spans(tokens: &[String], phrases: &[&str]) -> Vec<Span> {
    let mut spans = Vec::new();
    for phrase in phrases {
        let words: Vec<&str> = phrase.split(' ').collect();
        for (start, window) in tokens.windows(words.len()).enumerate() {
            if window.iter().zip(&words).all(|(t, w)| t == w) {
                spans.push(Span {
                    start,
                    len: words.len(),
                });
            }
        }
    }
    spans
}

/// `true` for an edit mode other than `EDIT_MESH` (`EDIT_CURVE`, ...).
fn is_other_edit_mode(mode: &Mode) -> bool {
    matches!(mode, Mode::Other(name) if name.starts_with("EDIT_"))
}

fn keys_of(intent: &Intent) -> Vec<String> {
    intent.keys.iter().map(|key| key.to_string()).collect()
}

fn answer(intent: &Intent, context: &ContextSnapshot) -> Option<IntentMatch> {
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
    if !mode_ok {
        return Some(wrong_mode(intent, context));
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
    Some(IntentMatch {
        intent_id: intent.id,
        mode_ok,
        text,
        highlight,
    })
}

fn wrong_mode(intent: &Intent, context: &ContextSnapshot) -> IntentMatch {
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
                        intent.title, intent.steps
                    ),
                    tab(),
                )
            } else {
                (
                    format!(
                        "{} works in Edit Mode on a mesh. Select a mesh object first, then \
                         press Tab to enter Edit Mode, then: {}",
                        intent.title, intent.steps
                    ),
                    Highlight::None,
                )
            }
        }
        ModeNeed::Object if *mode == Mode::EditMesh || is_other_edit_mode(mode) => (
            format!(
                "{} works in Object Mode. First press Tab to enter Object Mode, then: {}",
                intent.title, intent.steps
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
                    intent.title, intent.steps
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
