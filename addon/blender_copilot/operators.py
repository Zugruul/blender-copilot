"""Operators and timers: Ask (Send), Stop, Listen, Settings, Ask here, Ask
Copilot about this, New chat, the sessions (drop-down, +, Clear, the
scripted pick), the guide buttons, Show me, Clear highlight; the timer that
drains core replies and the timer that sends guide progress.

A streamed answer fills one message as its answer_delta lines come; the
final answer replaces the text. With Speak answers on, each full sentence is
spoken as soon as it has streamed, one speech at a time.
"""

import os

import bpy

from . import highlight, prefs
from . import panel_model as pm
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
    voice_items = []  # the Voice drop-down items (Blender needs a kept reference)
    listen = "idle"  # "idle", "starting", "listening" or "transcribing"
    speak_id = None  # the id of the speak request that runs
    sessions = []  # from the last session_list reply
    session = None  # the chosen session id; None: the session of Settings
    streams = {}  # ask id -> the message its answer_delta lines fill
    queued = {}  # ask id -> its position in the session queue
    speech = []  # sentences that wait to be spoken
    speech_ask = None  # the ask whose text feeds the speech
    speech_fed = ""  # the text of that ask fed so far
    speech_rest = ""  # its text after the last full sentence
    speech_owner = None  # the ask of the speech that runs or waits
    muted = set()  # asks whose late text is never spoken (Stop, a newer ask)
    ask_sessions = {}  # ask id -> the session it went to (None: Settings)
    syncing = False  # True while the addon sets the drop-down itself
    session_items = []  # the drop-down items (Blender needs a kept reference)
    local_step = {"key": None, "index": 0}  # the step of an answer without a guide


LISTEN_LINES = pm.LISTEN_LINES
TEXT_NOTHING_HEARD = "Nothing was heard. Press Listen and speak, or type the question."


STATE = _State()


def _client(context):
    command = resolve_command(
        prefs.core_path(context), os.environ, os.path.dirname(os.path.abspath(__file__))
    )
    if STATE.client is None:
        STATE.client = CoreClient(command)
        STATE.client.on_start = on_core_start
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
    return pm.memory_line(memory)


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
    """Stops the speech that runs and drops the sentences that wait (a new
    question, Stop, the toggle turned off)."""
    STATE.speech = []
    STATE.speech_ask = None
    STATE.speech_fed = ""
    STATE.speech_rest = ""
    STATE.speech_owner = None
    if STATE.speak_id is None:
        return
    STATE.speak_id = None
    if STATE.client is not None:
        STATE.client.speak_stop()


def _tts(context):
    """The speech options: the chosen voice, or the default when it is gone."""
    return sm.tts_options(prefs.settings(context), STATE.voices)


def voice_note(context):
    """The note when the chosen voice is gone, else None."""
    return sm.chosen_voice(prefs.settings(context), STATE.voices)[1]


def _speak_next():
    """Speaks the next waiting sentence when no speech runs."""
    if STATE.speak_id is not None or not STATE.speech or STATE.client is None:
        return
    text = STATE.speech.pop(0)
    STATE.speak_id = STATE.client.speak(text, _tts(bpy.context))


def _speech_feed(request_id, text, final=False):
    """Adds the text of an ask (the whole text so far) to the speech: each
    full sentence waits to be spoken; at the end the rest too."""
    if not prefs.settings(bpy.context).get("speak_answers"):
        return
    if request_id in STATE.muted:
        return
    text = pm.speakable(text)
    STATE.speech_owner = request_id
    if STATE.speech_ask != request_id:
        STATE.speech = []
        STATE.speech_ask = request_id
        STATE.speech_fed = ""
        STATE.speech_rest = ""
    new = text[len(STATE.speech_fed):] if text.startswith(STATE.speech_fed) else ""
    STATE.speech_fed = text
    done, STATE.speech_rest = sm.cut_sentences(STATE.speech_rest + new)
    STATE.speech.extend(done)
    if final:
        if STATE.speech_rest.strip():
            STATE.speech.append(STATE.speech_rest.strip())
        STATE.speech_rest = ""
        STATE.speech_ask = None
        STATE.speech_fed = ""
    _speak_next()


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
        _speak_next()


VOICE_REQUESTS = {"status", "voices", "listen_start", "listen_stop", "listen_cancel",
                  "transcribe", "speak", "speak_stop"}


SESSION_REQUESTS = {"configure", "session_open", "session_list", "session_clear",
                    "session_close", "warm", "warm_cancel", "stop", "cli_check"}


