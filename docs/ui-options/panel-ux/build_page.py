"""Builds docs/ui-options/panel-ux.html: 10 Copilot N-panel options at the d08 state.

Usage: python3 build_page.py <template> <out.html> [measure.json]
Every mockup is drawn at 150 % UI scale: 1 CSS px = 1 device px, a sidebar
region of 330 x 1060 px (220 px default width x 1.5; 1060 px is the sidebar
height in the demo v2 window, 2432 x 1368). Rows are 30 px (20 px x 1.5).
"""

import html
import json
import sys

E = html.escape

# ---- the d08 moment (plain text: no Markdown marks, no dollar values) ----
GUIDE_TITLE = "Make a point"
GUIDE_TEXT = ("Press Alt+A to select nothing, press 3 for face select, then click the "
              "face that becomes the point.")
Q7 = "How do I pick only the bottom corners?"
A7 = ("Select part of the mesh: Press Alt+Z (X-ray) so the hidden back side is picked too, "
      "press B and drag a box around the bottom corners. Or click one and Shift+click to "
      "add more.")
Q7B = "The middle ring is still selected too. How do I select only the bottom corners?"
A7B = [
    "1. Hover the 3D Viewport and press Alt+A to deselect the middle ring.",
    "2. Press Alt+Z to turn on X-ray, so the back corners can be selected too.",
    "3. Make sure you're in vertex select mode (the 1 key on the keyboard, not the numpad).",
    "4. Press B to start box select, then drag a box around the four bottom corners and "
    "release.",
    "5. Check that exactly four corners are highlighted. If the ring is still selected, "
    "press Alt+A and try again.",
    "6. Turn X-ray off with Alt+Z when you're done.",
    "Alternative: click one bottom corner, then hold Shift and click the other three.",
]
Q8 = "How do I make it pointy at the bottom?"
A8 = ("Make a point: Press Tab for Edit Mode. Press Alt+A, then 3 for face select, click the "
      "bottom face. Press M and pick At Center: the face becomes one point.")

# ---- Blender widgets ----

def btn(text, tid, icon="", primary=False, title=None, cls="", grow=False, aria=None):
    c = "bl-btn" + (" primary" if primary else "") + (" grow" if grow else "") + \
        (" icon-only" if not text else "") + (" " + cls if cls else "")
    ico = '<span class="ico" aria-hidden="true">{}</span>'.format(icon) if icon else ""
    t = ' title="{}"'.format(E(title)) if title else ""
    a = ' aria-label="{}"'.format(E(aria or title)) if (not text and (aria or title)) else ""
    return '<button type="button" class="{}" data-testid="{}"{}{}>{}{}</button>'.format(
        c, tid, t, a, ico, E(text))


def field(tid, label="Question", ph="Ask a question"):
    return ('<input class="bl-field" type="text" data-testid="{}" aria-label="{}" '
            'placeholder="{}" data-input="1">'.format(tid, E(label), E(ph)))


def row(*items, chrome=True, cls=""):
    return '<div class="bl-row{}"{}>{}</div>'.format(
        " " + cls if cls else "", ' data-chrome="1"' if chrome else "", "".join(items))


def text(t, cls=""):
    return '<p class="bl-text{}">{}</p>'.format(" " + cls if cls else "", E(t))


def lines(ls, cls=""):
    return "".join(text(x, cls) for x in ls)


def meta(t):
    return '<p class="bl-meta" data-chrome="1">{}</p>'.format(E(t))


def box(inner, cls=""):
    return '<div class="bl-box{}">{}</div>'.format(" " + cls if cls else "", inner)


def msg(role, body, extra=""):
    ico = {"you": "☺", "copilot": "✱"}[role]
    return box('<div class="msg"><span class="ico" aria-hidden="true">{}</span>'
               '<div class="msg-body">{}</div></div>{}'.format(ico, body, extra), "m-" + role)


def fold(t, tid, open_=False):
    return ('<button type="button" class="bl-fold" data-testid="{}" aria-expanded="{}" '
            'data-chrome="1"><span class="ico" aria-hidden="true">{}</span>'
            '<span class="ell">{}</span></button>'.format(
                tid, "true" if open_ else "false", "▾" if open_ else "▸", E(t)))


def panel(title, body, tid, right="", sub=False, closed=False, hint=""):
    head = ('<div class="bl-ph{}" data-chrome="1">'
            '<button type="button" class="bl-ph-t" data-testid="{}" aria-expanded="{}">'
            '<span class="ico" aria-hidden="true">{}</span>{}{}</button>{}</div>').format(
                " sub" if sub else "", tid, "false" if closed else "true",
                "▸" if closed else "▾", E(title),
                '<span class="ph-hint">{}</span>'.format(E(hint)) if hint else "", right)
    return '<section class="bl-panel{}">{}{}</section>'.format(
        " sub" if sub else "", head, "" if closed else '<div class="bl-pb">{}</div>'.format(body))


