"""Operators and timers: Ask (Send), Listen, Settings, Ask here, Ask Copilot
about this, New chat, the guide buttons, Show me, Clear highlight; the timer
that drains core replies and the timer that sends guide progress.
"""

import os

import bpy

from . import highlight, prefs
from . import settings_model as sm
from .core_client import CoreClient, resolve_command
from .highlight_target import format_usage, plan_highlight
from .snapshot import area_tuples, build_snapshot, fingerprint, find_hover

POLL_INTERVAL_S = 0.1
GUIDE_INTERVAL_S = 0.5
MAX_MESSAGES = 12

# Default hotkey for Ask here, and the fallback when the default is bound.
# Both are free in Blender 4.5's default keymap; F1 and Shift+F1 are not.
HOTKEY = ("F1", {"alt": True})
HOTKEY_FALLBACK = ("SLASH", {"ctrl": True, "alt": True})


class _State:
    client = None
    # Chat entries: {"role": "you"|"copilot"|"error", "text": str, "meta": str,
    # "show_me_tab": str or None}
    messages = []
    questions = {}  # request id -> question text
    timer_running = False
    guide = None  # {"id", "title", "step", "total", "steps"} from the core
    memory = None  # {"turns", "tokens", "budget"} of the last answer
    last_fingerprint = None  # of the last progress snapshot sent
    last_snapshot = None  # the last snapshot sent with a question
    keymaps = []  # (keymap, keymap item) added by register_keymap()
    status = None  # the last status reply: providers' key state, voice engines
    totals = None  # session totals per provider, from the last LLM answer
    voices = []  # voice names from the last voices reply
    listen = "idle"  # "idle", "starting", "listening" or "transcribing"
    speak_id = None  # the id of the speak request that runs


LISTEN_LINES = {
    "starting": "Starting the microphone…",
    "listening": "Listening… press Stop to send",
    "transcribing": "Transcribing…",
}
TEXT_NOTHING_HEARD = "Nothing was heard. Press Listen and speak, or type the question."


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


def _note(role, text):
    _add({"role": role, "text": text, "meta": "", "show_me_tab": None})


def memory_line(memory):
    """The panel line for the conversation memory."""
    return "Memory: {} turns · {}/{} tokens".format(
        memory.get("turns", 0), memory.get("tokens", 0), memory.get("budget", 0)
    )


def _redraw():
    for window in bpy.context.window_manager.windows:
        screen = window.screen
        if screen is None:
            continue
        for area in screen.areas:
            if area.type in ("VIEW_3D", "PROPERTIES"):
                area.tag_redraw()


def _start_guide(guide):
    STATE.guide = dict(guide)
    STATE.last_fingerprint = None
    if not bpy.app.timers.is_registered(_guide_tick):
        bpy.app.timers.register(_guide_tick, first_interval=GUIDE_INTERVAL_S)


def _guide_step(reply):
    guide = STATE.guide
    if reply.get("stale") or guide is None or reply.get("guide") != guide["id"]:
        return
    if reply.get("done"):
        word = "stopped" if reply.get("cancelled") else "done"
        _note("copilot", "Guide {}: {}".format(word, guide["title"]))
        STATE.guide = None
        highlight.clear()
        return
    guide["step"] = reply.get("step", guide["step"])
    steps = guide.get("steps") or []
    index = guide["step"] - 1
    if 0 <= index < len(steps):
        highlight.apply(steps[index].get("highlight"))


def stop_speaking():
    """Stops the speech that runs (a new question, the toggle turned off)."""
    if STATE.speak_id is None:
        return
    STATE.speak_id = None
    if STATE.client is not None:
        STATE.client.speak_stop()


def _voice_error(request, text):
    """An error for a voice request: listen goes back to idle; a speech error
    turns speech off, so it shows once."""
    if request.startswith("listen") or request == "transcribe":
        STATE.listen = "idle"
    elif request == "speak":
        STATE.speak_id = None
        if prefs.settings(bpy.context).get("speak_answers"):
            prefs.set_speak_answers(bpy.context, False)
            text += " Speak answers is now off."
    _note("error", text)


def _transcript(reply):
    STATE.listen = "idle"
    text = (reply.get("text") or "").strip()
    if not text:
        _note("error", TEXT_NOTHING_HEARD)
        return
    if STATE.client is not None:
        _ask(bpy.context, STATE.client, text, _guide_snapshot())