def _mute_asks(client):
    """The pending asks and the speech that runs: their late text is never
    spoken (Stop, a new question)."""
    if client is not None:
        STATE.muted.update(client.pending(kinds=("ask",)))
    if STATE.speech_owner is not None:
        STATE.muted.add(STATE.speech_owner)


def _sync_drop_down():
    """Shows the session that asks go to: the chosen one when it is listed,
    else the core's active session, else the placeholder. Blender refuses a
    value that is not in the items, so it is set again after session_list."""
    ids = [item.get("session") for item in STATE.sessions]
    if STATE.session in ids:
        value = STATE.session
    else:
        value = next((item.get("session") for item in STATE.sessions if item.get("active")),
                     ids[0] if ids else "NONE")
    STATE.syncing = True
    try:
        bpy.context.window_manager.copilot_session = value
    except (AttributeError, TypeError, ValueError):
        pass  # The items come with the next session_list.
    finally:
        STATE.syncing = False


def _set_session(session):
    STATE.session = session
    _sync_drop_down()


def _refresh_sessions():
    client = STATE.client
    if client is not None and client.has_feature("sessions"):
        client.session_list()
        _ensure_timer()


def _handle_session(request, reply):
    """A reply to a session request."""
    kind = reply.get("type")
    if kind == "answer" and reply.get("source") == "error":
        client = STATE.client
        # A core without sessions (an old build) does not know these requests.
        quiet = client is None or not client.has_feature("sessions")
        if request != "warm_cancel" and not quiet:
            _note("error", reply.get("text", ""))
    elif kind == "session":
        if request == "session_open" and reply.get("session"):
            _set_session(reply["session"])
        _refresh_sessions()
    elif kind == "sessions":
        STATE.sessions = list(reply.get("sessions") or [])
        _sync_drop_down()
    elif kind == "status":
        # configure checks the CLIs and sends this status line first. Its
        # voice part uses the default voice settings, so only the CLI, access
        # and key parts are taken; the voice part stays from the last real
        # status reply (none yet: "checking…").
        status = dict(STATE.status or {})
        status.update({k: reply[k] for k in ("type", "providers", "cli", "access")
                       if k in reply})
        STATE.status = status
    elif kind in ("session_cleared", "session_closed"):
        _refresh_sessions()
    elif kind == "cli_check":
        label = dict(sm.CLIS.values()).get(reply.get("kind"), reply.get("kind"))
        if reply.get("ok"):
            ttft = reply.get("ttft_ms")
            when = " (first token {:.2f} s)".format(ttft / 1000.0) if ttft else ""
            _note("copilot", "{} check: {}{}".format(label, reply.get("text", "OK"), when))
        else:
            _note("error", "{} check failed: {}".format(label, reply.get("text", "")))


def _stream_delta(request_id, reply):
    STATE.queued.pop(request_id, None)
    entry = STATE.streams.get(request_id)
    if entry is None:
        entry = {"role": "copilot", "text": "", "meta": "", "show_me_tab": None}
        _add(entry)
        STATE.streams[request_id] = entry
    entry["text"] += reply.get("text", "")
    _speech_feed(request_id, entry["text"])


