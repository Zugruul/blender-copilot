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


def toolbar(listen, speak=True):
    """The toolbar buttons, all icon-only; a spacer puts New chat and
    Settings at the right."""
    items = [_button("copilot.listen", LISTEN_BUTTONS.get(listen, "REC"),
                     alert=listen == "listening")]
    if speak:
        items.append(_button("speak_answers", "SPEAKER", kind="prop", toggle=True))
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
    rows = _text_rows(entry.get("text", ""), width, ROLE_ICONS.get(entry.get("role"), "NONE"))
    if entry.get("meta"):
        rows.append(("meta", entry["meta"]))
    return rows


def answer_rows(messages, width):
    """The answer box: the newest question as a one-line head with Show me,
    then the answers and errors after it."""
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
        rows += _entry_rows(entry, width)
    return rows


def rows(view, width):
    """The main panel rows. view: {"listen", "guide", "messages", "asks",
    "speak"}; asks: ("thinking", seconds, id), ("queued", position, id) or
    ("streaming", None, id); any ask puts Stop in place of Send."""
    out = [("toolbar", toolbar(view["listen"], view.get("speak", True)))]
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
        if 0 <= index < len(steps):
            out += _text_rows(steps[index].get("text", ""), width)
        out.append(("buttons", guide_buttons(guide)))
    out += answer_rows(view.get("messages") or [], width)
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
