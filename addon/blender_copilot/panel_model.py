"""The rows of the Copilot panel, without bpy.

Layout (Option 06, icon toolbar, with round 2 option B):

1. the toolbar: Listen, Speak, Ask here, Clear highlight | New chat, Settings
2. the Listen status line, only while Listen is not idle
3. the input row: the question field and Send, or Stop while an ask runs
4. a Thinking… or queue line per running or queued ask
5. the guide strip: "2/3 <title>", the step text and its buttons
6. the answer box: "You: <question>" with Show me, the answer, its meta line

The older messages go to the History sub-panel and the session details to the
Details sub-panel; both start closed.
"""

import math
import re

from . import settings_model as sm
from .highlight_target import CHAR_PX, wrap_text

ROLE_ICONS = {"you": "USER", "copilot": "LIGHT", "error": "ERROR"}

LISTEN_BUTTONS = {
    "idle": "REC",
    "starting": "TIME",
    "listening": "SNAP_FACE",
    "transcribing": "TIME",
}
LISTEN_TIPS = {
    "idle": "Listen: ask by voice",
    "starting": "Starting the microphone…",
    "listening": "Stop listening and send",
    "transcribing": "Transcribing… wait",
}
LISTEN_LINES = {
    "starting": "Starting the microphone…",
    "listening": "Listening… press Stop to send",
    "transcribing": "Transcribing…",
}
NEXT_QUESTION = "Starts on the next question"
STOP_SPEECH_ICON = "PAUSE"
STEPS_VIEWS = ("STEP", "LIST", "BOTH")
STEPS_VIEW_ICONS = {"STEP": "FORWARD", "LIST": "LINENUMBERS_ON", "BOTH": "LONGDISPLAY"}
_STEPS_VIEW_TIPS = {"STEP": "show one step at a time", "LIST": "show all steps as a list",
                    "BOTH": "show the step card and the list"}


def next_steps_view(mode):
    """The mode after this one: Step, List, Both, then Step again."""
    if mode not in STEPS_VIEWS:
        return "LIST"
    return STEPS_VIEWS[(STEPS_VIEWS.index(mode) + 1) % len(STEPS_VIEWS)]


def steps_view_description(mode):
    """The cycle button tooltip: it names the mode a click gives."""
    return "Steps: " + _STEPS_VIEW_TIPS[next_steps_view(mode)]

_MARKS = re.compile(r"\*\*|__|`")


def clean_text(text):
    """The text without the Markdown marks **, __ and backticks; a single *
    (a multiplication sign) stays."""
    return _MARKS.sub("", text or "")


def status_word(info, thinking=False):
    """The short session status of the Details header."""
    if thinking or (info or {}).get("state") == "busy":
        return "Thinking…"
    state = (info or {}).get("state") or "cold"
    if state in ("dead", "cold"):
        return NEXT_QUESTION
    return "{} · {} turns".format(state.capitalize(), info.get("turns", 0))


def listen_description(listen):
    """The Listen tooltip for the Listen state."""
    return LISTEN_TIPS.get(listen, LISTEN_TIPS["idle"])


def show_me_description(tab):
    """The Show me tooltip: the Properties tab it opens."""
    name = (tab or "").replace("_", " ").title()
    return "Show me: open the {} tab".format(name)


def _button(name, icon, kind="op", alert=False, enabled=True, **extra):
    item = {"kind": kind, "name": name, "icon": icon, "alert": alert, "enabled": enabled}
    item.update(extra)
    return item


def toolbar(listen, speak=True, speaking=False):
    """The toolbar buttons, all icon-only; a spacer puts New chat and
    Settings at the right."""
    items = [_button("copilot.listen", LISTEN_BUTTONS.get(listen, "REC"),
                     alert=listen == "listening")]
    if speak:
        items.append(_button("speak_answers", "SPEAKER", kind="prop", toggle=True))
    if speaking:
        items.append(_button("copilot.stop_speech", STOP_SPEECH_ICON))
    items += [
        _button("copilot.ask_here", "QUESTION"),
        _button("copilot.clear_highlight", "HIDE_ON"),
        {"kind": "spacer"},
        _button("copilot.new_chat", "FILE_NEW"),
        _button("copilot.settings", "PREFERENCES"),
    ]
    return items


