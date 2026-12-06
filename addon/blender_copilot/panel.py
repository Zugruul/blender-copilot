"""The "Copilot" tab in the 3D Viewport sidebar (N panel)."""

import bpy

from . import operators
from .highlight_target import wrap_text

CHARS_PER_PX = 1 / 7.0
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
    nxt = row.row(align=True)
    nxt.enabled = guide["step"] < guide["total"]
    nxt.operator("copilot.guide_next", icon="TRIA_RIGHT")
    row.operator("copilot.guide_stop", icon="CANCEL")


class VIEW3D_PT_copilot(bpy.types.Panel):
    bl_label = "Copilot"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Copilot"

    def draw(self, context):
        layout = self.layout
        wm = context.window_manager
        row = layout.row(align=True)
        row.prop(wm, "copilot_question", text="")
        row.operator("copilot.ask", text="", icon="PLAY")

        width = max(int(context.region.width * CHARS_PER_PX / context.preferences.view.ui_scale), 20)
        client = operators.STATE.client
        if client is not None:
            for request_id in sorted(client.pending()):
                elapsed = client.elapsed(request_id) or 0.0
                layout.label(text="Thinking… {:.1f} s (#{})".format(elapsed, request_id), icon="TIME")

        if operators.STATE.guide is not None:
            _draw_guide(layout, operators.STATE.guide, width)

        for entry in operators.STATE.messages[-SHOWN_MESSAGES:]:
            box = layout.box()
            col = box.column(align=True)
            _labels(col, entry["text"], width, ROLE_ICONS.get(entry["role"], "NONE"))
            if entry["meta"]:
                col.label(text=entry["meta"])
            if entry["show_me_tab"]:
                op = col.operator("copilot.show_me", icon="HIDE_OFF")
                op.tab = entry["show_me_tab"]

        row = layout.row(align=True)
        if operators.STATE.memory:
            row.label(text=operators.memory_line(operators.STATE.memory))
        row.operator("copilot.new_chat", icon="FILE_NEW")
        row = layout.row(align=True)
        row.operator("copilot.ask_here", icon="QUESTION")
        row.operator("copilot.clear_highlight", icon="X")


CLASSES = [VIEW3D_PT_copilot]
