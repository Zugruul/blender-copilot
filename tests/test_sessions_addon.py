"""Sessions in the addon: access settings, the session drop-down, Clear,
streamed answers, the ask queue, Stop, the speech sentence queue, pre-warm,
the scripted session pick and the Listen input file."""

import os
import sys
import time
import types
import unittest
from unittest import mock

import _paths  # noqa: F401

from blender_copilot import core_client
from blender_copilot import settings_model as sm
from blender_copilot.core_client import CoreClient
import test_voice_ui as voice_ui

FakeLayout = voice_ui.FakeLayout

FAKE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fake_core.py")


def wait_for(client, pred, timeout=5.0):
    events = []
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        events.extend(client.poll())
        if pred(events):
            return events
        time.sleep(0.01)
    return events


# -- settings model -------------------------------------------------------------


class SessionSettingsModelTest(unittest.TestCase):
    def test_access_defaults_to_auto(self):
        self.assertEqual(sm.DEFAULTS["anthropic_access"], "AUTO")
        self.assertEqual(sm.DEFAULTS["openai_access"], "AUTO")
        self.assertEqual(sm.access_items("anthropic")[0][0], "AUTO")
        self.assertIn(("CLI", "Subscription (Claude Code)"),
                      [(i[0], i[1]) for i in sm.access_items("anthropic")])
        self.assertIn(("CLI", "Subscription (Codex)"),
                      [(i[0], i[1]) for i in sm.access_items("openai")])

    def test_the_llm_field_carries_the_access(self):
        settings = dict(sm.DEFAULTS, provider="anthropic", anthropic_access="CLI")
        self.assertEqual(sm.llm_field(settings), {"provider": "anthropic",
                                                  "model": "haiku", "access": "cli"})
        settings = dict(sm.DEFAULTS, provider="openai", openai_access="CLI")
        self.assertEqual(sm.llm_field(settings), {"provider": "openai", "access": "cli"},
                         "an empty Codex model leaves the choice to the core")
        self.assertEqual(sm.llm_field(dict(sm.DEFAULTS))["access"], "api", "xAI has no CLI")
        settings = dict(sm.DEFAULTS, provider="openai")
        self.assertEqual(sm.llm_field(settings)["access"], "auto")

    def test_the_session_settings_for_configure(self):
        settings = dict(sm.DEFAULTS, anthropic_access="CLI", claude_path=" /x/claude ",
                        budget=99999, compact_pct=10, keep_recent=3, codex_model="gpt-5.6-luna")
        out = sm.session_settings(settings)
        self.assertEqual(out["anthropic_access"], "cli")
        self.assertEqual(out["openai_access"], "auto")
        self.assertEqual(out["claude_path"], "/x/claude")
        self.assertEqual(out["budget"], 32000)
        self.assertEqual(out["compact_pct"], 50)
        self.assertEqual(out["codex_model"], "gpt-5.6-luna")
        self.assertTrue(out["prewarm"])
        self.assertFalse([k for k in out if "key" in k.lower()], out)

    def test_cli_and_access_lines(self):
        self.assertEqual(sm.cli_lines(None), [("Claude Code: checking…", False),
                                              ("Codex: checking…", False)])
        status = {"cli": [
            {"kind": "claude", "found": True, "signed_in": True, "on_subscription": True,
             "text": "signed in (max)", "version": "2.1.0"},
            {"kind": "codex", "found": False, "text": "not found"}],
            "access": [{"provider": "anthropic", "setting": "auto", "resolved": "cli",
                        "label": "Auto: Subscription (Claude Code)"}]}
        self.assertEqual(sm.cli_lines(status), [("Claude Code: signed in (max), 2.1.0", True),
                                                ("Codex: not found", False)])
        self.assertEqual(sm.access_line(status, "anthropic"),
                         "Uses: Auto: Subscription (Claude Code)")
        self.assertEqual(sm.access_line(status, "openai"), "")

    def test_the_codex_models_come_from_status(self):
        status = {"cli": [{"kind": "codex", "models": ["gpt-5.6-luna", "gpt-6.1-terra"]}]}
        self.assertEqual(sm.codex_models(status), ["gpt-5.6-luna", "gpt-6.1-terra"])
        self.assertEqual(sm.codex_models(None), [])

    def test_sentences_are_cut_outside_numbers(self):
        done, rest = sm.cut_sentences("Press Tab. Then step 1. select it, scroll 4.5 times! Ne")
        self.assertEqual(done, ["Press Tab.", "Then step 1. select it, scroll 4.5 times!"])
        self.assertEqual(rest, " Ne")
        done, rest = sm.cut_sentences("Line one\nLine two")
        self.assertEqual(done, ["Line one"])
        self.assertEqual(rest, "Line two")
        self.assertEqual(sm.cut_sentences("Done?"), (["Done?"], ""))

    def test_queue_and_session_labels(self):
        self.assertEqual(sm.queue_line(1), "Waiting for the answer in front (1)")
        items = sm.session_items([
            {"session": "s1", "label": "Claude Code · haiku", "state": "ready"},
            {"session": "s2", "label": "Anthropic API · claude-haiku-5-5", "state": "dead",
             "reason": "no key (ANTHROPIC_API_KEY)"}])
        self.assertEqual(items[0][:2], ("s1", "Claude Code · haiku"))
        self.assertEqual(items[1][:2], ("s2", "Anthropic API · claude-haiku-5-5 (dead)"))
        self.assertEqual(sm.session_items([])[0][0], "NONE")