def region(inner):
    return '<div class="bl-region" data-bg="#303030">{}</div>'.format(inner)


GEAR = "⚙"
REC = "●"
PLAY = "▶"
BACK = "◀"
X = "✕"
SPK = "♪"
PLUS = "+"
HELP = "?"


def guide_box(p, compact=False):
    head = "Step 2 of 3: " + GUIDE_TITLE
    if compact:
        return box(row('<span class="bl-strong grow">{}</span>'.format(E("2/3 " + GUIDE_TITLE)),
                       btn("", p + "-back", BACK, title="Back"),
                       btn("", p + "-next", PLAY, primary=True, title="Next step"),
                       btn("", p + "-stop", X, title="Stop guide"), cls="tight")
                   + text(GUIDE_TEXT), "guide")
    return box('<p class="bl-strong" data-chrome="1"><span class="ico" aria-hidden="true">'
               'ℹ</span>{}</p>'.format(E(head)) + text(GUIDE_TEXT)
               + row(btn("Back", p + "-back", BACK), btn("Next", p + "-next", PLAY, primary=True,
                                                         grow=True),
                     btn("", p + "-stop", X, title="Stop guide")), "guide")


# ---- the current panel (baseline, today's main) ----

def baseline():
    p = "b0"
    body = (row('<button type="button" class="bl-btn bl-dd grow" data-testid="b0-session">'
                'Claude Code · haiku<span class="ico r" aria-hidden="true">▾</span>'
                '</button>', btn("", "b0-new", PLUS, title="New session"),
                btn("Clear", "b0-clear", "␡"))
            + meta("Ready · 7 turns · 1,899 / 6,000 tokens · compact at 70 % "
                   "· TTFT last 7.85 s")
            + box('<p class="bl-strong" data-chrome="1"><span class="ico" aria-hidden="true">'
                  'ℹ</span>Step 2 of 3: Make a point</p>' + text(GUIDE_TEXT)
                  + row(btn("Back", "b0-back", BACK, grow=True),
                        btn("Next", "b0-next", PLAY, grow=True),
                        btn("Stop guide", "b0-stop", X, grow=True)), "guide")
            + msg("you", text(Q7))
            + msg("copilot", text(A7) + meta("router · 0.1 ms · $0"))
            + msg("you", text(Q7B))
            + msg("copilot", lines([x.replace("Alt+A", "**Alt+A**").replace("Alt+Z", "**Alt+Z**")
                                   .replace("B to", "**B** to") for x in A7B])
                  + meta("LLM haiku · 9.65 s · $0.0012 · 1899 in / 1973 out"))
            + msg("you", text(Q8))
            + msg("copilot", text(A8) + meta("router · 0.1 ms · $0"))
            + row(field("b0-q"), btn("Send", "b0-send", PLAY), btn("Listen", "b0-listen", REC),
                  btn("", "b0-speak", SPK, title="Speak answers"))
            + row(btn("", "b0-settings", GEAR, title="Settings"),
                  btn("New chat", "b0-newchat", "⎘", grow=True),
                  btn("Ask here", "b0-askhere", HELP, grow=True),
                  btn("", "b0-clearhl", X, title="Clear highlight"))
            + meta("Memory: 7 turns · 1899/6000 tokens")
            + meta("Session: Anthropic (Claude) 1 answer, $0.0000, 7892 ms each"))
    return region(panel("Copilot", body, p + "-panel"))


# ---- the 10 options ----

def o01():
    p = "o1"
    right = ('<span class="ph-status">Ready</span>'
             + btn("", p + "-more", GEAR, title="Settings, session and provider (popover)"))
    body = (row(field(p + "-q"), btn("", p + "-send", PLAY, title="Send"),
                btn("", p + "-listen", REC, title="Listen: ask by voice"))
            + guide_box(p)
            + box('<p class="bl-you" data-chrome="1">You: {}</p>'.format(E(Q8)) + text(A8),
                  "latest")
            + fold("The middle ring is still selected too…", p + "-h1")
            + fold(Q7, p + "-h2"))
    return region(panel("Copilot", body, p + "-panel", right))


def o02():
    p = "o2"
    right = btn("", p + "-more", GEAR, title="Settings and session (popover)")
    body = (guide_box(p)
            + box('<p class="bl-you" data-chrome="1">You asked: {}</p>'.format(E(Q8))
                  + text(A8), "latest")
            + row(field(p + "-q"), btn("Send", p + "-send", PLAY),
                  btn("", p + "-listen", REC, title="Listen: ask by voice")))
    return region(panel("Copilot", body, p + "-panel", right)
                  + panel("History (5)", "", p + "-hist", sub=True, closed=True))