def guide_buttons(guide):
    """Back (off on step 1), Next or Done on the last step, Stop guide."""
    step, total = guide["step"], guide["total"]
    items = [_button("copilot.guide_back", "TRIA_LEFT", enabled=step > 1)]
    if step < total:
        items.append(_button("copilot.guide_next", "TRIA_RIGHT"))
    else:
        # The last step may have no check that ends it: Done ends the guide.
        items.append(_button("copilot.guide_done", "CHECKMARK"))
    items.append(_button("copilot.guide_stop", "PANEL_CLOSE"))
    return items


def _text_rows(text, width, icon="NONE"):
    return [("text", line, icon if i == 0 else "BLANK1")
            for i, line in enumerate(wrap_text(clean_text(text), width))]


def _one_line(text, width):
    text = " ".join((text or "").split())
    if len(text) <= width:
        return text
    return text[:max(width - 1, 1)].rstrip() + "…"


# -- the addon JSON block -------------------------------------------------------

_ADDON_KEYS = ('"highlight"', '"steps"', '"done_when"')


def strip_addon_block(text):
    """The text without the JSON block meant for the addon (the core removes
    it from a finished answer; streamed text may still hold it, or a part of
    it). A fence whose body holds an addon key (or a json fence still open)
    and a line outside a fence that opens a JSON object end the shown text.
    A fence that is not for the addon stays, with what is inside it."""
    lines = (text or "").split("\n")
    i = 0
    while i < len(lines):
        bare = lines[i].strip()
        if bare.startswith("```"):
            end = next((j for j in range(i + 1, len(lines))
                        if lines[j].strip().startswith("```")), None)
            body = "\n".join(lines[i + 1:end if end is not None else len(lines)])
            open_json = end is None and bare[3:].strip().lower() == "json"
            if open_json or any(k in body for k in _ADDON_KEYS):
                return "\n".join(lines[:i]).rstrip()
            i = (end if end is not None else len(lines)) + 1
            continue
        rest = "\n".join(lines[i:])
        if bare.startswith(('{"', "[{")) or (bare.startswith("{")
                                             and any(k in rest for k in _ADDON_KEYS)):
            return "\n".join(lines[:i]).rstrip()
        i += 1
    return (text or "").rstrip()


def speakable(text):
    """The text that speech may read: never the addon block."""
    return strip_addon_block(text)


# -- key caps and command kinds ---------------------------------------------------

_MOD = r"(?:Ctrl|Shift|Alt|Cmd)"
_KEY = (r"(?:Numpad ?\d|F1[0-2]|F[1-9]|Tab|Enter|Return|Escape|Esc|Spacebar|Space|Delete|"
        r"Del|Backspace|Home|End|Page ?Up|Page ?Down|[A-Z]|\d)")
_COMBO = re.compile(r"\b(" + _MOD + r"(?:\+" + _MOD + r")*)\+(" + _KEY + r")\b")
_MOD_MOUSE = re.compile(r"\b(" + _MOD + r"(?:\+" + _MOD + r")*)\+(?:click|drag|scroll|right-click)",
                        re.IGNORECASE)
_PRESS = re.compile(r"\b(?:[Pp]ress|[Hh]old|[Tt]ap|[Hh]it)\s+(?:the\s+)?(" + _MOD + "|" + _KEY
                    + r")\b(?!\+)")
_THEN = re.compile(r"\b(?:then|or)\s+(" + _KEY + r")\b(?![+\w])")
# A list of keys after Press: "1, 2 or 3", "X, Y, or Z", "1, 2 and 3".
_LIST = re.compile(r"\b(?:[Pp]ress|[Hh]old|[Tt]ap|[Hh]it)\s+(?:the\s+)?(" + _KEY
                   + r"(?:,\s*" + _KEY + r")+,?\s+(?:or|and)\s+" + _KEY + r")\b(?![+\w])")
_LIST_KEY = re.compile(_KEY + r"(?![\w+])")
# A number followed by one of these words is an amount, not a key.
_AMOUNT = re.compile(r"\s*(?:units?|times|degrees?|°|%|seconds?|secs?|cm|mm|m|px|steps?)\b|\s*[°%]",
                     re.IGNORECASE)