def _handle_voice(request_id, request, reply):
    """A reply to a voice or status request."""
    kind = reply.get("type")
    if kind == "answer" and reply.get("source") == "error":
        _voice_error(request, reply.get("text", ""))
    elif kind == "status":
        STATE.status = reply
    elif kind == "voices":
        STATE.voices = list(reply.get("voices") or [])
    elif kind == "listening":
        if STATE.listen == "starting":
            STATE.listen = "listening"
    elif kind == "transcript":
        _transcript(reply)
    elif kind == "listen_cancelled":
        STATE.listen = "idle"
    elif kind == "spoken" and STATE.speak_id == request_id:
        STATE.speak_id = None


VOICE_REQUESTS = {"status", "voices", "listen_start", "listen_stop", "listen_cancel",
                  "transcribe", "speak", "speak_stop"}


def _speak_answer(text):
    settings = prefs.settings(bpy.context)
    if settings.get("speak_answers") and STATE.client is not None and text.strip():
        STATE.speak_id = STATE.client.speak(text, sm.tts_options(settings))


def _handle(event):
    STATE.questions.pop(event["id"], None)
    request = event.get("request", "")
    if event["kind"] != "reply":
        if request in VOICE_REQUESTS:
            _voice_error(request, event["text"])
        else:
            _note("error", event["text"])
        return
    reply = event["reply"]
    if request in VOICE_REQUESTS:
        _handle_voice(event["id"], request, reply)
        return
    kind = reply.get("type", "answer")
    if kind == "reset_done":
        return
    if kind == "guide_step":
        _guide_step(reply)
        return
    is_error = reply.get("source") == "error"
    plan = plan_highlight(reply.get("highlight"))
    text = reply.get("text", "")
    if plan.get("fallback") and not is_error:
        text = "{}\n{}".format(text, plan["fallback"])
    _add({
        "role": "error" if is_error else "copilot",
        "text": text,
        "meta": format_usage(reply),
        "show_me_tab": plan["show_me_tab"],
    })
    if reply.get("memory"):
        STATE.memory = reply["memory"]
    if reply.get("totals") is not None:
        STATE.totals = reply["totals"]
    if reply.get("guide"):
        _start_guide(reply["guide"])
    if not is_error:
        highlight.apply(reply.get("highlight"))
        _speak_answer(reply.get("text", ""))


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


def _guide_snapshot():
    """A snapshot from a timer: there may be no context.area or context.screen,
    so the first window's screen is used explicitly."""
    context = bpy.context
    windows = list(getattr(context.window_manager, "windows", None) or ())
    if not windows or windows[0].screen is None:
        return build_snapshot(context)
    window = windows[0]
    with context.temp_override(window=window, screen=window.screen):
        return build_snapshot(bpy.context, screen=window.screen)


def _guide_tick():
    """bpy.app.timers callback while a guide is active: sends progress when the
    checked fields changed. Never raises."""
    guide, client = STATE.guide, STATE.client
    if guide is None or client is None:
        return None
    try:
        snap = _guide_snapshot()
        current = fingerprint(snap)
        if current != STATE.last_fingerprint:
            STATE.last_fingerprint = current
            client.progress(guide["id"], snap)
            _ensure_timer()
    except Exception as exc:
        print("blender_copilot: guide timer error: {}".format(exc))
    return GUIDE_INTERVAL_S


def _ask(context, client, question, snapshot, shown=None):
    """Sends a question with the provider and model from Settings; stops the
    speech of the last answer. Returns the request id."""
    stop_speaking()
    highlight.clear()
    STATE.last_snapshot = snapshot
    llm = sm.llm_field(prefs.settings(context))
    request_id = client.ask(question, snapshot, llm=llm)
    text = shown if shown is not None else question
    STATE.questions[request_id] = text
    _note("you", text)
    _ensure_timer()
    return request_id


def _send(context, question, hover=None, button=None, shown=None):
    """Sends a question with a fresh snapshot. Returns the request id."""
    snapshot = build_snapshot(context, hover=hover, button=button)
    return _ask(context, _client(context), question, snapshot, shown=shown)


def shutdown():
    """Stops the timers and the core (unregister)."""
    for timer in (_poll, _guide_tick):
        if bpy.app.timers.is_registered(timer):
            bpy.app.timers.unregister(timer)
    STATE.timer_running = False
    if STATE.client is not None:
        STATE.client.stop()
        STATE.client = None
    STATE.questions.clear()
    STATE.guide = None
    STATE.listen = "idle"
    STATE.speak_id = None


class COPILOT_OT_ask(bpy.types.Operator):
    """Send the question to the copilot"""

    bl_idname = "copilot.ask"
    bl_label = "Send"

    def execute(self, context):
        wm = context.window_manager
        question = wm.copilot_question.strip()
        if not question:
            self.report({"WARNING"}, "Type a question first")
            return {"CANCELLED"}
        _send(context, question)
        wm.copilot_question = ""
        return {"FINISHED"}