def o03():
    p = "o3"
    right = (btn("", p + "-speak", SPK, title="Speak answers (on)", cls="on")
             + btn("", p + "-more", GEAR, title="Settings (popover)"))
    body = (row(field(p + "-q"), btn("", p + "-listen", REC, title="Listen: ask by voice"))
            + panel("Guide", text(GUIDE_TEXT)
                    + row(btn("Back", p + "-back", BACK), btn("Next", p + "-next", PLAY,
                                                              primary=True, grow=True),
                          btn("", p + "-stop", X, title="Stop guide")),
                    p + "-guide", sub=True, hint="Make a point · 2 of 3")
            + panel("Answer", text(A8), p + "-ans", sub=True)
            + panel("History", "", p + "-hist", sub=True, closed=True, hint="5")
            + panel("Session", "", p + "-sess", sub=True, closed=True,
                    hint="Claude Code · Ready"))
    return region(panel("Copilot", body, p + "-panel", right))


def o04():
    p = "o4"
    right = btn("", p + "-more", GEAR, title="Settings and session (popover)")
    body = (box('<p class="bl-title" data-chrome="1">{}</p>'.format(E(GUIDE_TITLE))
                + '<div class="dots" data-chrome="1" aria-label="Step 2 of 3" role="img">'
                  '<span class="dot done"></span><span class="dot cur"></span>'
                  '<span class="dot"></span><span class="dots-t">Step 2 of 3</span></div>'
                + text(GUIDE_TEXT, "big")
                + row(btn("Next step", p + "-next", PLAY, primary=True, grow=True, cls="tall"))
                + row(btn("Back", p + "-back", BACK, grow=True),
                      btn("Stop guide", p + "-stop", X, grow=True)), "guide focus")
            + fold("Last answer: " + A8, p + "-last")
            + row(field(p + "-q", ph="Ask something else"),
                  btn("", p + "-listen", REC, title="Listen: ask by voice")))
    return region(panel("Copilot", body, p + "-panel", right))


def o05():
    p = "o5"
    right = ('<span class="ph-status">Claude Code · Ready</span>'
             + btn("", p + "-more", GEAR, title="Settings (popover)"))
    body = (fold("You: " + Q7, p + "-h1") + fold("Copilot: " + A7, p + "-h2")
            + fold("You: " + Q7B, p + "-h3") + fold("Copilot: " + A7B[0], p + "-h4")
            + msg("you", text(Q8)) + msg("copilot", text(A8))
            + guide_box(p, compact=True)
            + row(field(p + "-q"), btn("Send", p + "-send", PLAY),
                  btn("", p + "-listen", REC, title="Listen: ask by voice")))
    return region(panel("Copilot", body, p + "-panel", right))


def o06():
    p = "o6"
    body = (row(btn("", p + "-listen", REC, title="Listen: ask by voice"),
                btn("", p + "-speak", SPK, title="Speak answers", cls="on"),
                btn("", p + "-askhere", HELP, title="Ask here: explain the button under the mouse"),
                btn("", p + "-clearhl", X, title="Clear highlight"),
                '<span class="grow"></span>',
                btn("", p + "-newchat", PLUS, title="New chat"),
                btn("", p + "-more", GEAR, title="Settings (popover)"))
            + row(field(p + "-q"), btn("", p + "-send", PLAY, title="Send"))
            + guide_box(p, compact=True)
            + box(text(A8), "latest"))
    return region(panel("Copilot", body, p + "-panel"))


def o07():
    p = "o7"
    right = btn("", p + "-more", GEAR, title="Settings and session (popover)")
    steps = ('<ol class="steps">'
             '<li class="done"><button type="button" class="bl-step" data-testid="o7-s1" '
             'aria-label="Step 1 done: Press Tab for Edit Mode">'
             '<span class="ico" aria-hidden="true">✓</span>'
             '<span class="ell">Press Tab for Edit Mode</span></button></li>'
             '<li class="cur"><button type="button" class="bl-step" data-testid="o7-s2" '
             'aria-current="step"><span class="ico" aria-hidden="true">2</span>'
             '<span>Press Alt+A, then 3 for face select, click the bottom face.</span>'
             '</button></li>'
             '<li><button type="button" class="bl-step" data-testid="o7-s3">'
             '<span class="ico" aria-hidden="true">3</span>'
             '<span class="ell">Press M and pick At Center</span></button></li></ol>')
    body = (row(field(p + "-q"), btn("", p + "-listen", REC, title="Listen: ask by voice"))
            + box('<p class="bl-strong" data-chrome="1">{} · step 2 of 3</p>'.format(
                E(GUIDE_TITLE)) + steps
                  + row(btn("Done, next step", p + "-next", PLAY, primary=True, grow=True)),
                  "guide")
            + fold("Earlier: select only the bottom corners (6 steps)", p + "-h1"))
    return region(panel("Copilot", body, p + "-panel", right))