# -- core client ----------------------------------------------------------------


class SessionClientTest(unittest.TestCase):
    def setUp(self):
        self.clients = []

    def tearDown(self):
        for client in self.clients:
            client.stop()

    def make(self, mode, **kwargs):
        client = CoreClient([sys.executable, FAKE, mode], **kwargs)
        self.clients.append(client)
        return client

    def test_pong_features_are_kept(self):
        client = self.make("stream")
        request = client.session_list()
        wait_for(client, lambda e: any(x["id"] == request for x in e))
        self.assertTrue(client.has_feature("sessions"))
        old = self.make("echo")
        request = old.status()
        wait_for(old, lambda e: any(x["id"] == request for x in e))
        self.assertFalse(old.has_feature("sessions"))

    def test_deltas_are_interim_and_the_answer_ends_the_ask(self):
        client = self.make("stream")
        ask = client.ask("q", {}, llm={"provider": "anthropic", "access": "cli"})
        events = wait_for(client, lambda e: any(x["reply"].get("type") == "answer" for x in e))
        kinds = [e["reply"]["type"] for e in events]
        self.assertEqual(kinds, ["answer_delta"] * 3 + ["answer"])
        self.assertEqual(events[0]["reply"]["text"], "Press ")
        self.assertNotIn(ask, client.pending())

    def test_each_delta_resets_the_wait(self):
        client = self.make("slow_stream", reply_timeout=0.35)
        client.ask("q", {})
        events = wait_for(client, lambda e: any(
            x["kind"] == "error" or x["reply"].get("type") == "answer" for x in e))
        self.assertFalse([e for e in events if e["kind"] == "error"], events)
        self.assertEqual(events[-1]["reply"]["type"], "answer", events)

    def test_a_queued_line_pauses_the_wait(self):
        client = self.make("queued", reply_timeout=0.3)
        ask = client.ask("q", {})
        events = wait_for(client, lambda e: any(
            x["kind"] == "error" or x["reply"].get("type") == "answer" for x in e))
        self.assertFalse([e for e in events if e["kind"] == "error"], events)
        self.assertEqual(events[-1]["reply"]["type"], "answer", events)
        self.assertEqual(events[0]["reply"]["type"], "queued")
        self.assertNotIn(ask, client.pending())

    def test_session_requests_send_their_lines(self):
        client = self.make("stream")
        sent = [
            client.configure({"anthropic_access": "cli"}),
            client.session_open("anthropic", "cli", "haiku", warm=True),
            client.session_clear("s1"),
            client.session_close("s1"),
            client.warm("s1"),
            client.warm_cancel("s1"),
            client.stop_ask(7),
            client.cli_check("claude"),
            client.ask("q", {}, session="s2"),
        ]
        events = wait_for(client, lambda e: {x["id"] for x in e if x["reply"].get("type")
                                             != "answer_delta"} >= set(sent))
        lines = {e["id"]: e["reply"]["request"] for e in events if "request" in e["reply"]}
        self.assertEqual(lines[sent[0]]["sessions"], {"anthropic_access": "cli"})
        self.assertEqual(lines[sent[1]]["backend"], {"provider": "anthropic", "access": "cli"})
        self.assertEqual((lines[sent[1]]["model"], lines[sent[1]]["warm"]), ("haiku", True))
        self.assertEqual(lines[sent[2]], {"type": "session_clear", "id": sent[2],
                                          "session": "s1"})
        self.assertEqual(lines[sent[6]]["ask"], 7)
        self.assertEqual(lines[sent[7]]["kind"], "claude")
        self.assertEqual(lines[sent[8]]["session"], "s2")
        self.assertNotIn("llm", lines[sent[8]])

    def test_status_sends_cli_only_when_asked(self):
        client = self.make("stream")
        plain = client.status()
        forced = client.status(cli=True)
        events = wait_for(client, lambda e: {x["id"] for x in e} >= {plain, forced})
        lines = {e["id"]: e["reply"]["request"] for e in events}
        self.assertIs(lines[plain]["cli"], False)
        self.assertIs(lines[forced]["cli"], True)

    def test_configure_gets_a_status_line_then_configured(self):
        client = self.make("stream")
        request = client.configure({"anthropic_access": "cli"})
        events = wait_for(client, lambda e: any(x["reply"].get("type") == "configured"
                                                for x in e))
        kinds = [e["reply"]["type"] for e in events if e["id"] == request]
        self.assertEqual(kinds, ["status", "configured"])
        self.assertEqual(client.pending(), {})
        self.assertGreaterEqual(core_client.TIMEOUTS_S.get("configure", 0), 45.0)

    def test_drop_forgets_only_the_given_asks(self):
        client = self.make("silent")
        first = client.ask("a", {})
        second = client.ask("b", {})
        client.drop([first])
        self.assertEqual(sorted(client.pending()), [second])


