//! Multi-step guides: "Step 2 of 3" with Back, Next and Stop.
//!
//! A guide is an ordered list of steps; each step has a text, a highlight and
//! an optional `done_when` [`Check`]. State checks are true when the step's
//! goal holds; the action check [`Check::OperatorRanSince`] needs the user to
//! act after the step began.
//!
//! - At start, and after a step is done, the guide moves over following
//!   steps whose state check already holds (their goal holds). It never
//!   moves over a step with an action check or with no check.
//! - Back and Next store a fingerprint of the snapshot. The step reached
//!   that way advances only after a snapshot with another fingerprint, so
//!   Back to a step whose check still holds stays there.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::context::ContextSnapshot;
use crate::highlight::Highlight;
use crate::protocol::{GuideInfo, GuideStepInfo};
use crate::router::normalize_operator;

/// The most steps of a guide.
pub const MAX_STEPS: usize = 8;

/// The closed set of step checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Check {
    /// `context.mode` is this mode.
    Mode(String),
    /// `context.select_mode` is this set.
    SelectMode(Vec<String>),
    /// The selected face count is in `min..=max`.
    SelectedFaces {
        /// The least count.
        min: u32,
        /// The most count; no limit when `None`.
        #[serde(default)]
        max: Option<u32>,
    },
    /// The selected vertex count is in `min..=max`.
    SelectedVerts {
        /// The least count.
        min: u32,
        /// The most count; no limit when `None`.
        #[serde(default)]
        max: Option<u32>,
    },
    /// An operator of the set ran after the step began: `op_seq` went up and
    /// the newest recent operator is in the set.
    OperatorRanSince(Vec<String>),
    /// The Properties editor shows this tab.
    PropertiesTab(String),
    /// At least `min` material slots hold a material.
    Materials {
        /// The least count.
        min: u32,
    },
    /// Every check holds (state checks only, one level deep).
    All(Vec<Check>),
}

fn in_range(count: u32, min: u32, max: Option<u32>) -> bool {
    count >= min && max.is_none_or(|max| count <= max)
}

impl Check {
    /// `true` for a check that reads only the current state.
    pub fn is_state(&self) -> bool {
        match self {
            Check::OperatorRanSince(_) => false,
            Check::All(checks) => checks.iter().all(Check::is_state),
            _ => true,
        }
    }

    /// `true` when the check is in the allowed form: `All` holds only state
    /// checks and no other `All`.
    pub fn is_valid(&self) -> bool {
        match self {
            Check::All(checks) => {
                !checks.is_empty()
                    && checks
                        .iter()
                        .all(|c| !matches!(c, Check::All(_)) && c.is_state())
            }
            _ => true,
        }
    }

    /// `true` when the check holds for `context`. `step_start_op_seq` is the
    /// `op_seq` when the step began.
    pub fn holds(&self, context: &ContextSnapshot, step_start_op_seq: u64) -> bool {
        match self {
            Check::Mode(mode) => String::from(context.mode.clone()) == *mode,
            Check::SelectMode(modes) => {
                let mut want: Vec<&str> = modes.iter().map(String::as_str).collect();
                let mut have: Vec<&str> = context.select_mode.iter().map(String::as_str).collect();
                want.sort_unstable();
                have.sort_unstable();
                want == have
            }
            Check::SelectedFaces { min, max } => context
                .edit_counts
                .is_some_and(|c| in_range(c.faces, *min, *max)),
            Check::SelectedVerts { min, max } => context
                .edit_counts
                .is_some_and(|c| in_range(c.verts, *min, *max)),
            Check::OperatorRanSince(ids) => {
                context.op_seq > step_start_op_seq
                    && context.recent_operators.last().is_some_and(|op| {
                        let newest = normalize_operator(&op.id);
                        ids.iter().any(|id| normalize_operator(id) == newest)
                    })
            }
            Check::PropertiesTab(tab) => context.properties_tab.as_deref() == Some(tab.as_str()),
            Check::Materials { min } => context
                .selection
                .as_ref()
                .is_some_and(|s| s.materials >= *min),
            Check::All(checks) => checks.iter().all(|c| c.holds(context, step_start_op_seq)),
        }
    }
}