_NAMED = {
    "TAB": "EVENT_TAB", "ENTER": "EVENT_RETURN", "RETURN": "EVENT_RETURN",
    "ESC": "EVENT_ESC", "ESCAPE": "EVENT_ESC", "SPACE": "EVENT_SPACEKEY",
    "SPACEBAR": "EVENT_SPACEKEY", "DELETE": "EVENT_DEL", "DEL": "EVENT_DEL",
    "BACKSPACE": "EVENT_BACKSPACE", "HOME": "EVENT_HOME", "END": "EVENT_END",
    "PAGEUP": "EVENT_PAGEUP", "PAGEDOWN": "EVENT_PAGEDOWN", "CTRL": "EVENT_CTRL",
    "SHIFT": "EVENT_SHIFT", "ALT": "EVENT_ALT", "CMD": "EVENT_OS",
}
_DIGITS = ["ZERO", "ONE", "TWO", "THREE", "FOUR", "FIVE", "SIX", "SEVEN", "EIGHT", "NINE"]


_NARROW_NAMED = {"EVENT_SHIFT", "EVENT_TAB", "EVENT_RETURN", "EVENT_OS", "EVENT_BACKSPACE",
                 "EVENT_LEFT_ARROW", "EVENT_RIGHT_ARROW", "EVENT_UP_ARROW", "EVENT_DOWN_ARROW"}


def cap_width(icon):
    """2 for a key cap that Blender draws with text (Alt, Ctrl, Esc, F12,
    numpad keys), which is wider than its icon slot; 1 for a letter, a digit
    or a glyph cap."""
    name = icon[len("EVENT_"):] if icon.startswith("EVENT_") else icon
    if len(name) == 1 or name.endswith("KEY") and name != "SPACEKEY" or icon in _NARROW_NAMED:
        return 1
    return 2


def key_icon(key):
    """The Blender key-cap icon of a key name ("A", "3", "Tab", "Numpad 1")."""
    name = key.replace(" ", "").upper()
    if name.startswith("NUMPAD"):
        return "EVENT_PAD" + name[6:]
    if name in _NAMED:
        return _NAMED[name]
    if len(name) == 1 and name.isdigit():
        return "EVENT_{}KEY".format(_DIGITS[int(name)])
    return "EVENT_" + name


def _digit_cap_before(found, pos):
    """Whether the last cap before pos is a digit key ("Press 1 or 2")."""
    before = [item for item in found if item[1] <= pos]
    if not before:
        return False
    icons = max(before)[2]
    return len(icons) == 1 and icons[0].endswith("KEY") and icons[0] != "EVENT_SPACEKEY" \
        and icons[0][len("EVENT_"):-len("KEY")] in _DIGITS


def _caps_found(text):
    """(start, end, icons) of each key, key combination and modifier+mouse."""
    found = []
    for m in _COMBO.finditer(text):
        found.append((m.start(), m.end(), [key_icon(k) for k in m.group(1).split("+")]
                      + [key_icon(m.group(2))]))
    for m in _MOD_MOUSE.finditer(text):
        found.append((m.start(), m.end(), [key_icon(k) for k in m.group(1).split("+")]))
    for m in _LIST.finditer(text):
        if _AMOUNT.match(text, m.end(1)):
            continue  # "Press S, 2 or 3 times": an amount
        keys = [(k.start() + m.start(1), k.end() + m.start(1), k.group(0))
                for k in _LIST_KEY.finditer(m.group(1))]
        kinds = {"digit" if k.isdigit() else "letter" if len(k) == 1 else "named"
                 for _, _, k in keys}
        if len(kinds) == 1:
            found += [(start, end, [key_icon(k)]) for start, end, k in keys]
    pressed = False
    for pattern in (_PRESS, _THEN):
        for m in pattern.finditer(text):
            if pattern is _THEN and not (pressed or found):
                continue
            key = m.group(1)
            if key.isdigit() and _AMOUNT.match(text, m.end(1)):
                continue  # "2 units", "2 seconds": an amount
            if key.isdigit() and pattern is _THEN and m.group(0).lower().startswith("or") \
                    and not _digit_cap_before(found, m.start()):
                continue  # "move 1 or 2": a digit after "or" only after a digit key
            pressed = True
            found.append((m.start(1), m.end(1), [key_icon(key)]))
    found.sort()
    kept = []
    for item in found:
        if kept and item[0] < kept[-1][1]:
            continue
        kept.append(item)
    return kept