class COPILOT_OT_ask_here(bpy.types.Operator):
    """Ask the copilot about the place under the mouse"""

    bl_idname = "copilot.ask_here"
    bl_label = "Ask Copilot here"

    question: bpy.props.StringProperty(name="Question", default="")
    mouse_x: bpy.props.IntProperty(name="Mouse X", default=-1)
    mouse_y: bpy.props.IntProperty(name="Mouse Y", default=-1)

    def invoke(self, context, event):
        self.mouse_x = event.mouse_x
        self.mouse_y = event.mouse_y
        area = getattr(context, "area", None)
        highlight.STATE.hover_area = area.as_pointer() if area is not None else None
        return context.window_manager.invoke_props_dialog(self, width=360)

    def draw(self, context):
        self.layout.prop(self, "question", text="")

    def execute(self, context):
        hover = None
        if self.mouse_x >= 0 and self.mouse_y >= 0:
            hover = find_hover(area_tuples(getattr(context, "screen", None)),
                               self.mouse_x, self.mouse_y)
        question = self.question.strip() or "what is this"
        _send(context, question, hover=hover)
        return {"FINISHED"}


class COPILOT_OT_explain_button(bpy.types.Operator):
    """Ask the copilot what this button does"""

    bl_idname = "copilot.explain_button"
    bl_label = "Ask Copilot about this"

    operator_id: bpy.props.StringProperty(default="")
    tool_id: bpy.props.StringProperty(default="")
    prop_path: bpy.props.StringProperty(default="")
    label: bpy.props.StringProperty(default="")

    def execute(self, context):
        button = {
            "operator": self.operator_id or None,
            "tool": self.tool_id or None,
            "prop": self.prop_path or None,
            "label": self.label or None,
        }
        if not any(button.values()):
            self.report({"WARNING"}, "Copilot cannot read this button")
            return {"CANCELLED"}
        shown = "About: {}".format(self.label or self.tool_id or self.operator_id
                                   or self.prop_path)
        _send(context, "", button=button, shown=shown)
        return {"FINISHED"}


def draw_button_menu(menu, context):
    """Appended to UI_MT_button_context_menu: "Ask Copilot about this"."""
    from .snapshot import button_info

    info = button_info(getattr(context, "button_operator", None),
                       getattr(context, "button_prop", None),
                       getattr(context, "button_pointer", None))
    if info is None:
        return
    layout = menu.layout
    layout.separator()
    entry = layout.operator("copilot.explain_button", text="Ask Copilot about this",
                            icon="QUESTION")
    entry.operator_id = info["operator"] or ""
    entry.tool_id = info["tool"] or ""
    entry.prop_path = info["prop"] or ""
    entry.label = info["label"] or ""


class COPILOT_OT_listen(bpy.types.Operator):
    """Listen: press, ask the question aloud, press again to send it"""

    bl_idname = "copilot.listen"
    bl_label = "Listen"

    def execute(self, context):
        if STATE.listen == "idle":
            stop_speaking()
            client = _client(context)
            client.listen_start(sm.stt_options(prefs.settings(context)))
            STATE.listen = "starting"
        elif STATE.listen == "listening":
            _client(context).listen_stop()
            STATE.listen = "transcribing"
        else:
            self.report({"INFO"}, LISTEN_LINES[STATE.listen])
            return {"CANCELLED"}
        _ensure_timer()
        return {"FINISHED"}


def _request_status(context):
    _client(context).status(sm.stt_options(prefs.settings(context)))
    _ensure_timer()


class COPILOT_OT_settings(bpy.types.Operator):
    """Copilot settings: LLM provider and model, key status, core, voice"""

    bl_idname = "copilot.settings"
    bl_label = "Settings"

    def invoke(self, context, event):
        _request_status(context)
        return context.window_manager.invoke_popup(self, width=480)

    def draw(self, context):
        p = prefs.addon_prefs(context)
        if p is None:
            self.layout.label(text="The addon preferences are not available.", icon="ERROR")
            return
        prefs.draw_settings(self.layout, p, STATE.status, STATE.totals, STATE.voices)

    def execute(self, context):
        return {"FINISHED"}


class COPILOT_OT_refresh_status(bpy.types.Operator):
    """Check the keys and the voice tools again"""

    bl_idname = "copilot.refresh_status"
    bl_label = "Check again"

    def execute(self, context):
        STATE.status = None
        _request_status(context)
        return {"FINISHED"}


class COPILOT_OT_list_voices(bpy.types.Operator):
    """List the voices of the system speech engine"""

    bl_idname = "copilot.list_voices"
    bl_label = "List voices"

    def execute(self, context):
        _client(context).voices(sm.tts_options(prefs.settings(context)))
        _ensure_timer()
        return {"FINISHED"}


