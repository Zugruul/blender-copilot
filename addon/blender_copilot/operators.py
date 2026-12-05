"""Operators: Ask, Show me, Clear highlight; the timer that drains core replies."""

import os

import bpy

from . import highlight, prefs
from .core_client import CoreClient, resolve_command
from .highlight_target import format_usage, plan_highlight
from .snapshot import build_snapshot

POLL_INTERVAL_S = 0.1
MAX_MESSAGES = 12


class _State:
    client = None
    # Chat entries: {"role": "you"|"copilot"|"error", "text": str, "meta": str,
    # "show_me_tab": str or None}
    messages = []
    questions = {}  # request id -> question text
    timer_running = False


STATE = _State()


def _client(context):
    command = resolve_command(
        prefs.core_path(context), os.environ, os.path.dirname(os.path.abspath(__file__))
    )
    if STATE.client is None:
        STATE.client = CoreClient(command)
    elif STATE.client.command != command:
        # The Core path changed: restart with the new binary at the next ask.
        STATE.client.stop()
        STATE.client.command = command
    return STATE.client


def _add(entry):
    STATE.messages.append(entry)
    del STATE.messages[:-MAX_MESSAGES]


def _redraw():
    for window in bpy.context.window_manager.windows:
        screen = window.screen
        if screen is None:
            continue
        for area in screen.areas:
            if area.type in ("VIEW_3D", "PROPERTIES"):
                area.tag_redraw()


def _handle(event):
    STATE.questions.pop(event["id"], None)
    if event["kind"] != "reply":
        _add({"role": "error", "text": event["text"], "meta": "", "show_me_tab": None})
        return
    reply = event["reply"]
    is_error = reply.get("source") == "error"
    plan = plan_highlight(reply.get("highlight"))
    _add({
        "role": "error" if is_error else "copilot",
        "text": reply.get("text", ""),
        "meta": format_usage(reply),
        "show_me_tab": plan["show_me_tab"],
    })
    if not is_error:
        highlight.apply(reply.get("highlight"))


def _poll_once(client):
    for event in client.poll():
        # One bad event must not drop the others.
        try:
            _handle(event)
        except Exception as exc:
            print("blender_copilot: reply timer error: {}".format(exc))
    try:
        _redraw()
    except Exception as exc:
        print("blender_copilot: redraw error: {}".format(exc))


def _poll():
    """bpy.app.timers callback: the only place where replies touch bpy.

    It never raises: Blender drops a timer whose callback raises, and the
    panel would then wait forever. It keeps running while requests wait, so
    the 25 s reply timeout in CoreClient.poll() still fires.
    """
    client = STATE.client
    try:
        if client is not None:
            _poll_once(client)
    except Exception as exc:
        print("blender_copilot: reply timer error: {}".format(exc))
    try:
        if client is not None and client.pending():
            return POLL_INTERVAL_S
    except Exception as exc:
        print("blender_copilot: reply timer error: {}".format(exc))
    STATE.timer_running = False
    return None


def _ensure_timer():
    if not STATE.timer_running:
        STATE.timer_running = True
        bpy.app.timers.register(_poll, first_interval=POLL_INTERVAL_S)


def shutdown():
    """Stops the timer and the core (unregister)."""
    if bpy.app.timers.is_registered(_poll):
        bpy.app.timers.unregister(_poll)
    STATE.timer_running = False
    if STATE.client is not None:
        STATE.client.stop()
        STATE.client = None
    STATE.questions.clear()


class COPILOT_OT_ask(bpy.types.Operator):
    """Ask the copilot how to do something"""

    bl_idname = "copilot.ask"
    bl_label = "Ask"

    def execute(self, context):
        wm = context.window_manager
        question = wm.copilot_question.strip()
        if not question:
            self.report({"WARNING"}, "Type a question first")
            return {"CANCELLED"}
        highlight.clear()
        snapshot = build_snapshot(context)
        request_id = _client(context).ask(question, snapshot)
        STATE.questions[request_id] = question
        _add({"role": "you", "text": question, "meta": "", "show_me_tab": None})
        wm.copilot_question = ""
        _ensure_timer()
        return {"FINISHED"}


def _properties_space(context):
    for area in context.screen.areas:
        if area.type == "PROPERTIES":
            return area, area.spaces.active
    return None, None


class COPILOT_OT_show_me(bpy.types.Operator):
    """Switch the Properties editor to the tab the copilot names"""

    bl_idname = "copilot.show_me"
    bl_label = "Show me"

    tab: bpy.props.StringProperty(name="Tab", default="")

    def execute(self, context):
        area, space = _properties_space(context)
        if space is None:
            self.report({"WARNING"}, "No Properties editor in this workspace")
            return {"CANCELLED"}
        try:
            space.context = self.tab
        except TypeError:
            # The tab exists only for some objects (for example MODIFIER needs a mesh).
            self.report({"WARNING"}, "The {} tab is not available for the active object".format(self.tab))
            return {"CANCELLED"}
        area.tag_redraw()
        self.report({"INFO"}, "Copilot switched the Properties editor to the {} tab".format(self.tab))
        return {"FINISHED"}


class COPILOT_OT_clear_highlight(bpy.types.Operator):
    """Remove the copilot highlight and status hint"""

    bl_idname = "copilot.clear_highlight"
    bl_label = "Clear highlight"

    def execute(self, context):
        highlight.clear()
        return {"FINISHED"}


CLASSES = [COPILOT_OT_ask, COPILOT_OT_show_me, COPILOT_OT_clear_highlight]
