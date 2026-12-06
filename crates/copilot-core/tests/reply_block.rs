//! The JSON block of an LLM answer is for the addon: it is never shown. It is
//! found and parsed tolerantly (a fence or none, a missing closing fence, the
//! nested `steps` shape, trailing text); a block that does not parse is hidden
//! too.

use copilot_core::context::ContextSnapshot;
use copilot_core::guide::from_llm;
use copilot_core::highlight::Highlight;
use copilot_core::llm::{split_reply, system_prompt};

/// The text part of the answer in the user's screenshot (2026-12-06).
const FACE_TEXT: &str = "1. Hover your mouse over the **3D Viewport**, the big editor showing \
your Cube.\n2. Press **3** on the main keyboard (not the numpad) to switch to **Face select \
mode**. You can also click the face-shaped icon in the viewport's **header** at the top.\n3. \
Click any side of the cube. That face turns orange.\n4. To select more faces, hold **Shift** \
and click them. To clear your selection, press **Alt+A**.";

/// Its JSON block: a "steps" object nested in "steps", no top-level highlight.
const FACE_JSON: &str = r#"{"steps": {"highlight": {"kind":"region","area_type":"VIEW_3D","region_type":"HEADER","keys":["3"]}, "steps": [{"text": "Hover over the 3D Viewport and press 3 to switch to Face select mode.", "highlight": {"kind":"region","area_type":"VIEW_3D","region_type":"HEADER","keys":["3"]}, "done_when": {"select_mode":["FACE"]}}, {"text": "Click one side of the cube to select a face.", "highlight": {"kind":"viewport_point","keys":[]}, "done_when": {"selected_faces":{"min":1,"max":1}}}]}}"#;

fn header_3() -> Highlight {
    Highlight::Region {
        area_type: "VIEW_3D".into(),
        region_type: "HEADER".into(),
        keys: vec!["3".into()],
    }
}

fn assert_face_steps(steps: Option<Vec<serde_json::Value>>) {
    let steps = steps.expect("steps");
    assert_eq!(steps.len(), 2, "{steps:?}");
    let guide = from_llm(
        "how do I select a face?",
        &steps,
        &ContextSnapshot::default(),
    )
    .expect("a guide");
    assert_eq!(guide.steps.len(), 2);
    assert!(guide.steps[1].text.starts_with("Click one side"));
}

#[test]
fn the_screenshot_answer_hides_its_json_and_keeps_the_guide() {
    let answer = format!("{FACE_TEXT}\n\n```json\n{FACE_JSON}\n```");
    let (text, highlight, steps) = split_reply(&answer);
    assert_eq!(text, FACE_TEXT);
    assert_eq!(highlight, header_3());
    assert_face_steps(steps);
}

#[test]
fn a_pretty_printed_block_is_found_too() {
    let pretty = serde_json::to_string_pretty(
        &serde_json::from_str::<serde_json::Value>(FACE_JSON).unwrap(),
    )
    .unwrap();
    let (text, highlight, steps) = split_reply(&format!("{FACE_TEXT}\n```json\n{pretty}\n```\n"));
    assert_eq!(text, FACE_TEXT);
    assert_eq!(highlight, header_3());
    assert_face_steps(steps);
}

#[test]
fn a_missing_closing_fence_still_hides_the_block() {
    let (text, _, steps) = split_reply(&format!("{FACE_TEXT}\n```json\n{FACE_JSON}"));
    assert_eq!(text, FACE_TEXT);
    assert_face_steps(steps);
}

#[test]
fn a_block_without_a_fence_over_several_lines_is_found() {
    let pretty = serde_json::to_string_pretty(
        &serde_json::from_str::<serde_json::Value>(FACE_JSON).unwrap(),
    )
    .unwrap();
    let (text, _, steps) = split_reply(&format!("{FACE_TEXT}\n{pretty}"));
    assert_eq!(text, FACE_TEXT);
    assert_face_steps(steps);
}