class COPILOT_OT_new_chat(bpy.types.Operator):
    """Forget the conversation and stop the guide"""

    bl_idname = "copilot.new_chat"
    bl_label = "New chat"

    def execute(self, context):
        client = STATE.client
        if client is not None and STATE.listen != "idle":
            client.listen_cancel()
        STATE.listen = "idle"
        stop_speaking()
        STATE.messages.clear()
        STATE.questions.clear()
        STATE.guide = None
        STATE.memory = None
        STATE.last_fingerprint = None
        highlight.clear()
        client = STATE.client
        if client is not None:
            client.drop_pending()
            client.reset()
            _ensure_timer()
        return {"FINISHED"}


def _guide_goto(delta):
    guide, client = STATE.guide, STATE.client
    if guide is None or client is None:
        return {"CANCELLED"}
    step = min(max(guide["step"] + delta, 1), guide["total"])
    client.goto_step(guide["id"], step, _guide_snapshot())
    _ensure_timer()
    return {"FINISHED"}


class COPILOT_OT_guide_back(bpy.types.Operator):
    """Go back one guide step"""

    bl_idname = "copilot.guide_back"
    bl_label = "Back"

    def execute(self, context):
        return _guide_goto(-1)


class COPILOT_OT_guide_next(bpy.types.Operator):
    """Go to the next guide step"""

    bl_idname = "copilot.guide_next"
    bl_label = "Next"

    def execute(self, context):
        return _guide_goto(+1)


class COPILOT_OT_guide_done(bpy.types.Operator):
    """Finish the guide: the last step is done"""

    bl_idname = "copilot.guide_done"
    bl_label = "Done"

    def execute(self, context):
        guide, client = STATE.guide, STATE.client
        if guide is None or client is None:
            return {"CANCELLED"}
        # Step total + 1 tells the core that the last step is done.
        client.goto_step(guide["id"], guide["total"] + 1, _guide_snapshot())
        _ensure_timer()
        return {"FINISHED"}


class COPILOT_OT_guide_stop(bpy.types.Operator):
    """Stop the guide"""

    bl_idname = "copilot.guide_stop"
    bl_label = "Stop guide"

    def execute(self, context):
        guide, client = STATE.guide, STATE.client
        if guide is None or client is None:
            return {"CANCELLED"}
        client.cancel_guide(guide["id"])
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


def choose_hotkey(bound):
    """The Ask-here hotkey: Alt+F1, else Ctrl+Alt+Slash when Alt+F1 is bound.

    bound: a set of (type, ctrl, alt, shift) of the Window keymap items.
    """
    key, mods = HOTKEY
    if (key, False, True, False) in bound:
        return HOTKEY_FALLBACK
    return HOTKEY


def _bound_in_window_keymap(wm):
    bound = set()
    try:
        keymap = wm.keyconfigs.default.keymaps.get("Window")
        for item in getattr(keymap, "keymap_items", None) or ():
            bound.add((item.type, bool(item.ctrl), bool(item.alt), bool(item.shift)))
    except (AttributeError, TypeError):
        pass
    return bound


def register_keymap():
    """Adds the Ask-here hotkey to the addon keyconfig (editable in Preferences)."""
    wm = bpy.context.window_manager
    keyconfig = wm.keyconfigs.addon
    if keyconfig is None:  # Background mode may have no addon keyconfig.
        return
    key, mods = choose_hotkey(_bound_in_window_keymap(wm))
    keymap = keyconfig.keymaps.new(name="Window", space_type="EMPTY")
    item = keymap.keymap_items.new("copilot.ask_here", key, "PRESS", **mods)
    STATE.keymaps.append((keymap, item))


def unregister_keymap():
    for keymap, item in STATE.keymaps:
        try:
            keymap.keymap_items.remove(item)
        except (ReferenceError, RuntimeError):
            pass
    STATE.keymaps = []


def register_menu():
    bpy.types.UI_MT_button_context_menu.append(draw_button_menu)


def unregister_menu():
    bpy.types.UI_MT_button_context_menu.remove(draw_button_menu)


CLASSES = [
    COPILOT_OT_ask,
    COPILOT_OT_ask_here,
    COPILOT_OT_explain_button,
    COPILOT_OT_listen,
    COPILOT_OT_settings,
    COPILOT_OT_refresh_status,
    COPILOT_OT_list_voices,
    COPILOT_OT_new_chat,
    COPILOT_OT_guide_back,
    COPILOT_OT_guide_next,
    COPILOT_OT_guide_done,
    COPILOT_OT_guide_stop,
    COPILOT_OT_show_me,
    COPILOT_OT_clear_highlight,
]
