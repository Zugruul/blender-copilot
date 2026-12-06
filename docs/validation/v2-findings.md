# Findings for v2 (from the Windows newbie demo)

Source: the newbie jewel demo in [windows-validation.md](windows-validation.md#newbie-demo), video [newbie-jewel-demo.mp4](newbie-jewel-demo.mp4). XAI_API_KEY was not set, so these findings show the router alone. Timestamps are video times (mm:ss, ±2 s).

Summary: 18 questions. The router answered 5. The other 13 got the no-key message. 11 steps were off-copilot.

## F1. The router needs the phrase words next to each other

- Evidence: Q12 "how do I make the top smaller?" (06:27) and Q5 "how do I make the middle ring bigger?" (02:38) went to the LLM. The router has the phrases "make smaller" and "make bigger", but "the top" and "the middle ring" sit between the words.
- Suggested fix: match the words of a phrase in order with gaps (for example up to 3 words between), or match on a set of key words. Add a test corpus of beginner questions with filler words.

## F2. No beginner words for the intents that exist

- Evidence:
  - Q1 "how do I change the shape of the cube?" (00:24): the answer is Edit Mode (Tab).
  - Q3 "how do I cut a ring around the middle?" (01:27): the answer is Loop Cut (Ctrl+R). The learner found the tool name in a toolbar tooltip (01:46), then Q4 "how do I make a loop cut?" (01:56) worked.
  - Q8 "how do I make it pointy at the bottom?" (04:21): the answer is Merge At Center (M). Q9 with the word "merge" (04:37) worked.
- Suggested fix: add beginner synonyms to each intent ("change the shape", "cut a ring", "pointy", "one point", "bigger", "smaller", "flat"). Keep a list of real beginner questions as router tests.

## F3. Intents that a beginner needs are missing

| Question | Time | What the learner did off-copilot | Suggested intent and highlight |
|---|---|---|---|
| Q2 "how do I look at it from the front?" | 00:51 | View > Viewpoint > Front | Front view: Numpad 1, or click the navigation gizmo; editor highlight on the 3D Viewport |
| Q7 "how do I pick only the bottom corners?" | 03:24 | X-ray button, then drag a box | Select part: click, Shift+click, box drag, Alt+Z for X-ray |
| Q11 "how do I select the top?" | 06:09 | Drag a box | Same intent as Q7 |
| Q14 "how do I make the faces look flat?" | 07:20 | Object > Shade Flat | Shade flat, next to the shade_smooth intent |
| Q15 "how do I give it a color?" | 07:48 | Material tab > Base Color | Material color: properties_tab highlight on MATERIAL |
| Q16 "how do I take a picture of my gem?" | 08:41 | Output tab resolution, Render > Render Image | Render image: F12; properties_tab highlight on OUTPUT for the size |
| Q17 "how do I save the picture?" | 10:40 | F11, Image > Save As | Save render: Image > Save As (Shift+Alt+S) in the render window |
| Q18 "how do I save my work?" | 12:21 | File > Save (Ctrl+S) | Save file: Ctrl+S |

## F4. With no key, a missed question gets no help at all

- Evidence: 13 of 18 answers were the same text: "Set XAI_API_KEY to enable open questions. Shortcut answers still work." (for example 00:24, 06:27, 12:21).
- Suggested fix: when the router finds no intent and there is no key, show the 1 to 3 nearest intents by word overlap ("Did you mean: Scale (S)?"). Also tell how to set the key on Windows (`setx XAI_API_KEY ...`, then restart Blender).

## F5. Answers say "select" but not how to select

- Evidence: the Merge answer (Q9, 04:37) says "Select the vertices"; the Extrude and Bevel answers say "Select faces or edges". Selection was the step the learner could not get from the copilot (Q7, Q11).
- Suggested fix: link a selection hint to each Edit Mode answer, or add a select intent (F3) and name it in those answers.

## F6. The highlight is gone before the learner finishes the step

- Evidence: the Merge ring and the **M** label were gone when the Merge menu was open (04:53). The highlight stays 8 s (`CLEAR_AFTER_S`).
- Suggested fix: keep the highlight until the next operator runs or the next question, with a longer time limit.

## F7. Answers repeat the key

- Evidence: "Extrude: press E. Select faces or edges, press E, …", "Scale: press S. Press S, …" (03:10). The repeat uses panel space in a narrow sidebar.
- Suggested fix: give the key once, in the steps.

## F8. Move and Scale give no hint for the axis or the number

- Evidence: Q10 "how do I move the point down?" (05:17): the answer names G and "Press X, Y or Z", but not which axis is "down" (Z) or that a typed number gives an exact distance. The learner needed Z and -0.6.
- Suggested fix: when the question names a direction (up, down, left, right), name the axis key in the answer.
