"""The "Copilot" tab in the 3D Viewport sidebar (N panel)."""

import bpy

from . import operators
from .highlight_target import wrap_text

CHARS_PER_PX = 1 / 7.0
SHOWN_MESSAGES = 6
ROLE_ICONS = {"you": "USER", "copilot": "LIGHT", "error": "ERROR"}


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

        for entry in operators.STATE.messages[-SHOWN_MESSAGES:]:
            box = layout.box()
            col = box.column(align=True)
            icon = ROLE_ICONS.get(entry["role"], "NONE")
            for i, line in enumerate(wrap_text(entry["text"], width)):
                col.label(text=line, icon=icon if i == 0 else "BLANK1")
            if entry["meta"]:
                col.label(text=entry["meta"])
            if entry["show_me_tab"]:
                op = col.operator("copilot.show_me", icon="HIDE_OFF")
                op.tab = entry["show_me_tab"]

        layout.operator("copilot.clear_highlight", icon="X")


CLASSES = [VIEW3D_PT_copilot]
