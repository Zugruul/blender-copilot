"""The "Copilot" tab in the 3D Viewport sidebar (N panel).

Option 06 (icon toolbar) with closed History and Details sub-panels; the
rows come from panel_model, which has no bpy.
"""

import bpy

from . import operators, prefs
from . import panel_model as pm
from .highlight_target import panel_wrap_width, wrap_text

PARENT = "VIEW3D_PT_copilot"
WIDE_CAP_ROOM = 1.6


def _shown_session(state):
    """The session that asks go to: the chosen one, else the active one."""
    for item in state.sessions:
        if item.get("session") == state.session:
            return item
    return next((item for item in state.sessions if item.get("active")), None)


def _asks(state):
    """The pending asks as panel_model wants them."""
    client = state.client
    if client is None:
        return []
    out = []
    for request_id in sorted(client.pending(kinds=("ask",))):
        if request_id in state.queued:
            out.append(("queued", state.queued[request_id], request_id))
        elif request_id in state.streams:
            out.append(("streaming", None, request_id))
        else:
            out.append(("thinking", client.elapsed(request_id) or 0.0, request_id))
    return out


def _button(layout, item, p):
    if item["kind"] == "prop":
        if p is not None:
            layout.prop(p, item["name"], text="", icon=item["icon"],
                        toggle=item.get("toggle", False))
        return
    sub = layout.row(align=True)
    sub.alert = item["alert"]
    sub.enabled = item["enabled"]
    op = sub.operator(item["name"], text="", icon=item["icon"])
    for name, value in (item.get("props") or {}).items():
        setattr(op, name, value)


def _draw_toolbar(layout, items, p):
    """The buttons before the spacer item at the left, the rest at the right.
    No separator_spacer(): in a sidebar panel it breaks the rows after it."""
    line = layout.row()
    left = line.row(align=True)
    left.alignment = "LEFT"
    right = line.row(align=True)
    right.alignment = "RIGHT"
    group = left
    for item in items:
        if item["kind"] == "spacer":
            group = right
        else:
            _button(group, item, p)


def _draw_step(target, step):
    """A step row: number, kind icon, key caps, short text. The current
    guide step sits in its own box; a done step is dim. Returns the column
    that takes the rest of the step text."""
    col = target.box().column(align=True) if step["state"] == "current" else target
    line = col.row(align=True)
    line.alignment = "LEFT"
    line.enabled = step["state"] != "done"
    if step["state"] == "marked":
        line.label(text="", icon="TRIA_RIGHT")
    if step["n"] is not None:
        line.label(text="{}.".format(step["n"]))
    if step["kind"]:
        line.label(text="", icon=step["kind"])
    for i, group in enumerate(step["caps"]):
        if i:
            line.separator(factor=0.6)
        for cap in group:
            line.label(text="", icon=cap)
            if pm.cap_width(cap) > 1:
                # Blender draws this cap wider than its icon slot.
                line.separator(factor=WIDE_CAP_ROOM)
    if step["text"]:
        line.label(text=step["text"])
    return col


def _draw_rows(layout, rows, wm, p):
    target = layout
    step_col = None
    for row in rows:
        kind = row[0]
        if kind != "text" or row[2] != "BLANK1":
            step_col = None if kind != "step" else step_col
        if kind == "toolbar":
            _draw_toolbar(layout, row[1], p)
        elif kind == "input":
            line = layout.row(align=True)
            line.prop(wm, "copilot_question", text="")
            sub = line.row(align=True)
            sub.alert = row[3]
            sub.operator(row[1], text="", icon=row[2])
        elif kind == "line":
            layout.label(text=row[1], icon=row[2])
        elif kind == "guide":
            box = layout.box()
            target = box.column(align=True)
            target.label(text=row[1], icon="INFO")
        elif kind == "buttons":
            _draw_toolbar(box, row[1], p)
            # The done steps come under the buttons, still in the guide box.
            target = box.column(align=True)
        elif kind == "head":
            target = layout.box().column(align=True)
            line = target.row(align=True)
            line.label(text=row[1])
            if row[2]:
                op = line.operator("copilot.show_me", text="", icon="HIDE_OFF")
                op.tab = row[2]
        elif kind == "step":
            step_col = _draw_step(target, row[1])
        elif kind == "text":
            (step_col or target).label(text=row[1], icon=row[2])
        elif kind == "meta":
            target.label(text=row[1])


class VIEW3D_PT_copilot(bpy.types.Panel):
    """The toolbar and the input row on top, then the guide and the newest answer."""

    bl_label = "Copilot"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Copilot"

    def draw(self, context):
        state = operators.STATE
        p = prefs.addon_prefs(context)
        view = {"listen": state.listen, "guide": state.guide, "messages": state.messages,
                "asks": _asks(state), "speak": p is not None,
                "speaking": state.speak_id is not None or bool(state.speech),
                "steps_view": getattr(p, "steps_view", "STEP") if p is not None else "STEP",
                "local_index": operators.local_index()}
        rows = pm.rows(view, panel_wrap_width(context))
        _draw_rows(self.layout, rows, context.window_manager, p)


class VIEW3D_PT_copilot_history(bpy.types.Panel):
    """The messages before the newest question; closed at start."""

    bl_label = ""
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Copilot"
    bl_parent_id = PARENT
    bl_options = {"DEFAULT_CLOSED"}

    @classmethod
    def poll(cls, context):
        return bool(pm.older_messages(operators.STATE.messages))

    def draw_header(self, context):
        self.layout.label(text=pm.history_label(len(pm.older_messages(operators.STATE.messages))))

    def draw(self, context):
        width = panel_wrap_width(context)
        for entry in pm.older_messages(operators.STATE.messages):
            col = self.layout.box().column(align=True)
            _draw_rows(col, pm.history_rows([entry], width), context.window_manager, None)


class VIEW3D_PT_copilot_details(bpy.types.Panel):
    """The session: drop-down, New session, Clear, its status, memory and
    totals; closed at start, with the short status in the header."""

    bl_label = "Details"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Copilot"
    bl_parent_id = PARENT
    bl_options = {"DEFAULT_CLOSED"}

    def draw_header_preset(self, context):
        state = operators.STATE
        self.layout.label(text=pm.status_word(_shown_session(state),
                                              thinking=bool(_asks(state))))

    def draw(self, context):
        layout = self.layout
        state = operators.STATE
        row = layout.row(align=True)
        row.prop(context.window_manager, "copilot_session", text="")
        row.operator("copilot.new_session", text="", icon="ADD")
        row.operator("copilot.clear_session", text="Clear", icon="TRASH")
        p = prefs.addon_prefs(context)
        pct = getattr(p, "compact_pct", None) if p is not None else None
        width = panel_wrap_width(context)
        col = layout.column(align=True)
        for text in pm.details_lines(_shown_session(state), pct, state.memory, state.totals):
            for line in wrap_text(text, width):
                col.label(text=line)


CLASSES = [VIEW3D_PT_copilot, VIEW3D_PT_copilot_history, VIEW3D_PT_copilot_details]