/// One guide step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The step text.
    pub text: String,
    /// What the addon highlights for this step.
    pub highlight: Highlight,
    /// When the step is done by itself; `None`: only Next moves on.
    pub done_when: Option<Check>,
}

/// A guide: a title and 1 to [`MAX_STEPS`] steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guide {
    /// The title.
    pub title: String,
    /// The steps, in order.
    pub steps: Vec<Step>,
}

fn key(keys: &[&str]) -> Highlight {
    Highlight::Key {
        keys: keys.iter().map(|k| k.to_string()).collect(),
    }
}

/// The router recipe of an intent, if it has one.
pub fn recipe(intent_id: &str) -> Option<Guide> {
    let step = |text: &str, highlight: Highlight, done_when: Option<Check>| Step {
        text: text.to_string(),
        highlight,
        done_when,
    };
    match intent_id {
        "make_point" => Some(Guide {
            title: "Make a point".to_string(),
            steps: vec![
                step(
                    "Hover the viewport and press Tab for Edit Mode.",
                    key(&["Tab"]),
                    Some(Check::Mode("EDIT_MESH".to_string())),
                ),
                step(
                    "Press Alt+A to select nothing, press 3 for face select, then click the \
                     face that becomes the point (the top face for a pointy top).",
                    key(&["3"]),
                    Some(Check::All(vec![
                        Check::SelectedFaces {
                            min: 1,
                            max: Some(1),
                        },
                        Check::SelectMode(vec!["FACE".to_string()]),
                    ])),
                ),
                step(
                    "Press M and pick At Center: the face becomes one point.",
                    Highlight::ViewportPoint {
                        keys: vec!["M".to_string()],
                    },
                    Some(Check::OperatorRanSince(vec![
                        "MESH_OT_merge".to_string(),
                        "TRANSFORM_OT_resize".to_string(),
                    ])),
                ),
            ],
        }),
        "add_material" => Some(Guide {
            title: "Give it a color".to_string(),
            steps: vec![
                step(
                    "In the Properties editor, open the Material tab (red sphere).",
                    Highlight::PropertiesTab {
                        tab: "MATERIAL".to_string(),
                    },
                    Some(Check::PropertiesTab("MATERIAL".to_string())),
                ),
                step(
                    "If no material is listed, click New.",
                    Highlight::PropertiesTab {
                        tab: "MATERIAL".to_string(),
                    },
                    Some(Check::Materials { min: 1 }),
                ),
                step(
                    "Click the Base Color field and pick a color.",
                    Highlight::PropertiesTab {
                        tab: "MATERIAL".to_string(),
                    },
                    None,
                ),
            ],
        }),
        _ => None,
    }
}

/// Builds a guide from the LLM's `steps` list, or `None` when any step is
/// not valid. Highlights that are not valid become [`Highlight::None`]. A
/// check on step 1 that already holds at the ask is removed, so a wrong
/// check cannot skip the whole guide.
pub fn from_llm(title: &str, steps: &[Value], context: &ContextSnapshot) -> Option<Guide> {
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return None;
    }
    let mut parsed = Vec::with_capacity(steps.len());
    for value in steps {
        let text = value.get("text")?.as_str()?.trim();
        if text.is_empty() {
            return None;
        }
        let highlight = value
            .get("highlight")
            .map(Highlight::from_value)
            .unwrap_or_default();
        let done_when = match value.get("done_when") {
            None | Some(Value::Null) => None,
            Some(check) => {
                let check: Check = serde_json::from_value(check.clone()).ok()?;
                if !check.is_valid() {
                    return None;
                }
                Some(check)
            }
        };
        parsed.push(Step {
            text: text.to_string(),
            highlight,
            done_when,
        });
    }
    if let Some(first) = parsed.first_mut() {
        if first
            .done_when
            .as_ref()
            .is_some_and(|c| c.holds(context, context.op_seq))
        {
            first.done_when = None;
        }
    }
    Some(Guide {
        title: title.chars().take(64).collect(),
        steps: parsed,
    })
}

/// The snapshot fields the checks read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Fingerprint {
    mode: String,
    select_mode: Vec<String>,
    edit_counts: Option<(u32, u32, u32)>,
    properties_tab: Option<String>,
    materials: Option<u32>,
    op_seq: u64,
}