def o08():
    p = "o8"
    right = btn("", p + "-more", GEAR, title="Settings, session, history (popover)")
    body = (row(field(p + "-q"), btn("", p + "-listen", REC, title="Listen: ask by voice"))
            + box('<p class="bl-strong" data-chrome="1">Step 2 of 3 · {}</p>'.format(
                E(GUIDE_TITLE)) + text("Alt+A, then 3, click the bottom face.")
                  + row(btn("Read all", p + "-all", "☰", grow=True,
                            title="The full answer in a popover"),
                        btn("Next", p + "-next", PLAY, primary=True, grow=True)), "guide")
            + '<p class="bl-meta" data-chrome="1">The steps also show in the viewport, '
              'next to the highlight.</p>')
    return region(panel("Copilot", body, p + "-panel", right))


def o09():
    p = "o9"
    right = btn("", p + "-more", GEAR, title="Settings (popover)")
    tabs = ('<div class="bl-row seg" role="tablist" data-chrome="1">'
            '<button type="button" class="bl-btn grow" role="tab" aria-selected="false" '
            'data-testid="o9-tab-ask">Ask</button>'
            '<button type="button" class="bl-btn grow primary" role="tab" aria-selected="true" '
            'data-testid="o9-tab-guide">Guide</button>'
            '<button type="button" class="bl-btn grow" role="tab" aria-selected="false" '
            'data-testid="o9-tab-hist">History</button></div>')
    body = (tabs
            + row(field(p + "-q"), btn("", p + "-listen", REC, title="Listen: ask by voice"))
            + box('<p class="bl-strong" data-chrome="1">Step 2 of 3: {}</p>'.format(
                E(GUIDE_TITLE)) + text(GUIDE_TEXT)
                  + row(btn("Back", p + "-back", BACK), btn("Next", p + "-next", PLAY,
                                                            primary=True, grow=True),
                        btn("", p + "-stop", X, title="Stop guide")), "guide"))
    return region(panel("Copilot", body, p + "-panel", right))


def o10():
    p = "o10"
    right = ('<label class="bl-check" data-chrome="1"><input type="checkbox" data-testid='
             '"o10-details" aria-label="Show details">Details</label>'
             + btn("", p + "-more", GEAR, title="Settings"))
    body = (guide_box(p)
            + msg("you", text(Q7B)) + msg("copilot", lines(A7B))
            + msg("you", text(Q8)) + msg("copilot", text(A8))
            + row(field(p + "-q"), btn("Send", p + "-send", PLAY),
                  btn("", p + "-listen", REC, title="Listen: ask by voice"))
            + row(btn("New chat", p + "-newchat", PLUS, grow=True)))
    return region(panel("Copilot", body, p + "-panel", right))