def key_caps(text):
    """The keys a step names, as groups of key-cap icons in text order:
    "Press Alt+A, then 3" gives [["EVENT_ALT", "EVENT_A"], ["EVENT_THREEKEY"]]."""
    return [icons for _, _, icons in _caps_found(clean_text(text))]


_MODES = [
    (re.compile(r"\bedit mode\b", re.I), "EDITMODE_HLT"),
    (re.compile(r"\bobject mode\b", re.I), "OBJECT_DATAMODE"),
    (re.compile(r"\bface select", re.I), "FACESEL"),
    (re.compile(r"\bvertex select", re.I), "VERTEXSEL"),
    (re.compile(r"\bedge select", re.I), "EDGESEL"),
]
_MOUSE = [
    (re.compile(r"\bdrag", re.I), "MOUSE_LMB_DRAG"),
    (re.compile(r"\bright-click", re.I), "MOUSE_RMB"),
    (re.compile(r"\bdouble-click", re.I), "MOUSE_LMB_2X"),
    (re.compile(r"\bscroll", re.I), "MOUSE_MMB_SCROLL"),
    (re.compile(r"\bclick", re.I), "MOUSE_LMB"),
    (re.compile(r"\bhover|\bmove the mouse", re.I), "MOUSE_MOVE"),
]
_HIGHLIGHT_ICONS = {"region": "RESTRICT_SELECT_OFF", "viewport_point": "PIVOT_CURSOR",
                    "properties_tab": "PROPERTIES", "editor": "WINDOW", "hover_area": "WINDOW"}
_LEAD = re.compile(r"^(?:Press|Hold|Tap|Hit)\s+(?:the\s+)?")


def step_kind(text, highlight=None):
    """The icon of the kind of command in a step: a mode switch, a menu path,
    a mouse action, then the guide highlight (region, point, tab); None for a
    plain key press, whose key caps say it all."""
    for pattern, icon in _MODES:
        if pattern.search(text):
            return icon
    if " > " in text:
        return "COLLAPSEMENU"
    for pattern, icon in _MOUSE:
        if pattern.search(text):
            return icon
    return _HIGHLIGHT_ICONS.get((highlight or {}).get("kind"))


def _short_text(text, found):
    """The step text without its leading "Press <keys>": the caps show them."""
    lead = _LEAD.match(text)
    if not lead or not found or found[0][0] != lead.end():
        return text
    # Drop the keys that follow at once ("Press Alt+A, then 3, click" -> "Click").
    pos = found[0][1]
    for start, end, _ in found[1:]:
        if re.fullmatch(r"(?:\s*(?:key)?[\s,]*(?:then|or|and)?\s*)", text[pos:start]):
            pos = end
        else:
            break
    rest = re.sub(r"^\s*key\b", "", text[pos:])
    rest = re.sub(r"^[\s,.;:]*(?:(?:to|then|and)\s+)?", "", rest).strip()
    if not rest:
        return ""
    return rest[0].upper() + rest[1:]


def step_view(text, highlight=None):
    """One step as a compact row: {"kind": icon or None, "caps": [[icon]],
    "text": the short text}."""
    clean = " ".join(clean_text(text).split())
    found = _caps_found(clean)
    return {"kind": step_kind(clean, highlight), "caps": [icons for _, _, icons in found],
            "text": _short_text(clean, found)}


# An icon or key-cap slot is 20 px at scale 1 (UI_UNIT_X), in characters of
# the measured text width.
SLOT_CHARS = 20 / CHAR_PX


def step_prefix(n, view):
    """The characters a step row's number, kind icon and key caps take."""
    slots = (1 if view["kind"] else 0) + sum(cap_width(cap) for group in view["caps"]
                                              for cap in group)
    return (3 if n is not None else 0) + math.ceil(slots * SLOT_CHARS)


def _step_rows(n, view, width, state="plain"):
    """A step row, then the rest of its text as indented lines."""
    prefix = step_prefix(n, view)
    lines = wrap_text(view["text"], max(width - prefix, 10)) if view["text"] else []
    first = lines[0] if lines else ""
    rest = " ".join(lines[1:])
    out = [("step", dict(view, n=n, text=first, state=state))]
    out += [("text", line, "BLANK1") for line in wrap_text(rest, max(width - 3, 10))] if rest else []
    return out