impl Fingerprint {
    fn of(context: &ContextSnapshot) -> Self {
        Fingerprint {
            mode: String::from(context.mode.clone()),
            select_mode: context.select_mode.clone(),
            edit_counts: context.edit_counts.map(|c| (c.verts, c.edges, c.faces)),
            properties_tab: context.properties_tab.clone(),
            materials: context.selection.as_ref().map(|s| s.materials),
            op_seq: context.op_seq,
        }
    }
}

/// The guide of a session, with its current step.
#[derive(Debug, Clone)]
pub struct ActiveGuide {
    id: String,
    guide: Guide,
    /// The current step, counted from 0; `steps.len()` when done.
    current: usize,
    step_start_op_seq: u64,
    /// Set by Back and Next: no auto-advance until the fingerprint changes.
    goto_fingerprint: Option<Fingerprint>,
}

impl ActiveGuide {
    /// Starts `guide`, moving over leading steps whose state check holds.
    pub fn start(id: String, guide: Guide, context: &ContextSnapshot) -> Self {
        let mut active = ActiveGuide {
            id,
            guide,
            current: 0,
            step_start_op_seq: context.op_seq,
            goto_fingerprint: None,
        };
        active.skip_done_state_steps(context);
        active
    }

    /// Moves over steps whose state check holds; never past the last step.
    fn skip_done_state_steps(&mut self, context: &ContextSnapshot) {
        while self.current + 1 < self.guide.steps.len() {
            let holds = self.guide.steps[self.current]
                .done_when
                .as_ref()
                .is_some_and(|c| c.is_state() && c.holds(context, self.step_start_op_seq));
            if !holds {
                break;
            }
            self.current += 1;
        }
    }

    /// The guide id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The current step, counted from 1 (the number of steps when done).
    pub fn step(&self) -> u32 {
        let step = (self.current + 1).min(self.guide.steps.len());
        u32::try_from(step).unwrap_or(u32::MAX)
    }

    /// The number of steps.
    pub fn total(&self) -> u32 {
        u32::try_from(self.guide.steps.len()).unwrap_or(u32::MAX)
    }

    /// `true` when the last step is done.
    pub fn is_done(&self) -> bool {
        self.current >= self.guide.steps.len()
    }

    /// The guide.
    pub fn guide(&self) -> &Guide {
        &self.guide
    }

    /// Checks the current step against a fresh snapshot. Returns `true` when
    /// the guide is done.
    pub fn progress(&mut self, context: &ContextSnapshot) -> bool {
        if self.is_done() {
            return true;
        }
        if let Some(fingerprint) = &self.goto_fingerprint {
            if *fingerprint == Fingerprint::of(context) {
                return false;
            }
            self.goto_fingerprint = None;
        }
        let done = self.guide.steps[self.current]
            .done_when
            .as_ref()
            .is_some_and(|c| c.holds(context, self.step_start_op_seq));
        if done {
            self.current += 1;
            self.step_start_op_seq = context.op_seq;
            if self.current < self.guide.steps.len() {
                self.skip_done_state_steps(context);
            }
        }
        self.is_done()
    }

    /// Back or Next: goes to `step` (counted from 1, clamped to the steps).
    pub fn goto(&mut self, step: u32, context: &ContextSnapshot) {
        let last = self.guide.steps.len().saturating_sub(1);
        let index = usize::try_from(step.saturating_sub(1)).unwrap_or(last);
        self.current = index.min(last);
        self.step_start_op_seq = context.op_seq;
        self.goto_fingerprint = Some(Fingerprint::of(context));
    }

    /// The guide as the answer line carries it.
    pub fn info(&self) -> GuideInfo {
        GuideInfo {
            id: self.id.clone(),
            title: self.guide.title.clone(),
            step: self.step(),
            total: self.total(),
            steps: self
                .guide
                .steps
                .iter()
                .map(|s| GuideStepInfo {
                    text: s.text.clone(),
                    highlight: s.highlight.clone(),
                })
                .collect(),
        }
    }

    /// The guide as one memory turn's answer: title and step texts.
    pub fn memory_text(&self) -> String {
        let mut text = self.guide.title.clone();
        for (i, s) in self.guide.steps.iter().enumerate() {
            text.push_str(&format!("\n{}. {}", i + 1, s.text));
        }
        text
    }
}
