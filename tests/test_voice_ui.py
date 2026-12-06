"""The chat panel, Settings, providers, Listen and speech, with mocked Blender modules."""

import importlib
import sys
import types
import unittest
from unittest import mock

import _paths  # noqa: F401

BLENDER_MODULES = [
    "bpy", "blf", "gpu", "bmesh", "bpy_extras", "bpy_extras.view3d_utils",
    "gpu_extras", "gpu_extras.batch",
]
GLUE = ["operators", "highlight", "prefs", "panel"]


class _Base:
    pass


class FakeLayout:
    """Records labels, props and operators in drawing order."""

    def __init__(self, log=None, kwargs=None, boxes=None):
        self.log = [] if log is None else log
        # label text -> the number of the box it is in (None: no box)
        self.boxes = {} if boxes is None else boxes
        self.box_id = None
        # name -> the keyword arguments of its prop() or operator() call
        self.kwargs = {} if kwargs is None else kwargs
        self.enabled = True
        self.alert = False
        self.alignment = "EXPAND"

    def _child(self, *args, **kwargs):
        child = FakeLayout(self.log, self.kwargs, self.boxes)
        # A nested row sits where its parent row puts it.
        child.alignment = self.alignment
        child.box_id = self.box_id
        return child

    row = column = split = _child

    def box(self):
        child = self._child()
        self.boxes.setdefault("_count", 0)
        self.boxes["_count"] += 1
        child.box_id = self.boxes["_count"]
        return child

    def label(self, text="", icon="NONE"):
        self.log.append(("label", text))
        if icon != "NONE":
            self.log.append(("icon", icon))
        self.boxes.setdefault(text, self.box_id)

    def prop(self, data, name, **kwargs):
        self.log.append(("prop", name))
        self.kwargs[name] = dict(kwargs, alert=self.alert, enabled=self.enabled,
                                 alignment=self.alignment)

    def operator(self, idname, **kwargs):
        self.log.append(("operator", idname))
        self.kwargs[idname] = dict(kwargs, alert=self.alert, enabled=self.enabled,
                                   alignment=self.alignment)
        return types.SimpleNamespace()

    def separator(self, **kwargs):
        self.log.append(("separator", kwargs.get("factor", 1.0)))

    def separator_spacer(self):
        self.log.append(("spacer", ""))

    def kinds(self, kind):
        return [v for k, v in self.log if k == kind]