OPTIONS = [
    ("01", "Ask bar on top", o01,
     "The input row is the first row, so long answers can never push it away. Only the newest "
     "answer is open; older questions fold to one line each. Status is one word in the panel "
     "header; session, provider and settings sit behind one gear popover.",
     "input always reachable; chat apps put it last, here it is first",
     "the newest answer moves down when a guide runs; reading order is top input, then answer",
     ["input first", "fold older answers", "gear popover", "one-word status", "chat feel"]),
    ("02", "One answer card", o02,
     "The panel shows one thing: the guide step, or the newest answer, never a chat log. The "
     "input row follows it at once. Older questions live in a History sub-panel that is "
     "closed by default.",
     "the shortest panel that still shows the full answer; nothing to scroll",
     "the learner cannot glance back at the previous answer without opening History",
     ["single card", "history sub-panel", "input after answer", "gear popover", "minimal"]),
    ("03", "Blender sub-panels", o03,
     "Built from Blender's own parts: a main Copilot panel with the input, then sub-panels "
     "Guide, Answer, History and Session with collapsible headers. History and Session start "
     "closed (DEFAULT_CLOSED). Speak and Settings are header buttons (draw_header).",
     "looks and acts like every built-in Blender panel; the learner can collapse, reorder, "
     "Ctrl+click",
     "5 headers use 5 rows; more chrome than a flat layout at the same state",
     ["native sub-panels", "collapsed by default", "header buttons", "reorderable",
      "Blender conventions"]),
    ("04", "Guide takes over", o04,
     "One primary action per state. While a guide runs, the step is the whole panel: large "
     "text, step dots and one big Next button. The last answer folds to one line, and the "
     "input row stays at the bottom for a new question.",
     "the beginner sees exactly one thing to do; the biggest target is the right one",
     "two layouts to learn (guide state and chat state); a long answer outside a guide "
     "still needs the line budget",
     ["one primary action", "big Next button", "step dots", "state-based layout",
      "large step text"]),
    ("05", "Line budget chat", o05,
     "Keeps today's chat, top to bottom, with the input at the bottom. A line budget replaces "
     "'last 6 messages': older messages show as one line each, the newest question and answer "
     "in full, so the input row always fits. The guide is a compact strip above the input.",
     "the smallest change from today; the conversation stays in order",
     "older lines are cut text, harder to scan than question titles; still many rows",
     ["chat order", "line budget", "one-line history", "input at bottom", "compact guide strip"]),
    ("06", "Icon toolbar", o06,
     "All actions are icon-only buttons in one top row, with tooltips (Listen, Speak, Ask "
     "here, Clear highlight, New chat, Settings). The input row is full width under it. "
     "Guide controls are icons too.",
     "the densest layout; every action stays one click away",
     "a beginner must hover to learn what each icon does; 6 icons is a lot to scan",
     ["icon-only buttons", "tooltips", "dense toolbar", "all actions visible", "full-width input"]),
    ("07", "Steps checklist", o07,
     "Answers and guides become one numbered step list: done steps tick and shrink to one "
     "line, the current step is open and marked, later steps show their first words. One "
     "primary button: 'Done, next step'. Input on top.",
     "the learner always knows where they are in the task; long answers shrink as steps get done",
     "needs answers that split into steps (the router has them; LLM answers need a numbered "
     "format)",
     ["step list", "progress ticks", "current step open", "input first", "one primary button"]),
    ("08", "Ask bar + viewport card", o08,
     "The sidebar keeps only the input, the current step in a few words and Next. The full "
     "steps show in the viewport next to the highlight (the overlay that draws the key label "
     "today) and in a 'Read all' popover.",
     "the smallest sidebar footprint; the eyes stay on the model",
     "most new drawing work (viewport overlay text); text over the model can cover what the "
     "learner looks at",
     ["minimal sidebar", "viewport overlay", "read-all popover", "short step text",
      "eyes on model"]),
    ("09", "Tabs: Ask, Guide, History", o09,
     "A tab row (like an expanded enum) shows one view at a time. A guide opens the Guide tab "
     "by itself; Ask shows the newest answer; History lists older questions. The input row "
     "stays under the tabs in every view.",
     "each view is short and has one job; history is one click away",
     "tabs hide state: the learner may not notice a new answer in another tab",
     ["tab row", "one view at a time", "input under tabs", "auto-switch to guide",
      "history tab"]),
    ("10", "Simple view with Details switch", o10,
     "Today's layout, cleaned: a header 'Details' checkbox (off by default) hides the session "
     "row, the status, meta, memory and cost lines and the bottom tool row. Messages are "
     "plain text. The last 4 messages show; New chat is the one extra button.",
     "the least to relearn for current users; details come back with one tick",
     "long answers still push the input down; no fix for V6 by itself",
     ["same layout", "details toggle", "plain text", "fewer lines", "input at bottom"]),
]