#[test]
fn text_after_the_block_stays() {
    let (text, _, steps) = split_reply(&format!(
        "{FACE_TEXT}\n```json\n{FACE_JSON}\n```\nHave fun!"
    ));
    assert_eq!(text, format!("{FACE_TEXT}\nHave fun!"));
    assert_face_steps(steps);
    let (text, _, steps) = split_reply(&format!("{FACE_TEXT}\n{FACE_JSON} Have fun!"));
    assert_eq!(text, format!("{FACE_TEXT}\nHave fun!"));
    assert_face_steps(steps);
}

#[test]
fn a_block_that_does_not_parse_is_hidden_and_the_text_stays() {
    let broken = r#"{"steps": [{"text": "Click one side", "highlight": {"kind":"viewport_point"}, "done_when": {"selected_faces":{"min":1"#;
    for answer in [
        format!("{FACE_TEXT}\n```json\n{broken}\n```"),
        format!("{FACE_TEXT}\n```json\n{broken}"),
        format!("{FACE_TEXT}\n{broken}"),
    ] {
        let (text, highlight, steps) = split_reply(&answer);
        assert_eq!(text, FACE_TEXT, "{answer}");
        assert_eq!(highlight, Highlight::None);
        assert!(steps.is_none());
    }
}

#[test]
fn a_flat_block_with_highlight_and_steps_still_works() {
    let flat = r#"{"highlight": {"kind":"key","keys":["Tab"]}, "steps": [{"text": "Press Tab."}, {"text": "Press 3."}]}"#;
    let (text, highlight, steps) = split_reply(&format!("Do this.\n{flat}"));
    assert_eq!(text, "Do this.");
    assert_eq!(
        highlight,
        Highlight::Key {
            keys: vec!["Tab".into()]
        }
    );
    assert_eq!(steps.unwrap().len(), 2);
}

#[test]
fn a_code_block_not_for_the_addon_stays() {
    let answer = "Type this in the Python console:\n```\nprint(1)\n```";
    let (text, highlight, steps) = split_reply(answer);
    assert_eq!(text, answer);
    assert_eq!(highlight, Highlight::None);
    assert!(steps.is_none());
}

#[test]
fn a_line_that_starts_with_a_json_value_is_not_the_block() {
    // Review finding 2: "[1]" parses as JSON but holds no addon key.
    let answer = "Do this:\n[1] Select the cube.\n2. Press Tab.\n{\"highlight\": {\"kind\":\"key\",\"keys\":[\"Tab\"]}}";
    let (text, highlight, steps) = split_reply(answer);
    assert_eq!(text, "Do this:\n[1] Select the cube.\n2. Press Tab.");
    assert_eq!(
        highlight,
        Highlight::Key {
            keys: vec!["Tab".into()]
        }
    );
    assert!(steps.is_none());
}

#[test]
fn a_fenced_json_value_without_an_addon_key_stays() {
    // The same class in the fence path: the word "steps" in a value that is
    // not an addon block (a number list) does not make it one.
    let answer = "The counts:\n```\n[1, 2, 3]\n```\nThe \"steps\" are above.\n{\"highlight\": {\"kind\":\"key\",\"keys\":[\"E\"]}}";
    let (text, highlight, _) = split_reply(answer);
    assert_eq!(
        text,
        "The counts:\n```\n[1, 2, 3]\n```\nThe \"steps\" are above."
    );
    assert_eq!(
        highlight,
        Highlight::Key {
            keys: vec!["E".into()]
        }
    );
}

#[test]
fn the_system_prompt_asks_for_short_plain_numbered_steps() {
    let prompt = system_prompt();
    for want in [
        "numbered steps",
        "one action",
        "12 words",
        "plain text",
        "no Markdown",
    ] {
        assert!(prompt.contains(want), "missing {want:?}: {prompt}");
    }
    assert!(prompt.contains("no code fence"), "{prompt}");
}
