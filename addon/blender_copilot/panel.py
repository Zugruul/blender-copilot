"""The "Copilot" tab in the 3D Viewport sidebar (N panel)."""

import bpy

from . import operators, prefs
from . import settings_model as sm
from .highlight_target import panel_wrap_width, wrap_text

SHOWN_MESSAGES = 6
ROLE_ICONS = {"you": "USER", "copilot": "LIGHT", "error": "ERROR"}


def _labels(col, text, width, icon="NONE"):
    for i, line in enumerate(wrap_text(text, width)):
        col.label(text=line, icon=icon if i == 0 else "BLANK1")


def _draw_guide(layout, guide, width):
    box = layout.box()
    col = box.column(align=True)
    col.label(text="Step {} of {}: {}".format(guide["step"], guide["total"], guide["title"]),
              icon="INFO")
    steps = guide.get("steps") or []
    index = guide["step"] - 1
    if 0 <= index < len(steps):
        _labels(col, steps[index].get("text", ""), width)
    row = box.row(align=True)
    back = row.row(align=True)
    back.enabled = guide["step"] > 1
    back.operator("copilot.guide_back", icon="TRIA_LEFT")
    if guide["step"] < guide["total"]:
        row.operator("copilot.guide_next", icon="TRIA_RIGHT")
    else:
        # The last step may have no check that ends it: Done ends the guide.
        row.operator("copilot.guide_done", icon="CHECKMARK")
    row.operator("copilot.guide_stop", icon="CANCEL")


LISTEN_BUTTONS = {
    "idle": ("Listen", "REC"),
    "starting": ("Starting", "TIME"),
    "listening": ("Stop", "SNAP_FACE"),
    "transcribing": ("Wait", "TIME"),
}


def _shown_session(state):
    """The session that asks go to: the chosen one, else the active one."""
    for item in state.sessions:
        if item.get("session") == state.session:
            return item
    return next((item for item in state.sessions if item.get("active")), None)


class VIEW3D_PT_copilot(bpy.types.Panel):
    """A chat: the guide and the answers above, the input row at the bottom."""

    bl_label = "Copilot"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Copilot"

    def draw(self, context):
        layout = self.layout
        wm = context.window_manager
        width = panel_wrap_width(context)
        state = operators.STATE

        row = layout.row(align=True)
        row.prop(wm, "copilot_session", text="")
        row.operator("copilot.new_session", text="", icon="ADD")
        row.operator("copilot.clear_session", text="Clear", icon="TRASH")
        info = _shown_session(state)
        if info is not None:
            p = prefs.addon_prefs(context)
            pct = getattr(p, "compact_pct", None) if p is not None else None
            layout.label(text=sm.session_line(info, pct))

        if state.guide is not None:
            _draw_guide(layout, state.guide, width)

        for entry in state.messages[-SHOWN_MESSAGES:]:
            box = layout.box()
            col = box.column(align=True)
            _labels(col, entry["text"], width, ROLE_ICONS.get(entry["role"], "NONE"))
            if entry["meta"]:
                col.label(text=entry["meta"])
            if entry["show_me_tab"]:
                op = col.operator("copilot.show_me", icon="HIDE_OFF")
                op.tab = entry["show_me_tab"]

        client = state.client
        asks = sorted(client.pending(kinds=("ask",))) if client is not None else []
        for request_id in asks:
            if request_id in state.queued:
                layout.label(text=sm.queue_line(state.queued[request_id]), icon="SORTTIME")
            elif request_id not in state.streams:
                elapsed = client.elapsed(request_id) or 0.0
                layout.label(text="Thinking… {:.1f} s (#{})".format(elapsed, request_id),
                             icon="TIME")
        if asks:
            layout.operator("copilot.stop", icon="CANCEL")
        listen_line = operators.LISTEN_LINES.get(state.listen)
        if listen_line:
            layout.label(text=listen_line, icon="REC")

        row = layout.row(align=True)
        row.prop(wm, "copilot_question", text="")
        row.operator("copilot.ask", text="Send", icon="PLAY")
        text, icon = LISTEN_BUTTONS.get(state.listen, LISTEN_BUTTONS["idle"])
        listen = row.row(align=True)
        listen.alert = state.listen == "listening"
        listen.operator("copilot.listen", text=text, icon=icon)
        p = prefs.addon_prefs(context)
        if p is not None:
            row.prop(p, "speak_answers", text="", icon="SPEAKER")

        row = layout.row(align=True)
        row.operator("copilot.settings", text="", icon="PREFERENCES")
        row.operator("copilot.new_chat", icon="FILE_NEW")
        row.operator("copilot.ask_here", text="Ask here", icon="QUESTION")
        row.operator("copilot.clear_highlight", text="", icon="X")
        if state.memory:
            layout.label(text=operators.memory_line(state.memory))
        line = sm.totals_line(state.totals)
        if line:
            layout.label(text=line)


CLASSES = [VIEW3D_PT_copilot]
