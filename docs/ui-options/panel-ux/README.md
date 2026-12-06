# panel-ux: 10 options for the Copilot N-panel (round 1)

The page with all 10 options as tabs: [../panel-ux.html](../panel-ux.html) (hub card `panel-ux-r1`).

**Decision (2026-12-06): Option 06, Icon toolbar.** The user's notes: buttons take less space than today; each button shows a tooltip on hover; keep all the information of today, but in little space; the least cognitive load on the instructions; text to speech can be turned off.

**Round 2 decision (2026-12-06): Option B, closed sub-panels** ([../panel-ux-r2.html](../panel-ux-r2.html), hub card `panel-ux-r2`). Older messages go to a **History (n)** sub-panel, and the session drop-down, + New session, Clear, the session line, Memory and the totals go to a **Details** sub-panel with the short status in its header. Both start closed. Each answer keeps one short meta line, and the gear opens Settings directly.

Each image shows the same beginner moment: demo v2 Q8 ([d08.png](../../validation/demo-v2/d08.png)). The guide "Make a point" is at step 2 of 3, the newest answer is open, and the 11-line LLM answer comes before it.

Scale: 1 image px = 1 screen px at 150 % UI scale. The sidebar is 330 px wide (220 px default width × 1.5) and 1060 px high (the sidebar of the demo v2 window, 2432 × 1368). Rows are 30 px (20 px × 1.5).

Counts at the d08 state, measured in headless Chrome from the page (`?measure=1`):

- Chrome rows: rows that are not answer, question or guide-step text (headers, button rows, input row, status and meta lines, folded one-line rows).
- Controls: buttons, fields and check boxes shown, the panel header toggle included.
- Input in view: the input row ends above the 1060 px sidebar bottom.

Today ([current-d08.png](current-d08.png)): 12 chrome rows, 15 controls, 1498 px of content. The input row is at 1398 px, so it is not in view (finding V6). The real panel wraps at 24 characters at this width, so it is taller still.

| # | Option | Image | Pros | Cons | Chrome rows | Controls | Content | Input in view |
|---|---|---|---|---|---|---|---|---|
| 01 | Ask bar on top | [option-01.png](option-01.png) | The input is always reachable; older answers fold to one line; one gear popover | The newest answer moves down while a guide runs; the input is above the answer, not below it as in chat apps | 7 | 10 | 498 px | yes |
| 02 | One answer card | [option-02.png](option-02.png) | Shortest panel that still shows the full answer; no chat log | The previous answer needs a click on History | 6 | 9 | 470 px | yes |
| 03 | Blender sub-panels | [option-03.png](option-03.png) | Native look: collapsible, reorderable, Ctrl+click; History and Session closed by default | 5 headers use 5 rows; more chrome than a flat layout | 7 | 12 | 467 px | yes |
| 04 | Guide takes over | [option-04.png](option-04.png) | One primary action per state; the big Next button is the right target | Two layouts to learn; an answer outside a guide still needs a line budget | 7 | 8 | 369 px | yes |
| 05 | Line budget chat | [option-05.png](option-05.png) | Smallest change from today; the conversation stays in order | One-line cut text is harder to scan; still many rows | 7 | 12 | 514 px | yes |
| 06 | Icon toolbar | [option-06.png](option-06.png) | Densest; every action is one click away | A beginner must hover to learn 6 icons | 4 | 12 | 375 px | yes |
| 07 | Steps checklist | [option-07.png](option-07.png) | The learner sees where they are; done steps shrink | LLM answers need a numbered format to split into steps | 5 | 9 | 311 px | yes |
| 08 | Ask bar + viewport card | [option-08.png](option-08.png) | Smallest sidebar; the eyes stay on the model | Most new drawing work; overlay text can cover the model | 5 | 6 | 217 px | yes |
| 09 | Tabs: Ask, Guide, History | [option-09.png](option-09.png) | Each view is short and has one job | A new answer in another tab can go unseen | 5 | 10 | 286 px | yes |
| 10 | Simple view with Details switch | [option-10.png](option-10.png) | Least to relearn; details come back with one tick | Long answers still push the input down (V6 not fixed by itself) | 6 | 10 | 1088 px | yes, at 1046 px of 1060 |

All 10 options also apply these fixes: plain text with no `**`, `__` or backtick marks (V2); no dollar value on a subscription answer (V7); "Starts on the next question" instead of "Dead" (V1).

`build_page.py` builds the page from the ui-options template: `python3 build_page.py <template> ../panel-ux.html measure.json`. `measure.json` holds the counts above.