CSS = """
<style>
  /* Blender default dark theme, hardcoded: the mockups are single-theme on purpose
     (Blender's UI does not follow this page's theme). Every text color is set. */
  .bl-region { width: 330px; height: 1060px; overflow: hidden; background: #303030; color: #e6e6e6;
               font: 13px/1.2 Inter, "DejaVu Sans", "Segoe UI", sans-serif; box-sizing: border-box;
               padding: 6px 6px 0; text-align: left; flex: none; }
  .bl-region * { box-sizing: border-box; }
  .bl-region .ico { display: inline-block; width: 20px; text-align: center; flex: none; color: #e6e6e6; }
  .bl-region .ico.r { margin-left: auto; }
  .bl-panel { background: #3d3d3d; border-radius: 6px; margin: 0 0 6px; }
  .bl-panel.sub { background: #383838; margin: 4px 0 0; border-radius: 5px; }
  .bl-ph { display: flex; align-items: center; height: 30px; padding: 0 4px 0 0; gap: 2px; }
  .bl-ph-t { flex: 1; display: flex; align-items: center; height: 30px; background: none; border: 0;
             color: #e6e6e6; font: inherit; font-weight: 600; text-align: left; padding: 0 4px;
             min-width: 0; overflow: hidden; white-space: nowrap; }
  .bl-ph.sub .bl-ph-t { font-weight: 400; }
  .ph-hint { margin-left: 8px; color: #b8b8b8; font-weight: 400; overflow: hidden; text-overflow: ellipsis; }
  .ph-status { color: #b8b8b8; margin-right: 6px; white-space: nowrap; }
  .bl-pb { padding: 2px 8px 8px; }
  .bl-panel.sub .bl-pb { padding: 2px 6px 6px; }
  .bl-row { display: flex; align-items: center; gap: 2px; min-height: 30px; margin: 2px 0; }
  .bl-row.tight { margin: 0; }
  .bl-row .grow, .grow { flex: 1; min-width: 0; }
  .bl-btn { height: 30px; min-width: 30px; padding: 0 8px; border: 1px solid #3a3a3a; border-radius: 4px;
            background: #545454; color: #e6e6e6; font: inherit; display: inline-flex; align-items: center;
            justify-content: center; gap: 2px; white-space: nowrap; overflow: hidden; }
  .bl-btn.icon-only { width: 30px; padding: 0; }
  .bl-btn.primary, .bl-btn.on { background: #4772b3; color: #ffffff; }
  .bl-btn.primary .ico, .bl-btn.on .ico { color: #ffffff; }
  .bl-btn.tall { height: 45px; font-size: 15px; font-weight: 600; }
  .bl-dd { justify-content: flex-start; }
  .bl-field { flex: 1; min-width: 0; height: 30px; background: #1d1d1d; color: #e6e6e6;
              border: 1px solid #3a3a3a; border-radius: 4px; padding: 0 8px; font: inherit; color-scheme: dark; }
  .bl-field::placeholder { color: #a8a8a8; }
  span.bl-field { display: flex; align-items: center; color: #a8a8a8; }
  .bl-cb { display: inline-block; width: 24px; height: 24px; background: #545454; border-radius: 4px; }
  .bl-text { margin: 0; line-height: 29px; color: #e6e6e6; }
  .bl-text.big { font-size: 15px; line-height: 32px; }
  .bl-meta { margin: 0; line-height: 29px; color: #b8b8b8; white-space: nowrap; overflow: hidden;
             text-overflow: ellipsis; }
  .bl-you { margin: 0; line-height: 29px; color: #b8b8b8; }
  .bl-strong { margin: 0; line-height: 29px; font-weight: 600; color: #e6e6e6; display: flex; align-items: center; }
  .bl-title { margin: 0; font-size: 16px; font-weight: 700; line-height: 32px; color: #ffffff; }
  .bl-box { background: #2b2b2b; border: 1px solid #252525; border-radius: 5px; padding: 4px 8px; margin: 4px 0; }
  .bl-box.guide { border-color: #4772b3; }
  .bl-box.focus { padding: 8px 10px; }
  .msg { display: flex; gap: 4px; }
  .msg .ico { line-height: 29px; }
  .msg-body { flex: 1; min-width: 0; }
  .bl-fold { display: flex; align-items: center; width: 100%; height: 30px; margin: 2px 0; background: #2b2b2b;
             border: 1px solid #252525; border-radius: 4px; color: #e6e6e6; font: inherit; text-align: left;
             padding: 0 6px 0 0; }
  .ell { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
  .dots { display: flex; align-items: center; gap: 6px; height: 24px; }
  .dot { width: 10px; height: 10px; border-radius: 50%; background: #6a6a6a; }
  .dot.done { background: #8fb3e8; } .dot.cur { background: #ffffff; }
  .dots-t { color: #b8b8b8; margin-left: 6px; }
  .steps { list-style: none; margin: 2px 0; padding: 0; }
  .bl-step { display: flex; align-items: flex-start; gap: 4px; width: 100%; min-height: 30px; background: none;
             border: 0; border-radius: 4px; color: #e6e6e6; font: inherit; text-align: left; padding: 0 4px 0 0;
             line-height: 29px; }
  .steps li.done .bl-step, .steps li.done .bl-step .ico { color: #b8b8b8; }
  .steps li.cur .bl-step { background: #3a4a63; color: #ffffff; }
  .steps li.cur .bl-step .ico { color: #ffffff; font-weight: 700; }
  .bl-check { display: inline-flex; align-items: center; gap: 4px; color: #e6e6e6; margin-right: 6px;
              min-height: 30px; }
  .bl-check input { width: 24px; height: 24px; margin: 0; }
  .seg .bl-btn { border-radius: 0; } .seg .bl-btn:first-child { border-radius: 4px 0 0 4px; }
  .seg .bl-btn:last-child { border-radius: 0 4px 4px 0; }
  /* the 100 % view: the same layout at 20 px rows, as Blender draws it at 1.0 */
  .s100 { width: 220px; height: 1060px; overflow: hidden; flex: none; }
  .s100 > .bl-region { zoom: 0.6667; height: 1590px; }
  .frames { display: flex; gap: 18px; align-items: flex-start; flex-wrap: wrap; }
  .fcap { font-size: .78rem; color: var(--muted); margin: 0 0 4px; }
  .fcol { display: flex; flex-direction: column; }
  .notes { flex: 1; min-width: 220px; font-size: .88rem; color: var(--fg); }
  .notes p { margin: 0 0 .6rem; }
  .notes .k { color: var(--muted); }
  .notes table { border-collapse: collapse; margin: .3rem 0 .8rem; }
  .notes td, .notes th { border: 1px solid var(--border); padding: .15rem .5rem; text-align: left; }
  .common { font-size: .85rem; border: 1px solid var(--border); border-radius: 8px; padding: .5rem .8rem; margin: .6rem 0; }
  .common summary { cursor: pointer; font-weight: 600; }
  body.shot { margin: 0; padding: 0; max-width: none; background: #303030; }
  body.shot #a11y-report { display: none; }
</style>
"""