_NUMBERED = re.compile(r"^\s*(\d+)[.)]\s+(.*)$")


def answer_steps(text):
    """(head lines, [(n, step text)], tail lines) of an answer, without the
    addon block. A line right under a step belongs to it; after a blank line
    under the steps, the rest is tail text."""
    head, steps, tail = [], [], []
    gap = False
    for line in strip_addon_block(text).split("\n"):
        m = _NUMBERED.match(line)
        if m and not tail:
            steps.append([int(m.group(1)), m.group(2)])
            gap = False
        elif not steps:
            head.append(line)
        elif not line.strip():
            gap = True
        elif gap or tail:
            tail.append(line)
        else:
            steps[-1][1] += " " + line.strip()
    return head, [(n, t) for n, t in steps], tail


def _answer_text_rows(text, width, icon, with_steps=True):
    """An answer: its head lines as text, its numbered lines as step rows
    (left out when the steps box shows them)."""
    head, steps, tail = answer_steps(text)
    if not steps:
        return _text_rows(strip_addon_block(text), width, icon)
    head_text = "\n".join(head).strip()
    out = _text_rows(head_text, width, icon) if head_text else []
    if with_steps:
        for n, step in steps:
            out += _step_rows(n, step_view(step), width)
    if tail:
        out += _text_rows("\n".join(tail), width)
    return out


def _newest_start(messages):
    """The index where the newest exchange starts: the last question, else
    the last entry."""
    for i in range(len(messages) - 1, -1, -1):
        if messages[i].get("role") == "you":
            return i
    return max(len(messages) - 1, 0)


def older_messages(messages):
    """The messages before the newest exchange (for History)."""
    return list(messages[:_newest_start(messages)])


def _entry_rows(entry, width, with_steps=True):
    rows = _answer_text_rows(entry.get("text", ""), width,
                             ROLE_ICONS.get(entry.get("role"), "NONE"), with_steps)
    if entry.get("meta"):
        rows.append(("meta", entry["meta"]))
    return rows


def _newest_answers(messages):
    if not messages:
        return []
    newest = messages[_newest_start(messages):]
    return newest[1:] if newest[0].get("role") == "you" else newest


def steps_entry(messages):
    """The newest answer with 2 or more numbered steps, or None."""
    for entry in reversed(_newest_answers(messages)):
        if entry.get("role") == "copilot" and len(answer_steps(entry.get("text", ""))[1]) >= 2:
            return entry
    return None


def step_count(messages):
    """The number of steps of the newest answer with steps."""
    entry = steps_entry(messages)
    return len(answer_steps(entry.get("text", ""))[1]) if entry is not None else 0


def answer_rows(messages, width, guide=None, owner=None):
    """The answer box: the newest question as a one-line head with Show me,
    then the answers and errors after it. The answer whose steps the steps
    box shows (owner, or the answer of the running guide) keeps only its
    head, tail and meta lines: no step shows twice."""
    if not messages:
        return []
    newest = messages[_newest_start(messages):]
    rows = []
    if newest[0].get("role") == "you":
        tab = next((m.get("show_me_tab") for m in newest[1:] if m.get("show_me_tab")), None)
        rows.append(("head", _one_line("You: " + clean_text(newest[0].get("text", "")),
                                       width), tab))
        newest = newest[1:]
    for entry in newest:
        of_guide = (guide is not None and entry.get("guide")
                    and entry.get("guide") == guide.get("id"))
        if of_guide and not answer_steps(entry.get("text", ""))[1]:
            # A guide answer without a numbered list: the guide shows its steps.
            if entry.get("meta"):
                rows.append(("meta", entry["meta"]))
            continue
        rows += _entry_rows(entry, width, with_steps=not (of_guide or entry is owner))
    return rows