# -- panel and operators --------------------------------------------------------


class SessionUiTest(unittest.TestCase):
    setUp = voice_ui.VoiceUiTest.setUp
    _reply = voice_ui.VoiceUiTest._reply
    _answer = voice_ui.VoiceUiTest._answer

    def _reset(self):
        voice_ui.VoiceUiTest._reset(self)
        s = self.ops.STATE
        s.sessions = []
        s.session = None
        s.streams = {}
        s.queued = {}
        s.speech = []
        s.speech_rest = ""
        s.speech_ask = None
        s.speech_fed = ""
        s.muted = set()
        s.ask_sessions = {}

    def _delta(self, request_id, text):
        return self._reply(request_id, "ask", type="answer_delta", id=request_id,
                           session="s1", text=text)

    def test_deltas_fill_one_message_and_the_answer_replaces_it(self):
        self.ops._handle(self._delta(11, "Press "))
        self.ops._handle(self._delta(11, "Tab."))
        self.assertEqual([m["text"] for m in self.ops.STATE.messages], ["Press Tab."])
        self.ops._handle(self._answer(11, text="Press Tab.", source="llm"))
        self.assertEqual([m["text"] for m in self.ops.STATE.messages], ["Press Tab."])
        self.assertEqual(self.ops.STATE.streams, {})

    def test_a_stopped_answer_keeps_the_partial_text(self):
        self.ops._handle(self._delta(11, "Press Tab"))
        self.ops._handle(self._answer(11, text="Press Tab", source="llm", stopped=True))
        self.assertEqual(self.ops.STATE.messages[-1]["text"], "Press Tab [stopped]")
        self.ops._handle(self._answer(12, text="", source="llm", stopped=True,
                                      reason="stopped"))
        self.assertEqual(self.ops.STATE.messages[-1]["text"], "Stopped.")

    def test_a_queued_ask_shows_the_wait_line(self):
        self.client.pending.return_value = {11: 0.0}
        self.client.elapsed.return_value = 1.0
        self.ops._handle(self._reply(11, "ask", type="queued", id=11, session="s1",
                                     position=1))
        layout = FakeLayout()
        panel = self.panel.VIEW3D_PT_copilot()
        panel.layout = layout
        with mock.patch.object(self.prefs, "addon_prefs",
                               return_value=types.SimpleNamespace(**self.sm.DEFAULTS)), \
                mock.patch.object(self.panel, "panel_wrap_width", return_value=40):
            panel.draw(mock.MagicMock())
        labels = layout.kinds("label")
        self.assertIn("Waiting for the answer in front (1)", labels)
        self.assertFalse([t for t in labels if t.startswith("Thinking")], labels)
        self.assertIn("copilot.stop", layout.kinds("operator"))
        self.ops._handle(self._delta(11, "Hi"))
        self.assertEqual(self.ops.STATE.queued, {})

    def test_stop_stops_each_ask_and_the_speech_but_never_the_warm_process(self):
        self.client.pending.return_value = {11: 0.0, 12: 0.0}
        self.client.kind.side_effect = lambda i: "ask"
        self.ops.STATE.speak_id = 21
        self.ops.STATE.session = "s1"
        self.assertEqual(self.ops.COPILOT_OT_stop().execute(mock.MagicMock()), {"FINISHED"})
        self.assertEqual(sorted(c.args[0] for c in self.client.stop_ask.call_args_list),
                         [11, 12])
        self.client.speak_stop.assert_called_once_with()
        self.client.warm_cancel.assert_not_called()

    def test_speech_starts_on_the_first_sentence_and_queues_the_rest(self):
        self.settings.update(speak_answers=True)
        self.ops._handle(self._delta(11, "Press Tab. Then"))
        self.client.speak.assert_called_once_with("Press Tab.", {"rate": 0})
        self.ops._handle(self._delta(11, " press E. And"))
        self.assertEqual(self.client.speak.call_count, 1, "one speech at a time")
        self.ops._handle(self._reply(21, "speak", type="spoken", cancelled=False))
        self.assertEqual(self.client.speak.call_args.args[0], "Then press E.")
        self.ops._handle(self._answer(11, text="Press Tab. Then press E. And done.",
                                      source="llm"))
        self.ops._handle(self._reply(21, "speak", type="spoken", cancelled=False))
        self.assertEqual(self.client.speak.call_args.args[0], "And done.")
        self.assertEqual(self.client.speak.call_count, 3)

    def test_clear_clears_the_active_session(self):
        self.ops.STATE.session = "s2"
        self.ops.STATE.messages = [{"role": "you", "text": "q", "meta": "",
                                    "show_me_tab": None}]
        self.assertEqual(self.ops.COPILOT_OT_clear_session().execute(mock.MagicMock()),
                         {"FINISHED"})
        self.client.session_clear.assert_called_once_with("s2")
        self.assertEqual(self.ops.STATE.messages, [])
        self.client.warm_cancel.assert_not_called()

    def test_plus_opens_a_session_for_the_chosen_backend(self):
        self.settings.update(provider="anthropic", anthropic_access="CLI",
                             claude_model="sonnet")
        with mock.patch.object(self.ops, "_client", return_value=self.client):
            self.ops.COPILOT_OT_new_session().execute(mock.MagicMock())
        self.client.session_open.assert_called_once_with("anthropic", "cli", "sonnet",
                                                         warm=True)

    def test_session_replies_fill_the_drop_down(self):
        self.ops._handle(self._reply(5, "session_open", type="session", session="s3",
                                     label="Codex · gpt-6-luna", state="warming",
                                     existing=False))
        self.assertEqual(self.ops.STATE.session, "s3")
        self.client.session_list.assert_called()
        sessions = [{"session": "s3", "label": "Codex · gpt-6-luna", "state": "ready",
                     "active": True}]
        self.ops._handle(self._reply(6, "session_list", type="sessions", sessions=sessions))
        self.assertEqual(self.ops.STATE.sessions, sessions)
        self.assertEqual(self.ops.session_items(None, None)[0][:2],
                         ("s3", "Codex · gpt-6-luna"))

    def test_an_ask_goes_to_the_chosen_session(self):
        self.ops.STATE.session = "s2"
        with mock.patch.object(self.ops, "_client", return_value=self.client), \
                mock.patch.object(self.ops, "build_snapshot", return_value={}):
            self.ops._send(mock.MagicMock(), "next")
        self.assertEqual(self.client.ask.call_args.kwargs["session"], "s2")

    def test_the_start_hook_configures_and_prewarms(self):
        self.settings.update(provider="anthropic", anthropic_access="CLI")
        self.ops.on_core_start(self.client)
        self.client.configure.assert_called_once_with(sm.session_settings(self.settings))
        self.client.session_open.assert_called_once_with("anthropic", "cli", "haiku",
                                                         warm=True)
        self.client.reset_mock()
        self.settings.update(prewarm=False)
        self.ops.on_core_start(self.client)
        self.client.configure.assert_called_once()
        self.client.session_open.assert_called_once_with("anthropic", "cli", "haiku",
                                                         warm=False)

    def test_shutdown_cancels_the_warm_up_before_the_core_stops(self):
        self.ops.STATE.session = "s1"
        client = self.client
        self.ops.shutdown()
        names = [c[0] for c in client.method_calls]
        self.assertLess(names.index("warm_cancel"), names.index("stop"))
        client.warm_cancel.assert_called_once_with("s1")

    def test_settings_show_access_cli_status_and_no_key_field(self):
        status = {"providers": [], "stt": {"ready": True, "engine": "w"},
                  "tts": {"ready": True, "engine": "t"},
                  "cli": [{"kind": "claude", "found": True, "signed_in": True,
                           "on_subscription": True, "text": "signed in (max)"}],
                  "access": [{"provider": "anthropic", "setting": "auto", "resolved": "cli",
                              "label": "Auto: Subscription (Claude Code)"}]}
        prefs_obj = types.SimpleNamespace(**dict(self.sm.DEFAULTS, provider="anthropic"))
        layout = FakeLayout()
        self.prefs.draw_settings(layout, prefs_obj, status, None)
        props = layout.kinds("prop")
        labels = layout.kinds("label")
        for name in ("anthropic_access", "claude_path", "claude_model", "prewarm", "budget",
                     "compact_pct", "keep_recent", "idle_close_min", "max_live",
                     "listen_file"):
            self.assertIn(name, props)
        self.assertFalse([p for p in props if "key" in p.lower()], props)
        self.assertIn("Claude Code: signed in (max)", labels)
        self.assertIn("Uses: Auto: Subscription (Claude Code)", labels)
        self.assertIn("copilot.cli_check", layout.kinds("operator"))

    def test_no_saved_property_is_a_secret(self):
        names = [n for n in self.prefs.CopilotPreferences.__annotations__]
        self.assertFalse([n for n in names if any(w in n.lower()
                                                  for w in ("key", "token", "secret"))], names)

    def test_listen_uses_the_input_file_when_set(self):
        self.settings.update(listen_file="/tmp/question.wav")
        with mock.patch.object(self.ops, "_client", return_value=self.client), \
                mock.patch.object(self.ops.os.path, "isfile", return_value=True):
            self.assertEqual(self.ops.COPILOT_OT_listen().execute(mock.MagicMock()),
                             {"FINISHED"})
        self.client.transcribe.assert_called_once_with(
            "/tmp/question.wav", sm.stt_options(self.settings))
        self.client.listen_start.assert_not_called()
        self.assertEqual(self.ops.STATE.listen, "transcribing")
        self.ops._handle(self._reply(33, "transcribe", type="transcript", text="how do I bevel",
                                     latency_ms=1.0))
        self.assertEqual(self.client.ask.call_args.args[0], "how do I bevel")

    def test_use_session_picks_the_subscription_by_script(self):
        p = types.SimpleNamespace(**self.sm.DEFAULTS)
        op = self.ops.COPILOT_OT_use_session()
        op.provider, op.access, op.model = "anthropic", "cli", "haiku"
        with mock.patch.object(self.ops, "_client", return_value=self.client), \
                mock.patch.object(self.prefs, "addon_prefs", return_value=p):
            self.assertEqual(op.execute(mock.MagicMock()), {"FINISHED"})
        self.assertEqual((p.provider, p.anthropic_access, p.claude_model),
                         ("anthropic", "CLI", "haiku"))
        self.client.configure.assert_called_once()
        self.client.session_open.assert_called_once_with("anthropic", "cli", "haiku",
                                                         warm=True)

    # -- review round 1 -------------------------------------------------------

    def test_check_again_and_settings_ask_the_core_to_check_the_clis(self):
        with mock.patch.object(self.ops, "_client", return_value=self.client):
            self.ops.COPILOT_OT_refresh_status().execute(mock.MagicMock())
            self.assertIs(self.client.status.call_args.kwargs.get("cli"), True)
            self.client.reset_mock()
            op = self.ops.COPILOT_OT_settings()
            context = mock.MagicMock()
            op.invoke(context, None)
            self.assertIs(self.client.status.call_args.kwargs.get("cli"), True)

    def test_the_configure_status_line_fills_settings(self):
        status = {"type": "status", "cli": [{"kind": "claude", "text": "signed in (max)"}]}
        self.ops._handle(self._reply(4, "configure", **status))
        self.assertEqual(self.ops.STATE.status["cli"], status["cli"])

    def test_stop_mutes_a_late_delta(self):
        self.settings.update(speak_answers=True)
        self.client.pending.return_value = {11: 0.0}
        self.ops._handle(self._delta(11, "Press Tab. Then"))
        self.assertEqual(self.client.speak.call_count, 1)
        self.ops.COPILOT_OT_stop().execute(mock.MagicMock())
        self.ops._handle(self._delta(11, " press E. And"))
        self.ops._handle(self._answer(11, text="Press Tab. Then press E.", source="llm",
                                      stopped=True))
        self.assertEqual(self.client.speak.call_count, 1, self.client.speak.call_args_list)

    def test_a_new_question_mutes_the_late_deltas_of_the_first(self):
        self.settings.update(speak_answers=True)
        self.client.pending.return_value = {11: 0.0}
        self.ops._handle(self._delta(11, "Press Tab. Then"))
        self.client.ask.return_value = 12
        with mock.patch.object(self.ops, "build_snapshot", return_value={}):
            self.ops._ask(mock.MagicMock(), self.client, "next", {})
        self.ops._handle(self._delta(11, " press E. And"))
        self.assertEqual(self.client.speak.call_count, 1, self.client.speak.call_args_list)
        self.client.pending.return_value = {12: 0.0}
        self.ops._handle(self._delta(12, "Other answer. Yes"))
        self.assertEqual(self.client.speak.call_args.args[0], "Other answer.")

    def test_a_stopped_answer_stops_its_running_speech(self):
        self.settings.update(speak_answers=True)
        self.ops._handle(self._delta(11, "Press Tab. Then"))
        self.client.speak_stop.reset_mock()
        self.ops._handle(self._answer(11, text="Press Tab. Then", source="llm", stopped=True))
        self.client.speak_stop.assert_called_once_with()

    def test_a_core_restart_forgets_the_chosen_session(self):
        self.ops.STATE.session = "s2"
        self.ops.STATE.sessions = [{"session": "s2", "label": "Codex", "state": "ready"}]
        self.ops.on_core_start(self.client)
        self.assertIsNone(self.ops.STATE.session)
        self.assertEqual(self.ops.STATE.sessions, [])

    def test_the_first_ask_after_a_restart_has_no_stale_session(self):
        self.ops.STATE.session = "s2"

        def start():
            self.ops.on_core_start(self.client)
            return True

        self.client.ensure_started.side_effect = start
        with mock.patch.object(self.ops, "_client", return_value=self.client), \
                mock.patch.object(self.ops, "build_snapshot", return_value={}):
            self.ops._send(mock.MagicMock(), "next")
        self.assertIsNone(self.client.ask.call_args.kwargs.get("session"))

    def _strict_wm(self):
        ops = self.ops

        class StrictWM:
            windows = []

            def __setattr__(self, name, value):
                if name == "copilot_session":
                    items = [i[0] for i in ops.session_items(self, None)]
                    if value not in items:
                        raise TypeError("enum {!r} not found in {}".format(value, items))
                object.__setattr__(self, name, value)

        wm = StrictWM()
        object.__setattr__(wm, "copilot_session", "NONE")
        self.bpy.context.window_manager = wm
        return wm

    def test_the_drop_down_follows_the_session_after_plus(self):
        wm = self._strict_wm()
        self.ops._handle(self._reply(5, "session_open", type="session", session="s2",
                                     label="Codex · gpt-6-luna", state="warming",
                                     existing=False))
        self.assertEqual(self.ops.STATE.session, "s2")
        sessions = [{"session": "s1", "label": "Claude Code · haiku", "state": "ready",
                     "active": False},
                    {"session": "s2", "label": "Codex · gpt-6-luna", "state": "warming",
                     "active": True}]
        self.ops._handle(self._reply(6, "session_list", type="sessions", sessions=sessions))
        self.assertEqual(wm.copilot_session, "s2")

    def test_a_backend_change_moves_the_drop_down_to_the_active_session(self):
        wm = self._strict_wm()
        self.ops.STATE.sessions = [{"session": "s1", "label": "A", "state": "ready",
                                    "active": True},
                                   {"session": "s2", "label": "B", "state": "ready",
                                    "active": False}]
        object.__setattr__(wm, "copilot_session", "s2")
        self.ops.STATE.session = "s2"
        self.client.is_running.return_value = True
        self.ops.settings_changed(backend=True)
        self.assertIsNone(self.ops.STATE.session)
        self.assertEqual(wm.copilot_session, "s1")

    def test_clear_drops_the_asks_of_the_session(self):
        self.ops.STATE.session = "s2"
        self.client.ask.return_value = 11
        with mock.patch.object(self.ops, "build_snapshot", return_value={}):
            self.ops._ask(mock.MagicMock(), self.client, "q", {})
        self.ops.COPILOT_OT_clear_session().execute(mock.MagicMock())
        self.client.drop.assert_called_once_with([11])
        self.assertNotIn(11, self.ops.STATE.questions)

    def test_the_panel_shows_the_session_status_line(self):
        self.ops.STATE.session = "s1"
        self.ops.STATE.sessions = [{"session": "s1", "label": "Claude Code · haiku",
                                    "state": "busy", "active": True, "queued": 1,
                                    "turns": 3, "context_tokens": 1400, "budget": 6000,
                                    "compact_pct": 70, "ttft_ms_last": 1050.0}]
        self.assertEqual(sm.session_line(self.ops.STATE.sessions[0]),
                         "Busy · 1 waiting · 3 turns · 1,400 / 6,000 tokens · "
                         "compact at 70 % · TTFT last 1.05 s")
        layout = FakeLayout()
        panel = self.panel.VIEW3D_PT_copilot_details()
        panel.layout = layout
        with mock.patch.object(self.prefs, "addon_prefs",
                               return_value=types.SimpleNamespace(**self.sm.DEFAULTS)), \
                mock.patch.object(self.panel, "panel_wrap_width", return_value=40):
            panel.draw(mock.MagicMock())
        # Details wraps the line to the panel width.
        self.assertIn(sm.session_line(self.ops.STATE.sessions[0]),
                      " ".join(layout.kinds("label")))

    def test_settings_show_the_codex_model_note(self):
        sessions = [{"session": "s2", "label": "Codex · gpt-5.6-luna", "state": "ready",
                     "note": "gpt-6-luna is not available here; using gpt-5.6-luna"}]
        prefs_obj = types.SimpleNamespace(**dict(self.sm.DEFAULTS, provider="openai"))
        layout = FakeLayout()
        self.prefs.draw_settings(layout, prefs_obj, None, None, sessions=sessions)
        self.assertIn("gpt-6-luna is not available here; using gpt-5.6-luna",
                      layout.kinds("label"))

    def test_settings_paths_are_made_absolute(self):
        self.bpy.path.abspath.side_effect = (
            lambda p: "/blend/" + p[2:] if p.startswith("//") else p)
        p = types.SimpleNamespace(**dict(self.sm.DEFAULTS, claude_path="//bin/claude",
                                         codex_path="", listen_file="//q.wav"))
        # prefs.settings() is patched in these tests; read_settings() is the
        # part that reads the preferences object.
        out = self.prefs.read_settings(p)
        self.assertEqual(out["claude_path"], "/blend/bin/claude")
        self.assertEqual(out["listen_file"], "/blend/q.wav")
        self.assertEqual(out["codex_path"], "")

    def test_prewarm_tick_starts_the_core_once(self):
        self.settings.update(prewarm=True)
        self.client.ensure_started.return_value = True
        with mock.patch.object(self.ops, "_client", return_value=self.client):
            self.assertIsNone(self.ops.prewarm_tick())
        self.client.ensure_started.assert_called_once_with()
        self.client.reset_mock()
        self.settings.update(prewarm=False)
        with mock.patch.object(self.ops, "_client", return_value=self.client):
            self.assertIsNone(self.ops.prewarm_tick())
        self.client.ensure_started.assert_not_called()

    def test_the_prewarm_timer_survives_a_file_load(self):
        import blender_copilot
        with mock.patch.object(self.bpy.utils, "register_class"), \
                mock.patch.object(self.ops, "register_keymap"), \
                mock.patch.object(self.ops, "register_menu"):
            blender_copilot.register()
        calls = [c for c in self.bpy.app.timers.register.call_args_list
                 if c.args and c.args[0] is self.ops.prewarm_tick]
        self.assertEqual(len(calls), 1)
        self.assertIs(calls[0].kwargs.get("persistent"), True)

    # -- review round 2 -------------------------------------------------------

    def test_the_configure_status_line_keeps_the_voice_status(self):
        real = {"type": "status", "providers": [{"id": "xai", "key": False}],
                "stt": {"ready": True, "engine": "whisper.cpp"},
                "tts": {"ready": True, "engine": "espeak-ng"},
                "cli": [], "access": []}
        self.ops._handle(self._reply(3, "status", **real))
        line = {"type": "status", "providers": [{"id": "xai", "key": False}],
                "stt": {"ready": False, "problem": "ffmpeg was not found"},
                "tts": {"ready": True, "engine": "espeak-ng"},
                "cli": [{"kind": "claude", "text": "signed in (max)"}],
                "access": [{"provider": "anthropic", "label": "Auto: API key"}]}
        self.ops._handle(self._reply(4, "configure", **line))
        status = self.ops.STATE.status
        self.assertEqual(status["stt"], real["stt"], "the voice status stays")
        self.assertEqual(status["cli"], line["cli"])
        self.assertEqual(status["access"], line["access"])

    def test_a_first_configure_status_line_shows_no_voice_status(self):
        line = {"type": "status", "stt": {"ready": False, "problem": "ffmpeg was not found"},
                "tts": {"ready": True}, "cli": [{"kind": "claude", "text": "x"}],
                "access": []}
        self.ops._handle(self._reply(4, "configure", **line))
        self.assertNotIn("stt", self.ops.STATE.status)
        self.assertNotIn("tts", self.ops.STATE.status)
        self.assertEqual(self.ops.STATE.status["cli"], line["cli"])

if __name__ == "__main__":
    unittest.main()
