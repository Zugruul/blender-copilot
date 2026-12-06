# Findings for v3 (from the Windows newbie demo v2)

Source: the "Newbie demo v2" section in [windows-validation.md](windows-validation.md#newbie-demo-v2), video [newbie-jewel-demo-v2.mp4](newbie-jewel-demo-v2.mp4). Backend: Claude Code subscription (`claude -p`, haiku), no API key. Voice in (Listen with the Listen input file) and voice out (SAPI). Timestamps are video times (mm:ss, ±2 s).

Summary: 16 questions. The router answered 15, the LLM 1. No no-key message. No off-copilot step. 4 steps were followed only in part, because the answer was wrong or incomplete.

## V1. The session showed "Dead" before the first ask

- Evidence: before the recording, `bpy.ops.copilot.use_session(provider="anthropic", access="cli", model="haiku")` ran from `blender --python` 3 s after start; then File > New > General was loaded. The panel then showed "Claude Code · haiku" with "Dead · 0 turns". **Check Claude Code** passed (first token 2.14 s), and the first ask worked: the line went to "Ready · 1 turns" (TTFT 6.05 s). The cause was not checked: the pre-warmed process may have stopped at the file load, or at warm.
- Suggested fix: find why the warmed session is Dead (core log of the session process). A Dead session that restarts on the next ask should say "Starts on the next question", not "Dead".

## V2. LLM answers show raw Markdown in the panel

- Evidence: Q7b (05:05): "Press **Alt+A** to deselect …", "the **1** key". The test answer before the recording had "**vertex**", "**3D Viewport**". TTS drops the marks (whisper of the audio track: "Press Alt + A …").
- Suggested fix: strip `**`, `__` and backticks before the panel shows the text (or tell the model "plain text, no Markdown" in the system prompt), with a unit test for each mark.

## V3. "make the middle ring bigger" says "move the mouse inward"

- Evidence: Q5 (02:45): "Scale: In Edit Mode (Tab), select the middle ring face, press S, move the mouse inward, click to confirm." Inward makes the selection smaller. The learner saw it shrink and moved outward (03:42–03:52). Q12 "make the top smaller" (09:26) gets the same text, which is right there. Also "ring face": a loop cut selects an edge ring, not a face.
- Suggested fix: the scale answer takes the direction from the question words: "bigger", "wider", "larger" → "move the mouse away from the selection"; "smaller", "thinner" → "toward it". "ring" → "the ring" (not "ring face"). Router tests for both directions.

## V4. The select-part answers toggle X-ray blindly and keep the old selection

- Evidence:
  - Q7 (04:10): "Press Alt+Z (X-ray) …, press B and drag a box around the bottom corners." B adds to the selection, so the middle ring from the loop cut stayed selected (04:39). The learner had to ask again (Q7b).
  - Q11 (08:39): the same answer. X-ray was still on from Q7, so Alt+Z would turn it off. The learner skipped it.
  - Q7b (05:05, LLM): "Press Alt+Z to turn on X-ray" while it was on. The context has no X-ray state, so the LLM cannot know.
- Suggested fix: add `xray` (on/off) to the snapshot and the LLM context; the router says "Alt+Z (X-ray) if it is off". The answer starts with "Alt+A to select nothing" when something is selected, or uses the Select Box tool drag (it replaces the selection) instead of B.

## V5. The Move answer after "Make a point" does not say to select the point

- Evidence: the Make a point guide ends in face select mode (06:50). In face mode the merged vertex is not selected. Q10 (07:14): "Press G, then Z, move the mouse down or type -1 …". G did nothing, and Z opened the shading pie menu (07:55). The learner used the Q7b answer ("1" for vertex mode, click) to select the point (08:16).
- Suggested fix: the make_point guide ends with "Press 1 for vertex select: the point stays selected" (a `select_mode` check), or the Move answer says "Select it first (in vertex mode, 1, click it)" when `selected_verts` is 0.

## V6. Long answers push Send and Listen out of the visible panel

- Evidence: Q8 (06:03, [screenshot](demo-v2/d08.png)): with the Q7b answer (11 lines) and the guide box, the input row (Send, Listen) went below the bottom of the sidebar. The panel always shows the last 6 messages, whatever their length.
- Suggested fix: keep the input row first (at the top), or show fewer messages when they are long (a line budget instead of 6 messages), or fold older answers to one line.

## V7. Subscription answers show a dollar cost

- Evidence: Q7b: "LLM haiku · 9.65 s · $0.0012 · 1899 in / 1973 out". The session line says "$0.0000". A Pro or Max subscription has no charge per answer.
- Suggested fix: for a CLI (subscription) answer, show tokens and time but no dollar value, or "$0 (subscription)".

## V8. Voice answers from the LLM come late and are long

- Evidence: router answers were first heard 1.4–2.1 s after the Listen click. The LLM answer of Q7b was first heard 9.4 s after Listen: TTFT 7.85 s on a warm session (1,899 input tokens), plus the first full sentence. Its speech was about 45 s (6 numbered steps and an alternative; whisper transcript of the audio). The "Say OK." check had a first token in 2.14 s.
- Suggested fix: when Speak answers is on, ask the model for a short spoken form (at most 2–3 steps, then "say next for more"), and speak a short "Let me check" when no token came after 2 s. Measure where the 7.85 s goes (prompt size, `claude -p` start, first token) with `copilot-cli perf --backends claude`.