def _answer_text(reply):
    text = reply.get("text", "")
    if not reply.get("stopped"):
        return text
    return "{} [stopped]".format(text.rstrip()) if text.strip() else "Stopped."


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
    if request in SESSION_REQUESTS:
        _handle_session(request, reply)
        return
    kind = reply.get("type", "answer")
    if kind == "answer_delta":
        _stream_delta(event["id"], reply)
        return
    if kind == "queued":
        STATE.queued[event["id"]] = reply.get("position", 1)
        return
    if kind == "reset_done":
        return
    if kind == "guide_step":
        _guide_step(reply)
        return
    STATE.queued.pop(event["id"], None)
    is_error = reply.get("source") == "error"
    plan = plan_highlight(reply.get("highlight"))
    text = _answer_text(reply)
    if plan.get("fallback") and not is_error:
        text = "{}\n{}".format(text, plan["fallback"])
    entry = {
        "role": "error" if is_error else "copilot",
        "text": text,
        "meta": format_usage(reply),
        "show_me_tab": plan["show_me_tab"],
    }
    streamed = STATE.streams.pop(event["id"], None)
    if streamed is not None:
        streamed.update(entry)
    else:
        _add(entry)
    if reply.get("memory"):
        STATE.memory = reply["memory"]
    if reply.get("totals") is not None:
        STATE.totals = reply["totals"]
    if reply.get("guide"):
        _start_guide(reply["guide"])
        # The panel folds this answer while its guide runs: no steps twice.
        (streamed if streamed is not None else entry)["guide"] = reply["guide"].get("id")
    if reply.get("session"):
        _refresh_sessions()
    if reply.get("stopped"):
        STATE.muted.add(event["id"])
        if STATE.speech_owner == event["id"]:
            stop_speaking()
    elif not is_error:
        highlight.apply(reply.get("highlight"))
        _speech_feed(event["id"], reply.get("text", ""), final=True)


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
    speech of the last answer (the late text of older asks stays silent).
    Returns the request id."""
    _mute_asks(client)
    stop_speaking()
    highlight.clear()
    STATE.last_snapshot = snapshot
    llm = sm.llm_field(prefs.settings(context))
    # A core that (re)starts now forgets the chosen session (on_core_start),
    # so the session is read after the start.
    client.ensure_started()
    session = STATE.session
    if session:
        request_id = client.ask(question, snapshot, llm=llm, session=session)
    else:
        request_id = client.ask(question, snapshot, llm=llm)
    STATE.ask_sessions[request_id] = session
    text = shown if shown is not None else question
    STATE.questions[request_id] = text
    _note("you", text)
    _ensure_timer()
    return request_id


def _send(context, question, hover=None, button=None, shown=None):
    """Sends a question with a fresh snapshot. Returns the request id."""
    snapshot = build_snapshot(context, hover=hover, button=button)
    return _ask(context, _client(context), question, snapshot, shown=shown)


def on_core_start(client):
    """Called after each core start: sends the session settings, then opens
    the session of Settings, warmed in the background when Pre-warm is on.
    The session ids of an older core mean nothing to this one."""
    STATE.session = None
    STATE.sessions = []
    STATE.ask_sessions = {}
    _sync_drop_down()
    settings = prefs.settings(bpy.context)
    client.configure(sm.session_settings(settings))
    provider, access, model = sm.session_target(settings)
    client.session_open(provider, access, model, warm=bool(settings.get("prewarm", True)))


def prewarm_tick():
    """bpy.app.timers callback after register: starts the core (which sends
    configure and the warm session_open). Never raises."""
    try:
        if prefs.settings(bpy.context).get("prewarm", True):
            client = _client(bpy.context)
            if client.ensure_started():
                _ensure_timer()
    except Exception as exc:
        print("blender_copilot: pre-warm error: {}".format(exc))
    return None


def settings_changed(backend=False):
    """A session setting changed: send configure; a backend change also
    drops the chosen session, so the next ask goes to the new backend."""
    if backend:
        STATE.session = None
        _sync_drop_down()
    client = STATE.client
    if client is not None and client.is_running():
        client.configure(sm.session_settings(prefs.settings(bpy.context)))
        _ensure_timer()


def session_items(self, context):
    """The items of the session drop-down (WindowManager.copilot_session)."""
    STATE.session_items = sm.session_items(STATE.sessions)
    return STATE.session_items


def session_changed(self, context):
    """The drop-down picked a session: the next asks go to it."""
    if STATE.syncing:
        return
    value = getattr(self, "copilot_session", "NONE")
    STATE.session = None if value in ("", "NONE") else value


def shutdown():
    """Stops the timers and the core (unregister). A warm-up of the chosen
    session is cancelled first."""
    for timer in (_poll, _guide_tick, prewarm_tick):
        if bpy.app.timers.is_registered(timer):
            bpy.app.timers.unregister(timer)
    STATE.timer_running = False
    if STATE.client is not None:
        if STATE.session:
            STATE.client.warm_cancel(STATE.session)
        STATE.client.stop()
        STATE.client = None
    STATE.questions.clear()
    STATE.guide = None
    STATE.listen = "idle"
    STATE.speak_id = None
    STATE.session = None
    STATE.sessions = []
    STATE.streams = {}
    STATE.queued = {}
    STATE.speech = []
    STATE.speech_ask = None
    STATE.speech_owner = None
    STATE.muted = set()
    STATE.ask_sessions = {}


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

    @classmethod
    def description(cls, context, properties):
        return pm.listen_description(STATE.listen)

    def execute(self, context):
        if STATE.listen == "idle":
            stop_speaking()
            settings = prefs.settings(context)
            client = _client(context)
            listen_file = os.path.expanduser(str(settings.get("listen_file") or "").strip())
            if listen_file:
                # Input file mode (demos, tests): the file is the question.
                if not os.path.isfile(listen_file):
                    _note("error", "Listen input file not found: {}".format(listen_file))
                    return {"CANCELLED"}
                client.transcribe(listen_file, sm.stt_options(settings))
                STATE.listen = "transcribing"
                _ensure_timer()
                return {"FINISHED"}
            client.listen_start(sm.stt_options(settings))
            STATE.listen = "starting"
        elif STATE.listen == "listening":
            _client(context).listen_stop()
            STATE.listen = "transcribing"
        else:
            self.report({"INFO"}, LISTEN_LINES[STATE.listen])
            return {"CANCELLED"}
        _ensure_timer()
        return {"FINISHED"}


def _request_status(context, cli=False):
    _client(context).status(sm.stt_options(prefs.settings(context)), cli=cli)
    _ensure_timer()


class COPILOT_OT_settings(bpy.types.Operator):
    """Copilot settings: LLM provider and model, key status, core, voice"""

    bl_idname = "copilot.settings"
    bl_label = "Settings"

    def invoke(self, context, event):
        # The CLIs are checked again: a sign-in after start shows here.
        _request_status(context, cli=True)
        # The Voice drop-down lists the voices the speech engine has now.
        _client(context).voices(sm.tts_options(prefs.settings(context)))
        return context.window_manager.invoke_popup(self, width=480)

    def draw(self, context):
        p = prefs.addon_prefs(context)
        if p is None:
            self.layout.label(text="The addon preferences are not available.", icon="ERROR")
            return
        shown = pm.shown_session(STATE.sessions, STATE.session)
        prefs.draw_settings(self.layout, p, STATE.status, STATE.totals, STATE.voices,
                            sessions=STATE.sessions, subscription=pm.is_subscription(shown))

    def execute(self, context):
        return {"FINISHED"}


class COPILOT_OT_refresh_status(bpy.types.Operator):
    """Check the keys and the voice tools again"""

    bl_idname = "copilot.refresh_status"
    bl_label = "Check again"

    def execute(self, context):
        STATE.status = None
        _request_status(context, cli=True)
        return {"FINISHED"}


class COPILOT_OT_test_voice(bpy.types.Operator):
    """Speak one short sentence with the chosen voice"""

    bl_idname = "copilot.test_voice"
    bl_label = "Test voice"

    def execute(self, context):
        stop_speaking()
        client = STATE.client if STATE.client is not None else _client(context)
        STATE.speak_id = client.speak(sm.TEST_SENTENCE, _tts(context))
        _ensure_timer()
        return {"FINISHED"}


class COPILOT_OT_list_voices(bpy.types.Operator):
    """Read the voice list of the system speech engine again"""

    bl_idname = "copilot.list_voices"
    bl_label = "List voices"

    def execute(self, context):
        _client(context).voices(sm.tts_options(prefs.settings(context)))
        _ensure_timer()
        return {"FINISHED"}


class COPILOT_OT_stop(bpy.types.Operator):
    """Stop the answers that stream or wait, and the speech"""

    bl_idname = "copilot.stop"
    bl_label = "Stop"

    def execute(self, context):
        client = STATE.client
        if client is not None:
            # Only stop and speak_stop: a warm process stays warm.
            _mute_asks(client)
            for request_id in sorted(client.pending(kinds=("ask",))):
                client.stop_ask(request_id)
            _ensure_timer()
        stop_speaking()
        return {"FINISHED"}


def local_index():
    """The step of the newest answer with steps that the steps box shows
    (0 for a new answer)."""
    entry = pm.steps_entry(STATE.messages)
    if entry is None or STATE.local_step.get("key") != id(entry):
        return 0
    return STATE.local_step.get("index", 0)


def _move_local(delta):
    entry = pm.steps_entry(STATE.messages)
    if entry is None:
        return
    total = pm.step_count(STATE.messages)
    index = min(max(local_index() + delta, 0), total - 1)
    STATE.local_step = {"key": id(entry), "index": index}


class COPILOT_OT_step_move(bpy.types.Operator):
    """Go back one step of the answer"""

    bl_idname = "copilot.step_move"
    bl_label = "Step back"

    delta: bpy.props.IntProperty(name="Steps", default=-1)

    def execute(self, context):
        _move_local(self.delta)
        return {"FINISHED"}


class COPILOT_OT_step_next(bpy.types.Operator):
    """Go to the next step of the answer"""

    bl_idname = "copilot.step_next"
    bl_label = "Next step"

    def execute(self, context):
        _move_local(1)
        return {"FINISHED"}


class COPILOT_OT_steps_view_cycle(bpy.types.Operator):
    """Steps: one step, all steps as a list, or both"""

    bl_idname = "copilot.steps_view_cycle"
    bl_label = "Steps view"

    @classmethod
    def description(cls, context, properties):
        p = prefs.addon_prefs(context)
        return pm.steps_view_description(getattr(p, "steps_view", "STEP"))

    def execute(self, context):
        p = prefs.addon_prefs(context)
        if p is not None:
            p.steps_view = pm.next_steps_view(getattr(p, "steps_view", "STEP"))
        return {"FINISHED"}


class COPILOT_OT_stop_speech(bpy.types.Operator):
    """Stop speaking now. Speak answers stays on for the next answers"""

    bl_idname = "copilot.stop_speech"
    bl_label = "Stop speech"

    def execute(self, context):
        stop_speaking()
        return {"FINISHED"}


class COPILOT_OT_clear_session(bpy.types.Operator):
    """Clear the chosen session: forget its turns and start its context again"""

    bl_idname = "copilot.clear_session"
    bl_label = "Clear"

    def execute(self, context):
        client = STATE.client
        _mute_asks(client)
        stop_speaking()
        STATE.messages.clear()
        STATE.streams = {}
        STATE.queued = {}
        STATE.memory = None
        # The asks of this session end with "stopped" in the core; their late
        # replies must not land in the cleared chat.
        cleared = sorted(i for i, s in STATE.ask_sessions.items() if s == STATE.session)
        for request_id in cleared:
            STATE.ask_sessions.pop(request_id, None)
            STATE.questions.pop(request_id, None)
        if client is None:
            return {"FINISHED"}
        if cleared:
            client.drop(cleared)
        if STATE.session:
            client.session_clear(STATE.session)
        else:
            client.reset()
        _ensure_timer()
        return {"FINISHED"}


class COPILOT_OT_new_session(bpy.types.Operator):
    """Open a session for the provider, access and model of Settings (an open
    one for that model is selected)"""

    bl_idname = "copilot.new_session"
    bl_label = "New session"

    def execute(self, context):
        provider, access, model = sm.session_target(prefs.settings(context))
        _client(context).session_open(provider, access, model, warm=True)
        _ensure_timer()
        return {"FINISHED"}


class COPILOT_OT_use_session(bpy.types.Operator):
    """Pick a backend by script, for example the Claude Code subscription:
    bpy.ops.copilot.use_session(provider="anthropic", access="cli", model="haiku")"""

    bl_idname = "copilot.use_session"
    bl_label = "Use session"

    provider: bpy.props.StringProperty(name="Provider", default="anthropic")
    access: bpy.props.StringProperty(name="Access", default="cli")
    model: bpy.props.StringProperty(name="Model", default="")

    def execute(self, context):
        provider = (self.provider or "").strip().lower()
        access = (self.access or "").strip().lower()
        model = (self.model or "").strip()
        if provider not in sm.MODELS or access not in ("auto", "api", "cli"):
            self.report({"WARNING"}, "Unknown provider or access")
            return {"CANCELLED"}
        if access == "cli" and provider not in sm.CLIS:
            self.report({"WARNING"}, "{} has no subscription CLI".format(provider))
            return {"CANCELLED"}
        p = prefs.addon_prefs(context)
        if p is not None:
            p.provider = provider
            if provider in sm.CLIS:
                setattr(p, provider + "_access", access.upper())
            if access == "cli" and model:
                setattr(p, "claude_model" if provider == "anthropic" else "codex_model", model)
            elif model in sm.MODELS[provider]:
                setattr(p, "model_" + provider, model)
        STATE.session = None
        client = _client(context)
        client.configure(sm.session_settings(prefs.settings(context)))
        client.session_open(provider, access, model, warm=True)
        _ensure_timer()
        return {"FINISHED"}


class COPILOT_OT_cli_check(bpy.types.Operator):
    """Check a subscription CLI with one short turn ("Say OK.")"""

    bl_idname = "copilot.cli_check"
    bl_label = "Check"

    kind: bpy.props.StringProperty(name="CLI", default="claude")

    def execute(self, context):
        _client(context).cli_check(self.kind)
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
        STATE.streams = {}
        STATE.queued = {}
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

    @classmethod
    def description(cls, context, properties):
        return pm.show_me_description(getattr(properties, "tab", ""))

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
    COPILOT_OT_test_voice,
    COPILOT_OT_new_chat,
    COPILOT_OT_stop,
    COPILOT_OT_stop_speech,
    COPILOT_OT_step_move,
    COPILOT_OT_step_next,
    COPILOT_OT_steps_view_cycle,
    COPILOT_OT_clear_session,
    COPILOT_OT_new_session,
    COPILOT_OT_use_session,
    COPILOT_OT_cli_check,
    COPILOT_OT_guide_back,
    COPILOT_OT_guide_next,
    COPILOT_OT_guide_done,
    COPILOT_OT_guide_stop,
    COPILOT_OT_show_me,
    COPILOT_OT_clear_highlight,
]