class VoiceUiTest(unittest.TestCase):
    def setUp(self):
        mods = {name: mock.MagicMock() for name in BLENDER_MODULES}
        bpy = mods["bpy"]
        bpy.types.Operator = _Base
        bpy.types.Panel = _Base
        bpy.types.AddonPreferences = _Base
        bpy.app.timers.is_registered.return_value = False
        bpy.context.window_manager.windows = []
        self.bpy = bpy
        patcher = mock.patch.dict(sys.modules, mods)
        patcher.start()
        self.addCleanup(patcher.stop)
        package = sys.modules.get("blender_copilot")
        for name in GLUE:
            sys.modules.pop("blender_copilot." + name, None)
            # "from . import prefs" reads the package attribute first.
            if package is not None and hasattr(package, name):
                delattr(package, name)
        self.ops = importlib.import_module("blender_copilot.operators")
        self.prefs = importlib.import_module("blender_copilot.prefs")
        self.panel = importlib.import_module("blender_copilot.panel")
        self.sm = importlib.import_module("blender_copilot.settings_model")
        self.settings = dict(self.sm.DEFAULTS)
        patch = mock.patch.object(self.prefs, "settings", side_effect=lambda c: self.settings)
        patch.start()
        self.addCleanup(patch.stop)
        self.client = mock.MagicMock()
        self.client.pending.return_value = {}
        self.client.ask.return_value = 11
        self.client.speak.return_value = 21
        self.client.listen_start.return_value = 31
        self.client.listen_stop.return_value = 32
        self.ops.STATE.client = self.client
        self.addCleanup(self._reset)

    def _reset(self):
        s = self.ops.STATE
        s.client = None
        s.messages = []
        s.questions = {}
        s.timer_running = False
        s.guide = None
        s.memory = None
        s.status = None
        s.totals = None
        s.voices = []
        s.listen = "idle"
        s.speak_id = None

    def _reply(self, request_id, request, **reply):
        return {"kind": "reply", "id": request_id, "request": request, "reply": reply}

    def _answer(self, request_id=11, text="Press E.", **extra):
        reply = {"type": "answer", "source": "router", "text": text,
                 "highlight": {"kind": "none"}, "usage": {"latency_ms": 0.1, "cost_usd": 0.0}}
        reply.update(extra)
        return {"kind": "reply", "id": request_id, "request": "ask", "reply": reply}

    # -- providers -------------------------------------------------------------

    def test_a_question_carries_the_provider_and_model(self):
        self.settings.update(provider="openai", model_openai="gpt-6.1-terra")
        with mock.patch.object(self.ops, "_client", return_value=self.client), \
                mock.patch.object(self.ops, "build_snapshot", return_value={"mode": "OBJECT"}):
            self.ops._send(mock.MagicMock(), "how do I make a donut")
        self.client.ask.assert_called_once_with(
            "how do I make a donut", {"mode": "OBJECT"},
            llm={"provider": "openai", "model": "gpt-6.1-terra", "access": "auto"})

    def test_status_and_totals_are_kept(self):
        status = {"type": "status", "providers": [], "stt": {"ready": False},
                  "tts": {"ready": True}}
        self.ops._handle(self._reply(5, "status", **status))
        self.assertEqual(self.ops.STATE.status["tts"], {"ready": True})
        totals = [{"provider": "xai", "answers": 1, "cost_usd": 0.001, "latency_ms": 700.0}]
        self.ops._handle(self._answer(totals=totals))
        self.assertEqual(self.ops.STATE.totals, totals)
        self.assertEqual(self.ops.STATE.messages, [{"role": "copilot", "text": "Press E.",
                                                    "meta": mock.ANY, "show_me_tab": None}])

    def test_settings_show_pickers_and_key_status_without_a_key_field(self):
        status = {"providers": [
            {"id": p, "label": label, "env_var": var, "key": False}
            for p, label, var in self.sm.PROVIDERS],
            "stt": {"ready": False, "engine": "whisper.cpp", "problem": "ffmpeg was not found."},
            "tts": {"ready": True, "engine": "Windows SAPI"}}
        prefs_obj = types.SimpleNamespace(**self.sm.DEFAULTS)
        layout = FakeLayout()
        self.prefs.draw_settings(layout, prefs_obj, status, None)
        props = layout.kinds("prop")
        labels = layout.kinds("label")
        for name in ("provider", "model_xai", "core_path", "stt_model", "mic_device",
                     "speak_answers", "tts_voice_pick", "tts_rate"):
            self.assertIn(name, props)
        self.assertNotIn("model_openai", props, "only the chosen provider's models show")
        self.assertFalse([p for p in props if "key" in p.lower()], props)
        for _, label, var in self.sm.PROVIDERS:
            self.assertIn("{}: key not set ({})".format(label, var), labels)
        self.assertTrue(any('setx XAI_API_KEY "<your key>"' in t for t in labels), labels)
        self.assertIn("Voice input: ffmpeg was not found.", labels)
        self.assertIn("Voice output: ready (Windows SAPI)", labels)
        self.assertIn("copilot.refresh_status", layout.kinds("operator"))

    def test_the_settings_operator_asks_for_the_status(self):
        context = mock.MagicMock()
        op = self.ops.COPILOT_OT_settings()
        with mock.patch.object(self.ops, "_client", return_value=self.client):
            op.invoke(context, None)
        self.client.status.assert_called_once_with(self.sm.stt_options(self.settings), cli=True)
        context.window_manager.invoke_popup.assert_called_once()

    # -- chat layout -----------------------------------------------------------

    def _draw(self, cls=None):
        layout = FakeLayout()
        panel = (cls or self.panel.VIEW3D_PT_copilot)()
        panel.layout = layout
        with mock.patch.object(self.prefs, "addon_prefs",
                               return_value=types.SimpleNamespace(**self.sm.DEFAULTS)), \
                mock.patch.object(self.panel, "panel_wrap_width", return_value=40):
            panel.draw(mock.MagicMock())
        return layout

    def test_the_panel_is_toolbar_input_then_the_answer(self):
        self.ops.STATE.messages = [{"role": "copilot", "text": "Press E.", "meta": "",
                                    "show_me_tab": None}]
        self.ops.STATE.listen = "listening"
        layout = self._draw()
        flat = [v for _, v in layout.log]
        order = [flat.index(x) for x in ("copilot.listen", "speak_answers",
                                         "copilot.ask_here", "copilot.clear_highlight",
                                         "copilot.new_chat", "copilot.settings",
                                         "Listening… press Stop to send",
                                         "copilot_question", "copilot.ask", "Press E.")]
        self.assertEqual(order, sorted(order), flat)
        kw = layout.kwargs
        self.assertEqual(kw["copilot.clear_highlight"]["icon"], "HIDE_ON")
        self.assertEqual(kw["copilot.new_chat"]["icon"], "FILE_NEW")
        self.assertEqual(kw["copilot.listen"]["icon"], "SNAP_FACE")
        self.assertTrue(kw["copilot.listen"]["alert"])
        for name in ("copilot.listen", "copilot.ask_here", "copilot.clear_highlight",
                     "copilot.new_chat", "copilot.settings", "copilot.ask"):
            self.assertEqual(kw[name]["text"], "", name)

    def test_the_toolbar_puts_new_chat_and_settings_right_without_a_spacer(self):
        # In a sidebar panel separator_spacer() breaks the rows after it
        # (Windows check, 150 %): the input row lost its Send button.
        layout = self._draw()
        self.assertNotIn("spacer", [k for k, _ in layout.log])
        self.assertEqual(layout.kwargs["copilot.new_chat"]["alignment"], "RIGHT")
        self.assertEqual(layout.kwargs["copilot.settings"]["alignment"], "RIGHT")
        self.assertEqual(layout.kwargs["copilot.listen"]["alignment"], "LEFT")

    def test_the_toolbar_draws_the_speak_toggle(self):
        kw = self._draw().kwargs["speak_answers"]
        self.assertEqual((kw["text"], kw["icon"], kw["toggle"]), ("", "SPEAKER", True))

    def test_a_running_ask_puts_stop_in_place_of_send(self):
        self.client.pending.return_value = {11: 0.0}
        self.client.elapsed.return_value = 3.4
        layout = self._draw()
        ops = layout.kinds("operator")
        self.assertIn("copilot.stop", ops)
        self.assertNotIn("copilot.ask", ops)
        self.assertIn("Thinking… 3.4 s (#11)", layout.kinds("label"))
        self.assertTrue(layout.kwargs["copilot.stop"]["alert"])

    def test_the_main_panel_has_no_session_details(self):
        self.ops.STATE.memory = {"turns": 1, "tokens": 2, "budget": 3}
        layout = self._draw()
        self.assertNotIn("copilot_session", layout.kinds("prop"))
        self.assertNotIn("copilot.new_session", layout.kinds("operator"))
        self.assertFalse([t for t in layout.kinds("label") if t.startswith("Memory")])

    def test_the_details_sub_panel_holds_the_session_controls(self):
        self.ops.STATE.memory = {"turns": 1, "tokens": 2, "budget": 3}
        cls = self.panel.VIEW3D_PT_copilot_details
        self.assertEqual(cls.bl_parent_id, "VIEW3D_PT_copilot")
        self.assertIn("DEFAULT_CLOSED", cls.bl_options)
        layout = self._draw(cls)
        self.assertIn("copilot_session", layout.kinds("prop"))
        self.assertEqual(layout.kwargs["copilot.new_session"]["icon"], "ADD")
        self.assertEqual(layout.kwargs["copilot.clear_session"]["icon"], "TRASH")
        self.assertIn("Memory: 1 turns · 2/3 tokens", layout.kinds("label"))

    def test_the_details_header_shows_the_status_word(self):
        self.ops.STATE.session = "s1"
        self.ops.STATE.sessions = [{"session": "s1", "state": "dead", "turns": 0}]
        layout = FakeLayout()
        panel = self.panel.VIEW3D_PT_copilot_details()
        panel.layout = layout
        panel.draw_header_preset(mock.MagicMock())
        self.assertEqual(layout.kinds("label"), ["Starts on the next question"])

    def test_the_history_sub_panel_holds_older_messages(self):
        self.ops.STATE.messages = [
            {"role": "you", "text": "old q", "meta": "", "show_me_tab": None},
            {"role": "copilot", "text": "old a", "meta": "", "show_me_tab": None},
            {"role": "you", "text": "new q", "meta": "", "show_me_tab": None},
            {"role": "copilot", "text": "new a", "meta": "", "show_me_tab": None}]
        cls = self.panel.VIEW3D_PT_copilot_history
        self.assertEqual(cls.bl_parent_id, "VIEW3D_PT_copilot")
        self.assertIn("DEFAULT_CLOSED", cls.bl_options)
        self.assertTrue(cls.poll(mock.MagicMock()))
        main = self._draw().kinds("label")
        self.assertNotIn("old a", main)
        self.assertIn("new a", main)
        history = self._draw(cls).kinds("label")
        self.assertIn("old a", history)
        self.assertNotIn("new a", history)
        header = FakeLayout()
        panel = cls()
        panel.layout = header
        panel.draw_header(mock.MagicMock())
        self.assertEqual(header.kinds("label"), ["History (2)"])

    def test_the_sub_panels_register_after_the_main_panel(self):
        names = [c.__name__ for c in self.panel.CLASSES]
        self.assertEqual(names, ["VIEW3D_PT_copilot", "VIEW3D_PT_copilot_history",
                                 "VIEW3D_PT_copilot_details"])

    # -- tooltips --------------------------------------------------------------

    def test_each_drawn_operator_has_a_tooltip(self):
        drawn = ["listen", "ask_here", "clear_highlight", "new_chat", "settings", "ask",
                 "stop", "guide_back", "guide_next", "guide_done", "guide_stop", "show_me",
                 "new_session", "clear_session"]
        by_id = {getattr(c, "bl_idname", None): c for c in self.ops.CLASSES}
        for name in drawn:
            cls = by_id["copilot." + name]
            self.assertTrue((cls.__doc__ or "").strip(), name)
        speak = [c.kwargs for c in self.bpy.props.BoolProperty.call_args_list
                 if c.kwargs.get("name") == "Speak answers"]
        self.assertTrue(speak and speak[0].get("description"), speak)

    def test_stop_speech_stops_at_once_and_keeps_the_toggle(self):
        self.settings.update(speak_answers=True)
        self.ops.STATE.speak_id = 21
        self.ops.STATE.speech = ["Then press E."]
        layout = self._draw()
        self.assertIn("copilot.stop_speech", layout.kinds("operator"))
        cls = self.ops.COPILOT_OT_stop_speech
        self.assertTrue((cls.__doc__ or "").strip())
        self.assertIn(cls, self.ops.CLASSES)
        self.assertEqual(cls().execute(mock.MagicMock()), {"FINISHED"})
        self.client.speak_stop.assert_called_once_with()
        self.assertIsNone(self.ops.STATE.speak_id)
        self.assertEqual(self.ops.STATE.speech, [])
        self.assertTrue(self.settings["speak_answers"])
        self.assertNotIn("copilot.stop_speech", self._draw().kinds("operator"))

    def test_streamed_json_is_never_spoken(self):
        self.settings.update(speak_answers=True)
        self.ops._speech_feed(11, 'Press E.\n```json\n{"highlight": {"kind": "none"}}\n```',
                              final=True)
        spoken = [c.args[0] for c in self.client.speak.call_args_list] + self.ops.STATE.speech
        self.assertEqual(spoken, ["Press E."])

    def test_an_answer_that_starts_a_guide_names_it(self):
        guide = {"id": "g7", "title": "q", "step": 1, "total": 2,
                 "steps": [{"text": "Press Tab."}, {"text": "Press 3."}]}
        with mock.patch.object(self.ops, "_guide_snapshot", return_value={}):
            self.ops._handle(self._answer(text="1. Press Tab.\n2. Press 3.", guide=guide))
        self.assertEqual(self.ops.STATE.messages[-1]["guide"], "g7")

    def test_local_steps_move_with_back_and_next_and_reset_for_a_new_answer(self):
        text = "1. Press Tab.\n2. Press 3.\n3. Click a face."
        self.ops.STATE.messages = [{"role": "you", "text": "q", "meta": "", "show_me_tab": None},
                                   {"role": "copilot", "text": text, "meta": "",
                                    "show_me_tab": None}]
        step = self.ops.COPILOT_OT_step_move
        nxt = self.ops.COPILOT_OT_step_next
        for cls in (step, nxt):
            self.assertTrue((cls.__doc__ or "").strip())
            self.assertIn(cls, self.ops.CLASSES)
        nxt().execute(mock.MagicMock())
        nxt().execute(mock.MagicMock())
        nxt().execute(mock.MagicMock())
        self.assertEqual(self.ops.local_index(), 2)
        op = step()
        op.delta = -1
        op.execute(mock.MagicMock())
        self.assertEqual(self.ops.local_index(), 1)
        self.ops.STATE.messages.append({"role": "copilot", "text": "1. a\n2. b", "meta": "",
                                        "show_me_tab": None})
        self.assertEqual(self.ops.local_index(), 0)
        layout = self._draw()
        self.assertIn("copilot.step_next", layout.kinds("operator"))
        self.assertIn("copilot.steps_view_cycle", layout.kinds("operator"))

    def test_a_new_answer_opens_on_step_one_also_at_a_reused_address(self):
        # Review 1 finding 4: the step was keyed by id() of the answer dict.
        answer = {"role": "copilot", "text": "1. a\n2. b\n3. c\n4. d", "meta": "",
                  "show_me_tab": None}
        self.ops.STATE.messages = [{"role": "you", "text": "q", "meta": "",
                                    "show_me_tab": None}, answer]
        for _ in range(3):
            self.ops.COPILOT_OT_step_next().execute(mock.MagicMock())
        self.assertEqual(self.ops.local_index(), 3)
        with mock.patch.object(self.ops, "_client", return_value=self.client):
            self.ops.COPILOT_OT_new_chat().execute(mock.MagicMock())
        # The same dict object (same id) now holds a new answer.
        answer.clear()
        answer.update({"role": "copilot", "text": "1. e\n2. f", "meta": "", "show_me_tab": None})
        self.ops.STATE.messages[:] = [{"role": "you", "text": "q2", "meta": "",
                                       "show_me_tab": None}, answer]
        self.assertEqual(self.ops.local_index(), 0)

    def test_the_steps_view_cycles_in_the_preferences_with_step_first(self):
        calls = [c.kwargs for c in self.bpy.props.EnumProperty.call_args_list
                 if c.kwargs.get("name") == "Steps view"]
        self.assertTrue(calls, calls)
        self.assertEqual(calls[0]["default"], "STEP")
        self.assertEqual([i[0] for i in calls[0]["items"]], ["STEP", "LIST", "BOTH"])
        self.assertEqual(self.sm.DEFAULTS["steps_view"], "STEP")
        cls = self.ops.COPILOT_OT_steps_view_cycle
        self.assertIn(cls, self.ops.CLASSES)
        p = types.SimpleNamespace(steps_view="STEP")
        with mock.patch.object(self.prefs, "addon_prefs", return_value=p):
            self.assertEqual(cls.description(mock.MagicMock(), None),
                             "Steps: show all steps as a list")
            cls().execute(mock.MagicMock())
            self.assertEqual(p.steps_view, "LIST")
            cls().execute(mock.MagicMock())
            cls().execute(mock.MagicMock())
        self.assertEqual(p.steps_view, "STEP")

    def test_a_wide_key_cap_gets_room_before_the_next_cap(self):
        self.ops.STATE.messages = [
            {"role": "you", "text": "q", "meta": "", "show_me_tab": None},
            {"role": "copilot", "text": "1. Press Alt+A.\n2. Press E.", "meta": "",
             "show_me_tab": None}]
        log = self._draw().log
        alt = log.index(("icon", "EVENT_ALT"))
        self.assertEqual(log[alt + 1][0], "separator")
        self.assertEqual(log[alt + 3], ("icon", "EVENT_A"))

    def test_caps_of_a_combo_never_overlap(self):
        # Feedback 5: each text cap (Alt, Ctrl) gets room; a glyph cap (Shift) fits its slot.
        for combo, wide in (("Alt+A", ["EVENT_ALT"]), ("Ctrl+Shift+Z", ["EVENT_CTRL"]),
                            ("Shift+D", [])):
            self.ops.STATE.messages = [
                {"role": "you", "text": "q", "meta": "", "show_me_tab": None},
                {"role": "copilot", "text": "1. Press {}.\n2. Press E.".format(combo),
                 "meta": "", "show_me_tab": None}]
            log = self._draw().log
            caps = [i for i, (k, v) in enumerate(log) if k == "icon" and v.startswith("EVENT_")
                    and v != "EVENT_E"]
            self.assertEqual(len(caps), len(combo.split("+")), combo)
            for i in caps:
                room = log[i + 1][0] == "separator"
                self.assertEqual(room, log[i][1] in wide, (combo, log[i][1]))

    def test_settings_show_no_dollar_for_a_subscription_session(self):
        self.ops.STATE.session = "s2"
        self.ops.STATE.sessions = [
            {"session": "s1", "state": "dead", "backend": {"provider": "xai", "access": "api"}},
            {"session": "s2", "state": "ready", "active": True,
             "backend": {"provider": "anthropic", "access": "cli"}}]
        self.ops.STATE.totals = [{"provider": "anthropic", "access": "cli", "answers": 1,
                                  "cost_usd": 0.0012, "latency_ms": 6654.0}]
        layout = FakeLayout()
        op = self.ops.COPILOT_OT_settings()
        op.layout = layout
        with mock.patch.object(self.prefs, "addon_prefs",
                               return_value=types.SimpleNamespace(**self.sm.DEFAULTS)):
            op.draw(mock.MagicMock())
        totals = [t for t in layout.kinds("label") if t.startswith("Session: ")]
        self.assertTrue(totals, layout.kinds("label"))
        self.assertFalse([t for t in totals if "$" in t], totals)
        self.assertIs(self.panel.pm.shown_session(self.ops.STATE.sessions, "s2"),
                      self.ops.STATE.sessions[1])

    def test_the_listen_tooltip_says_the_state(self):
        texts = set()
        for listen in ("idle", "starting", "listening", "transcribing"):
            self.ops.STATE.listen = listen
            texts.add(self.ops.COPILOT_OT_listen.description(mock.MagicMock(), None))
        self.assertEqual(len(texts), 4)
        self.ops.STATE.listen = "idle"
        self.assertEqual(self.ops.COPILOT_OT_listen.description(mock.MagicMock(), None),
                         "Listen: ask by voice")

    def test_the_show_me_tooltip_names_the_tab(self):
        props = types.SimpleNamespace(tab="MATERIAL")
        self.assertEqual(self.ops.COPILOT_OT_show_me.description(mock.MagicMock(), props),
                         "Show me: open the Material tab")

    # -- listen ------------------------------------------------------------------

    def test_listen_toggles_start_then_stop(self):
        op = self.ops.COPILOT_OT_listen()
        context = mock.MagicMock()
        with mock.patch.object(self.ops, "_client", return_value=self.client):
            self.assertEqual(op.execute(context), {"FINISHED"})
            self.client.listen_start.assert_called_once_with(self.sm.stt_options(self.settings))
            self.assertEqual(self.ops.STATE.listen, "starting")
            self.ops._handle(self._reply(31, "listen_start", type="listening", id=31))
            self.assertEqual(self.ops.STATE.listen, "listening")
            op.execute(context)
            self.client.listen_stop.assert_called_once_with()
            self.assertEqual(self.ops.STATE.listen, "transcribing")

    def test_a_transcript_is_sent_as_a_question(self):
        self.ops.STATE.listen = "transcribing"
        with mock.patch.object(self.ops, "_guide_snapshot", return_value={"mode": "OBJECT"}):
            self.ops._handle(self._reply(32, "listen_stop", type="transcript",
                                         text="how do I bevel", latency_ms=200.0))
        self.assertEqual(self.ops.STATE.listen, "idle")
        self.assertEqual(self.client.ask.call_args[0][:2], ("how do I bevel", {"mode": "OBJECT"}))
        self.assertEqual(self.ops.STATE.messages[-1]["text"], "how do I bevel")
        self.assertEqual(self.ops.STATE.messages[-1]["role"], "you")

    def test_an_empty_transcript_says_nothing_was_heard(self):
        self.ops.STATE.listen = "transcribing"
        self.ops._handle(self._reply(32, "listen_stop", type="transcript", text="",
                                     latency_ms=1.0))
        self.client.ask.assert_not_called()
        self.assertIn("Nothing was heard", self.ops.STATE.messages[-1]["text"])

    def test_a_listen_error_shows_its_text_and_resets_listen(self):
        self.ops.STATE.listen = "starting"
        text = "Voice input is not ready: ffmpeg was not found. You can still type."
        self.ops._handle(self._reply(31, "listen_start", type="answer", source="error",
                                     code="stt_unavailable", text=text,
                                     highlight={"kind": "none"}, usage={}))
        self.assertEqual(self.ops.STATE.listen, "idle")
        self.assertEqual(self.ops.STATE.messages[-1], {"role": "error", "text": text,
                                                       "meta": "", "show_me_tab": None})

    # -- speech --------------------------------------------------------------------

    def test_answers_are_spoken_only_with_the_toggle_on(self):
        self.ops._handle(self._answer())
        self.client.speak.assert_not_called()
        self.settings.update(speak_answers=True, tts_rate=2)
        self.ops._handle(self._answer(12, text="Press **E**."))
        self.client.speak.assert_called_once_with("Press **E**.", {"rate": 2})
        self.assertEqual(self.ops.STATE.speak_id, 21)
        self.ops._handle(self._reply(21, "speak", type="spoken", cancelled=False))
        self.assertIsNone(self.ops.STATE.speak_id)

    def test_error_answers_are_not_spoken(self):
        self.settings.update(speak_answers=True)
        self.ops._handle(self._answer(source="error", text="No API key"))
        self.client.speak.assert_not_called()

    def test_a_new_question_stops_the_speech(self):
        self.ops.STATE.speak_id = 21
        with mock.patch.object(self.ops, "_client", return_value=self.client), \
                mock.patch.object(self.ops, "build_snapshot", return_value={}):
            self.ops._send(mock.MagicMock(), "next")
        self.client.speak_stop.assert_called_once_with()
        self.assertIsNone(self.ops.STATE.speak_id)

    def test_turning_the_toggle_off_stops_the_speech(self):
        self.ops.STATE.speak_id = 21
        self.ops.stop_speaking()
        self.client.speak_stop.assert_called_once_with()
        self.assertIsNone(self.ops.STATE.speak_id)

    def test_a_speech_error_is_shown_once_and_turns_speech_off(self):
        self.settings.update(speak_answers=True)
        self.ops.STATE.speak_id = 21
        with mock.patch.object(self.prefs, "set_speak_answers") as set_speak:
            self.ops._handle(self._reply(21, "speak", type="answer", source="error",
                                         code="tts_unavailable",
                                         text="Speech output is not ready: espeak-ng was not "
                                              "found. Answers still show as text.",
                                         highlight={"kind": "none"}, usage={}))
        set_speak.assert_called_once_with(mock.ANY, False)
        self.assertIsNone(self.ops.STATE.speak_id)
        self.assertEqual(self.ops.STATE.messages[-1]["role"], "error")

    def test_new_chat_cancels_listen_and_speech(self):
        self.ops.STATE.listen = "listening"
        self.ops.STATE.speak_id = 21
        self.ops.COPILOT_OT_new_chat().execute(mock.MagicMock())
        self.client.listen_cancel.assert_called_once_with()
        self.client.speak_stop.assert_called_once_with()
        self.assertEqual(self.ops.STATE.listen, "idle")

    def test_the_voices_reply_fills_the_list(self):
        self.ops._handle(self._reply(40, "voices", type="voices", voices=["Zira", "David"]))
        self.assertEqual(self.ops.STATE.voices, ["Zira", "David"])

    # -- voice choice (feedback 6) ----------------------------------------------

    def test_the_voice_is_a_drop_down_with_system_default_first(self):
        calls = [c.kwargs for c in self.bpy.props.EnumProperty.call_args_list
                 if c.kwargs.get("name") == "Voice"]
        self.assertTrue(calls, calls)
        kw = calls[0]
        self.assertTrue(callable(kw["items"]) and kw.get("get") and kw.get("set"))
        self.ops.STATE.voices = ["Zira", "David"]
        p = types.SimpleNamespace(tts_voice="")
        items = kw["items"](p, None)
        self.assertEqual([i[0] for i in items], [self.sm.VOICE_DEFAULT, "Zira", "David"])
        self.assertEqual(kw["get"](p), 0)
        kw["set"](p, 2)
        self.assertEqual(p.tts_voice, "David")
        self.assertEqual(kw["get"](p), 2)
        kw["set"](p, 0)
        self.assertEqual(p.tts_voice, "")

    def test_the_kept_voice_items_are_not_replaced_by_get_set_or_an_equal_list(self):
        # Review 1 finding 5: Blender keeps pointers into the last items list.
        kw = [c.kwargs for c in self.bpy.props.EnumProperty.call_args_list
              if c.kwargs.get("name") == "Voice"][0]
        self.ops.STATE.voices = ["Zira", "David"]
        p = types.SimpleNamespace(tts_voice="Hazel")
        kept = kw["items"](p, None)
        self.assertIs(self.ops.STATE.voice_items, kept)
        kw["get"](p)
        self.assertIs(self.ops.STATE.voice_items, kept)
        self.assertIs(kw["items"](p, None), kept)
        kw["set"](p, 1)
        self.assertEqual(p.tts_voice, "Zira")
        self.ops.STATE.voices = ["Zira", "David", "Maria"]
        self.assertIsNot(kw["items"](p, None), kept)

    def test_speech_falls_back_to_the_default_when_the_voice_is_gone(self):
        self.settings.update(speak_answers=True, tts_voice="Hazel")
        self.ops.STATE.voices = ["Zira", "David"]
        self.ops._handle(self._answer(text="Press E."))
        self.client.speak.assert_called_once()
        self.assertNotIn("voice", self.client.speak.call_args.args[1])
        layout = FakeLayout()
        self.panel.VIEW3D_PT_copilot_details.draw(mock.MagicMock(layout=layout), mock.MagicMock())
        joined = " ".join(layout.kinds("label"))
        self.assertIn("Voice Hazel is not installed: the system default speaks.", joined)

    def test_test_voice_speaks_one_short_sentence_with_the_chosen_voice(self):
        self.settings.update(tts_voice="Zira")
        self.ops.STATE.voices = ["Zira"]
        cls = self.ops.COPILOT_OT_test_voice
        self.assertIn(cls, self.ops.CLASSES)
        self.assertTrue(cls.__doc__)
        cls().execute(mock.MagicMock())
        self.client.speak.assert_called_once_with(self.sm.TEST_SENTENCE,
                                                  {"rate": 0, "voice": "Zira"})

    def test_settings_ask_for_the_voice_list_and_show_the_picker_and_test_button(self):
        with mock.patch.object(self.ops, "_client", return_value=self.client):
            self.ops.COPILOT_OT_settings().invoke(mock.MagicMock(), None)
        self.client.voices.assert_called_once()
        layout = FakeLayout()
        prefs_obj = types.SimpleNamespace(**self.sm.DEFAULTS)
        self.prefs.draw_settings(layout, prefs_obj, None, None)
        self.assertIn("tts_voice_pick", layout.kinds("prop"))
        self.assertIn("copilot.test_voice", layout.kinds("operator"))


    # -- guide: Done on the last step (review round 1 finding 5) ---------------

    def test_the_last_guide_step_shows_done_and_finishes_the_guide(self):
        guide = {"id": "g1", "title": "Give it a color", "step": 3, "total": 3,
                 "steps": [{"text": "a"}, {"text": "b"}, {"text": "c"}]}
        self.ops.STATE.guide = guide
        layout = self._draw()
        self.assertIn("copilot.guide_done", layout.kinds("operator"))
        self.assertNotIn("copilot.guide_next", layout.kinds("operator"))
        with mock.patch.object(self.ops, "_guide_snapshot", return_value={}):
            self.assertEqual(self.ops.COPILOT_OT_guide_done().execute(mock.MagicMock()),
                             {"FINISHED"})
        self.client.goto_step.assert_called_once_with("g1", 4, {})
        self.ops._handle({"kind": "reply", "id": 7, "request": "guide_goto", "reply": {
            "type": "guide_step", "guide": "g1", "step": 3, "total": 3, "done": True,
            "cancelled": False}})
        self.assertIsNone(self.ops.STATE.guide)
        self.assertEqual(self.ops.STATE.messages[-1]["text"], "Guide done: Give it a color")

    def test_done_guide_steps_stay_in_the_guide_box(self):
        self.ops.STATE.guide = {"id": "g1", "title": "Make a point", "step": 2, "total": 3,
                                "steps": [{"text": "Go to Edit Mode."}, {"text": "b"},
                                          {"text": "c"}]}
        layout = self._draw()
        header = layout.boxes["2/3 Make a point"]
        self.assertIsNotNone(header)
        done = next(t for t in layout.kinds("label") if t.startswith("Go to Edit Mode"))
        self.assertEqual(layout.boxes[done], header)

    def test_a_middle_guide_step_shows_next(self):
        guide = {"id": "g1", "title": "t", "step": 2, "total": 3,
                 "steps": [{"text": "a"}, {"text": "b"}, {"text": "c"}]}
        self.ops.STATE.guide = guide
        layout = self._draw()
        self.assertIn("copilot.guide_next", layout.kinds("operator"))
        self.assertNotIn("copilot.guide_done", layout.kinds("operator"))

if __name__ == "__main__":
    unittest.main()