PRE_SCRIPT = """
<script>
// 100 % views: inert copies of each 150 % mockup (no controls: they are pictures).
document.querySelectorAll('.s100[data-src]').forEach(slot => {
  const src = document.querySelector('[data-frame="' + slot.dataset.src + '"] .bl-region');
  if (!src) return;
  const c = src.cloneNode(true);
  c.querySelectorAll('input').forEach(el => {
    const s = document.createElement('span');
    s.className = el.type === 'checkbox' ? 'bl-cb' : el.className;
    if (el.className === 'bl-field') s.textContent = el.placeholder;
    el.replaceWith(s);
  });
  c.querySelectorAll('button, label').forEach(el => {
    const s = document.createElement('span');
    s.className = el.className; s.innerHTML = el.tagName === 'INPUT' ? '' : el.innerHTML;
    if (el.tagName === 'INPUT') s.textContent = '';
    el.replaceWith(s);
  });
  c.querySelectorAll('[role],[aria-label],[aria-current],[aria-selected],[aria-expanded]').forEach(el => {
    ['role', 'aria-label', 'aria-current', 'aria-selected', 'aria-expanded'].forEach(a => el.removeAttribute(a));
  });
  c.setAttribute('aria-hidden', 'true');
  slot.appendChild(c);
});
</script>
"""

POST_SCRIPT = """
<script>
(function () {
  const q = new URLSearchParams(location.search);
  function metrics(region) {
    const top = region.getBoundingClientRect().top, H = region.clientHeight;
    const vis = el => el.offsetParent !== null || el.getClientRects().length;
    const ctl = [...region.querySelectorAll('button, input, select')].filter(vis);
    const inView = ctl.filter(el => el.getBoundingClientRect().bottom - top <= H);
    const input = region.querySelector('[data-input]');
    const ib = input ? input.getBoundingClientRect().bottom - top : null;
    let content = 0;
    region.querySelectorAll('*').forEach(el => { const b = el.getBoundingClientRect().bottom - top; if (b > content) content = b; });
    return { controls: ctl.length, controls_in_view: inView.length,
             chrome_rows: region.querySelectorAll('[data-chrome]').length,
             input_bottom_px: ib && Math.round(ib), input_visible: ib !== null && ib <= H,
             content_px: Math.round(content), region_px: H };
  }
  if (q.get('measure')) {
    const out = {};
    document.querySelectorAll('[data-frame]').forEach(f => {
      const panel = f.closest('.option.panel');
      if (panel) panel.classList.add('active');
      const base = f.closest('details'); if (base) base.open = true;
      out[f.dataset.frame] = metrics(f.querySelector('.bl-region'));
      if (panel) panel.classList.remove('active');
    });
    const pre = document.createElement('pre'); pre.id = 'measure'; pre.textContent = JSON.stringify(out);
    document.body.appendChild(pre);
  }
  const shot = q.get('shot');
  if (shot) {
    const f = document.querySelector('[data-frame="' + shot + '"] .bl-region');
    if (f) { const c = f.cloneNode(true); document.body.innerHTML = ''; document.body.className = 'shot'; document.body.appendChild(c); }
  }
})();
</script>
"""


def counts_table(m):
    if not m:
        return "<p class='k'>Counts: run the measure step.</p>"
    r = ("<table><tr><th>at d08, 150 %</th><th>today</th><th>this option</th></tr>"
         "<tr><td>chrome rows (not answer text)</td><td>{b[chrome_rows]}</td><td>{o[chrome_rows]}</td></tr>"
         "<tr><td>controls shown</td><td>{b[controls]}</td><td>{o[controls]}</td></tr>"
         "<tr><td>content height</td><td>{b[content_px]} px</td><td>{o[content_px]} px</td></tr>"
         "<tr><td>input row in view (1060 px)</td><td>{bi}</td><td>{oi}</td></tr></table>")
    return r