def _steps_box(title, items, index, mode, buttons, width):
    """The steps box. items: [(text, highlight)]. Step: the current step
    card, the buttons, the done steps as dim lines. List: every step, the
    current one marked, then the buttons. Both: the card, the buttons, the
    list. The cycle button ends the buttons row."""
    total = len(items)
    index = min(max(index, 0), total - 1)
    mode = mode if mode in STEPS_VIEWS else "STEP"
    out = [("guide", "{}/{} {}".format(index + 1, total, title))]
    card = _step_rows(index + 1, step_view(*items[index]), width, "current")
    listed = []
    for i, (text, highlight) in enumerate(items):
        state = "done" if i < index else ("marked" if i == index else "plain")
        listed += _step_rows(i + 1, step_view(text, highlight), width, state)
    row = ("buttons", buttons + [{"kind": "spacer"},
                                 _button("copilot.steps_view_cycle", STEPS_VIEW_ICONS[mode])])
    if mode == "STEP":
        out += card + [row]
        for n, (text, _) in enumerate(items[:index], start=1):
            line = _one_line(" ".join(clean_text(text).split()), width - 6)
            out.append(("step", {"n": n, "kind": "CHECKMARK", "caps": [], "text": line,
                                 "state": "done"}))
    elif mode == "LIST":
        out += listed + [row]
    else:
        out += card + [row] + listed
    return out


def local_buttons(index, total):
    """Back and Next for the steps of an answer without a guide."""
    return [_button("copilot.step_move", "TRIA_LEFT", enabled=index > 0, props={"delta": -1}),
            _button("copilot.step_next", "TRIA_RIGHT", enabled=index < total - 1)]


def rows(view, width):
    """The main panel rows. view: {"listen", "guide", "messages", "asks",
    "speak", "speaking"}; asks: ("thinking", seconds, id), ("queued", position, id) or
    ("streaming", None, id); any ask puts Stop in place of Send."""
    out = [("toolbar", toolbar(view["listen"], view.get("speak", True),
                               view.get("speaking", False)))]
    line = LISTEN_LINES.get(view["listen"])
    if line:
        out.append(("line", line, "REC"))
    asks = view.get("asks") or []
    out.append(("input",) + (("copilot.stop", "CANCEL", True) if asks
                             else ("copilot.ask", "PLAY", False)))
    for kind, value, request_id in asks:
        if kind == "queued":
            out.append(("line", sm.queue_line(value), "SORTTIME"))
        elif kind == "thinking":
            out.append(("line", "Thinking… {:.1f} s (#{})".format(value, request_id), "TIME"))
    guide = view.get("guide")
    mode = view.get("steps_view", "STEP")
    messages = view.get("messages") or []
    owner = None
    if guide is not None and guide.get("steps"):
        items = [(st.get("text", ""), st.get("highlight")) for st in guide["steps"]]
        out += _steps_box(guide["title"], items, guide["step"] - 1, mode,
                          guide_buttons(guide), width)
    else:
        owner = steps_entry(messages)
        if owner is not None:
            steps = answer_steps(owner.get("text", ""))[1]
            question = next((m for m in reversed(messages) if m.get("role") == "you"), None)
            title = clean_text(question.get("text", "")) if question else "Steps"
            index = min(max(view.get("local_index", 0), 0), len(steps) - 1)
            out += _steps_box(_one_line(title, max(width - 6, 10)),
                              [(t, None) for _, t in steps], index, mode,
                              local_buttons(index, len(steps)), width)
    out += answer_rows(messages, width, guide, owner)
    return out


def history_label(count):
    """The History sub-panel header."""
    return "History ({})".format(count)


def history_rows(older, width):
    """The History rows: each older message in full, with its meta line."""
    out = []
    for entry in older:
        out += _entry_rows(entry, width)
    return out


def memory_line(memory):
    """The Details line for the conversation memory."""
    return "Memory: {} turns · {}/{} tokens".format(
        memory.get("turns", 0), memory.get("tokens", 0), memory.get("budget", 0))


def shown_session(sessions, chosen):
    """The session that asks go to: the chosen one, else the active one."""
    for item in sessions or ():
        if item.get("session") == chosen:
            return item
    return next((item for item in sessions or () if item.get("active")), None)


def details_lines(info, compact_pct, memory, totals):
    """The Details labels under the session drop-down: the full session
    line, Memory and the session totals (no $ on a subscription item)."""
    lines = []
    if info is not None:
        lines.append(sm.session_line(info, compact_pct))
    if memory:
        lines.append(memory_line(memory))
    total = sm.totals_line(totals)
    if total:
        lines.append(total)
    return lines
