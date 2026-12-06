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

import re

from . import settings_model as sm
from .highlight_target import wrap_text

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
IN_GUIDE = "The steps are in the guide above."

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
    it). A code fence tagged json, a fence or a line that holds an addon key,
    and a line that opens a JSON object end the shown text."""
    lines = (text or "").split("\n")
    for i, line in enumerate(lines):
        bare = line.strip()
        rest = "\n".join(lines[i:])
        if bare.startswith("```"):
            tag = bare[3:].strip().lower()
            if tag == "json" or any(k in rest for k in _ADDON_KEYS):
                return "\n".join(lines[:i]).rstrip()
        elif bare.startswith(('{"', "[{")) or (bare.startswith("{")
                                                and any(k in rest for k in _ADDON_KEYS)):
            return "\n".join(lines[:i]).rstrip()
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
_NAMED = {
    "TAB": "EVENT_TAB", "ENTER": "EVENT_RETURN", "RETURN": "EVENT_RETURN",
    "ESC": "EVENT_ESC", "ESCAPE": "EVENT_ESC", "SPACE": "EVENT_SPACEKEY",
    "SPACEBAR": "EVENT_SPACEKEY", "DELETE": "EVENT_DEL", "DEL": "EVENT_DEL",
    "BACKSPACE": "EVENT_BACKSPACE", "HOME": "EVENT_HOME", "END": "EVENT_END",
    "PAGEUP": "EVENT_PAGEUP", "PAGEDOWN": "EVENT_PAGEDOWN", "CTRL": "EVENT_CTRL",
    "SHIFT": "EVENT_SHIFT", "ALT": "EVENT_ALT", "CMD": "EVENT_OS",
}
_DIGITS = ["ZERO", "ONE", "TWO", "THREE", "FOUR", "FIVE", "SIX", "SEVEN", "EIGHT", "NINE"]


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


def _caps_found(text):
    """(start, end, icons) of each key, key combination and modifier+mouse."""
    found = []
    for m in _COMBO.finditer(text):
        found.append((m.start(), m.end(), [key_icon(k) for k in m.group(1).split("+")]
                      + [key_icon(m.group(2))]))
    for m in _MOD_MOUSE.finditer(text):
        found.append((m.start(), m.end(), [key_icon(k) for k in m.group(1).split("+")]))
    pressed = False
    for pattern in (_PRESS, _THEN):
        for m in pattern.finditer(text):
            if pattern is _THEN and not (pressed or found):
                continue
            pressed = True
            found.append((m.start(1), m.end(1), [key_icon(m.group(1))]))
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
        if re.fullmatch(r"(?:\s*(?:key)?[\s,]*(?:then|or)?\s*)", text[pos:start]):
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


def _step_rows(n, view, width, state="plain"):
    """A step row, then the rest of its text as indented lines."""
    prefix = (3 if n is not None else 0) + (3 if view["kind"] else 0) \
        + 3 * sum(len(group) for group in view["caps"])
    lines = wrap_text(view["text"], max(width - prefix, 10)) if view["text"] else []
    first = lines[0] if lines else ""
    rest = " ".join(lines[1:])
    out = [("step", dict(view, n=n, text=first, state=state))]
    out += [("text", line, "BLANK1") for line in wrap_text(rest, max(width - 3, 10))] if rest else []
    return out


_NUMBERED = re.compile(r"^\s*(\d+)[.)]\s+(.*)$")


def _answer_text_rows(text, width, icon):
    """An answer: its head lines as text, its numbered lines as step rows."""
    shown = strip_addon_block(text)
    head, steps, tail = [], [], []
    for line in shown.split("\n"):
        m = _NUMBERED.match(line)
        if m:
            steps.append([int(m.group(1)), m.group(2)])
        elif steps and line.strip() and not tail:
            steps[-1][1] += " " + line.strip()
        elif steps:
            if line.strip():
                tail.append(line)
        else:
            head.append(line)
    if not steps:
        return _text_rows(shown, width, icon)
    out = _text_rows("\n".join(head).strip(), width, icon) if "".join(head).strip() else []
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


def _entry_rows(entry, width):
    rows = _answer_text_rows(entry.get("text", ""), width,
                             ROLE_ICONS.get(entry.get("role"), "NONE"))
    if entry.get("meta"):
        rows.append(("meta", entry["meta"]))
    return rows


def answer_rows(messages, width, guide=None):
    """The answer box: the newest question as a one-line head with Show me,
    then the answers and errors after it. The answer that started the
    running guide folds to one line: the guide shows its steps."""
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
        if guide is not None and entry.get("guide") and entry.get("guide") == guide.get("id"):
            rows.append(("text", IN_GUIDE, ROLE_ICONS["copilot"]))
            if entry.get("meta"):
                rows.append(("meta", entry["meta"]))
            continue
        rows += _entry_rows(entry, width)
    return rows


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
    if guide is not None:
        out.append(("guide", "{}/{} {}".format(guide["step"], guide["total"], guide["title"])))
        steps = guide.get("steps") or []
        index = guide["step"] - 1
        # The next action first: the current step, then the buttons, then the
        # done steps as one dim line each. Later steps are not shown.
        if 0 <= index < len(steps):
            step = steps[index]
            out += _step_rows(guide["step"], step_view(step.get("text", ""),
                                                       step.get("highlight")),
                              width, "current")
        out.append(("buttons", guide_buttons(guide)))
        for n, step in enumerate(steps[:max(index, 0)], start=1):
            text = _one_line(" ".join(clean_text(step.get("text", "")).split()), width - 6)
            out.append(("step", {"n": n, "kind": "CHECKMARK", "caps": [], "text": text,
                                 "state": "done"}))
    out += answer_rows(view.get("messages") or [], width, guide)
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


def is_subscription(info):
    """True when the session runs on a subscription CLI (no charge per answer)."""
    return ((info or {}).get("backend") or {}).get("access") == "cli"


def details_lines(info, compact_pct, memory, totals):
    """The Details labels under the session drop-down: the full session
    line, Memory and the session totals (no $ on a subscription)."""
    lines = []
    if info is not None:
        lines.append(sm.session_line(info, compact_pct))
    if memory:
        lines.append(memory_line(memory))
    total = sm.totals_line(totals, subscription=is_subscription(info))
    if total:
        lines.append(total)
    return lines