def option_section(oid, name, fn, summary, pro, con, chips, m):
    frame = "o" + oid
    tbl = ""
    if m:
        b, o = m["base"], m[frame]
        tbl = counts_table(m).format(b=b, o=o, bi="yes" if b["input_visible"] else "no",
                                     oi="yes" if o["input_visible"] else "no")
    chips_html = "".join('<label><input type="checkbox" value="{0}">{0}</label>'.format(E(c))
                         for c in chips)
    return """<section class="option panel" data-option="{oid}" data-name="{name}" data-tab="{oid}">
  <div class="head">
    <h2>Option {oid} — {name}</h2>
    <button class="ghost tgl-annot" type="button">Annotate</button>
    <span class="score-wrap"><button class="ghost score" type="button" aria-haspopup="true">Score</button>
      <div class="score-panel" role="status"></div></span>
    <button class="fav" type="button">☆ Favorite</button>
    <button class="use" type="button">Use this one</button>
  </div>
  <div class="preview">
    <div class="frames">
      <div class="fcol" data-frame="{frame}"><p class="fcap">150 % UI scale, default width (330 × 1060 px)</p>{mock}</div>
      <div class="fcol"><p class="fcap">100 % (220 px)</p><div class="s100" data-src="{frame}"></div></div>
      <div class="notes"><p>{summary}</p><p><b>Pro:</b> {pro}</p><p><b>Con:</b> {con}</p>{tbl}</div>
    </div>
  </div>
  <div class="aspects">{chips}</div>
</section>
""".format(oid=oid, name=E(name), frame=frame, mock=fn(), summary=E(summary), pro=E(pro),
           con=E(con), tbl=tbl, chips=chips_html)


COMMON = """
<details class="common"><summary>Same in every option, and today's panel for comparison</summary>
<ul>
  <li>Plain text answers: no ** __ or backtick marks (V2).</li>
  <li>No dollar value on a subscription (CLI) answer; meta and status lines go behind the gear or a Details switch (V7).</li>
  <li>Status words a beginner reads: Ready, Thinking…, Starts on the next question (no "Dead") (V1).</li>
  <li>The same moment in every mockup: demo v2 Q8 (d08.png): guide "Make a point" step 2 of 3, newest answer, the 11-line LLM answer before it.</li>
  <li>Scale: 1 px here = 1 screen px. Sidebar width 220 px × 1.5; height 1060 px, the sidebar of the demo v2 window (2432 × 1368).</li>
</ul>
<div class="frames"><div class="fcol" data-frame="base"><p class="fcap">Today (main d609fe5), 150 %</p>{base}</div></div>
</details>
"""


def main():
    tpl, out = sys.argv[1], sys.argv[2]
    m = json.load(open(sys.argv[3])) if len(sys.argv) > 3 else None
    page = open(tpl, encoding="utf-8").read()
    rep = {
        "__DESIGN_ID__": "panel-ux",
        "__DESIGN_TITLE__": "Copilot N-panel: less space, less to think about (10 options)",
        "__RESUME_COMMAND__": "claude --resume b4a873cc-6c53-44c4-810e-996e9dfbb681",
    }
    tabs = "".join('<button class="tab" type="button" data-tab="{0}">{0} · {1}</button>\n'.format(
        oid, E(name)) for oid, name, *_ in OPTIONS)
    start = page.index("<!-- BEGIN TAB BUTTONS")
    end = page.index("<!-- END TAB BUTTONS -->")
    page = page[:start] + "<!-- BEGIN TAB BUTTONS -->\n" + tabs + page[end:]
    start = page.index("<!-- BEGIN OPTION")
    end = page.index("<!-- END OPTION -->") + len("<!-- END OPTION -->")
    sections = "".join(option_section(*o, m) for o in OPTIONS)
    page = page[:start] + sections + page[end:]
    page = page.replace('<div class="tabbar"', COMMON.format(base=baseline())
                        + '<div class="tabbar"', 1)
    for k, v in rep.items():
        page = page.replace(k, v)
    meta_block = ('<script type="application/json" id="design-meta">{"designId": "panel-ux", '
                  '"round": 1, "tags": ["blender-panel", "sidebar", "chat", "chat-composer", '
                  '"guide"], "createdDate": "2026-12-06", "finalizedOption": null, '
                  '"pickDate": null}</script>\n')
    page = page.replace("</style>\n</head>", "</style>\n" + CSS + meta_block + "</head>", 1)
    last = page.rindex("<script>")
    page = page[:last] + PRE_SCRIPT + page[last:]
    page = page.replace("</body>", POST_SCRIPT + "</body>", 1)
    open(out, "w", encoding="utf-8").write(page)


if __name__ == "__main__":
    main()
