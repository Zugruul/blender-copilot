"""The bpy modules (operators, highlight, prefs) with mocked Blender modules.

These tests check failure handling only; they do not prove that the drawing
works in a real Blender.
"""

import importlib
import os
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


class BpyGlueTest(unittest.TestCase):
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
        for name in GLUE:
            sys.modules.pop("blender_copilot." + name, None)
        self.operators = importlib.import_module("blender_copilot.operators")
        self.highlight = importlib.import_module("blender_copilot.highlight")
        self.prefs = importlib.import_module("blender_copilot.prefs")
        self.addCleanup(self._reset_state)

    def _reset_state(self):
        self.operators.STATE.client = None
        self.operators.STATE.messages = []
        self.operators.STATE.questions = {}
        self.operators.STATE.timer_running = False
        self.operators.STATE.guide = None
        self.operators.STATE.memory = None
        self.operators.STATE.last_fingerprint = None
        self.operators.STATE.last_snapshot = None

    def _client(self, events=(), pending=None, poll_error=None):
        client = mock.MagicMock()
        if poll_error is not None:
            client.poll.side_effect = poll_error
        else:
            client.poll.return_value = list(events)
        client.pending.return_value = pending or {}
        return client

    @staticmethod
    def _reply(request_id, text):
        return {"kind": "reply", "id": request_id, "reply": {
            "source": "router", "text": text,
            "highlight": {"kind": "key", "keys": ["E"]},
            "usage": {"latency_ms": 0.1, "cost_usd": 0.0}}}

    # -- finding 3: the reply timer survives errors -------------------------

    def test_one_bad_event_does_not_drop_the_others(self):
        ops = self.operators
        ops.STATE.client = self._client([self._reply(1, "first"), self._reply(2, "second")])
        ops.STATE.timer_running = True
        with mock.patch.object(ops.highlight, "apply", side_effect=RuntimeError("draw")):
            result = ops._poll()
        self.assertIsNone(result)
        self.assertFalse(ops.STATE.timer_running)
        self.assertEqual([m["text"] for m in ops.STATE.messages], ["first", "second"])

    def test_poll_error_keeps_the_timer_while_requests_wait(self):
        ops = self.operators
        ops.STATE.client = self._client(poll_error=RuntimeError("boom"), pending={3: 0.0})
        ops.STATE.timer_running = True
        self.assertEqual(ops._poll(), ops.POLL_INTERVAL_S)
        self.assertTrue(ops.STATE.timer_running)

    def test_poll_error_without_pending_stops_and_allows_a_new_timer(self):
        ops = self.operators
        ops.STATE.client = self._client(poll_error=RuntimeError("boom"))
        ops.STATE.timer_running = True
        self.assertIsNone(ops._poll())
        self.assertFalse(ops.STATE.timer_running)

    def test_redraw_skips_windows_without_screen(self):
        ops = self.operators
        self.bpy.context.window_manager.windows = [mock.MagicMock(screen=None)]
        ops.STATE.client = self._client([self._reply(1, "ok")])
        with mock.patch.object(ops.highlight, "apply"):
            self.assertIsNone(ops._poll())
        self.assertEqual(ops.STATE.messages[-1]["text"], "ok")

    def test_draw_handler_runtime_error_is_caught(self):
        self.bpy.types.SpaceView3D.draw_handler_add.side_effect = RuntimeError("no gpu")
        self.highlight.apply({"kind": "key", "keys": ["E"]})
        self.assertEqual(self.highlight.STATE.handles, [])
        self.highlight.clear()

    # -- finding 4: the Core path is made absolute ---------------------------

    def _context(self, value):
        addon = mock.MagicMock()
        addon.preferences.core_path = value
        context = mock.MagicMock()
        context.preferences.addons.get.return_value = addon
        return context

    def test_blend_relative_core_path_is_made_absolute(self):
        self.bpy.path.abspath.side_effect = (
            lambda p: "/blend/dir/" + p[2:] if p.startswith("//") else p
        )
        path = self.prefs.core_path(self._context("//bin/copilot-cli.exe"))
        self.assertEqual(path, "/blend/dir/bin/copilot-cli.exe")

    def test_home_core_path_is_expanded(self):
        self.bpy.path.abspath.side_effect = lambda p: p
        path = self.prefs.core_path(self._context("~/copilot-cli"))
        self.assertEqual(path, os.path.expanduser("~/copilot-cli"))

    def test_empty_core_path_stays_empty(self):
        self.bpy.path.abspath.side_effect = lambda p: "/blend/dir/"
        self.assertEqual(self.prefs.core_path(self._context("  ")), "")
        context = mock.MagicMock()
        context.preferences.addons.get.return_value = None
        self.assertEqual(self.prefs.core_path(context), "")


    # -- v2: hotkey, button menu, New chat, Ask here --------------------------

    def test_keymap_item_is_added_and_removed(self):
        ops = self.operators
        wm = self.bpy.context.window_manager
        km = wm.keyconfigs.addon.keymaps.new.return_value
        ops.register_keymap()
        wm.keyconfigs.addon.keymaps.new.assert_called_once_with(name="Window", space_type="EMPTY")
        km.keymap_items.new.assert_called_once_with("copilot.ask_here", "F1", "PRESS", alt=True)
        ops.unregister_keymap()
        km.keymap_items.remove.assert_called_once_with(km.keymap_items.new.return_value)
        self.assertEqual(ops.STATE.keymaps, [])

    def test_hotkey_falls_back_when_alt_f1_is_bound(self):
        ops = self.operators
        self.assertEqual(ops.choose_hotkey(set()), ("F1", {"alt": True}))
        bound = {("F1", False, True, False)}
        self.assertEqual(ops.choose_hotkey(bound), ("SLASH", {"ctrl": True, "alt": True}))

    def test_button_menu_entry_is_added_and_removed(self):
        ops = self.operators
        menu = self.bpy.types.UI_MT_button_context_menu
        ops.register_menu()
        menu.append.assert_called_once_with(ops.draw_button_menu)
        ops.unregister_menu()
        menu.remove.assert_called_once_with(ops.draw_button_menu)

    def test_button_menu_passes_the_tool_id(self):
        ops = self.operators
        layout = mock.MagicMock()
        entry = types.SimpleNamespace()
        layout.operator.return_value = entry
        context = types.SimpleNamespace(
            button_operator=types.SimpleNamespace(
                bl_rna=types.SimpleNamespace(identifier="WM_OT_tool_set_by_id", name="Set Tool"),
                name="builtin.bevel"),
            button_prop=None, button_pointer=None)
        ops.draw_button_menu(types.SimpleNamespace(layout=layout), context)
        self.assertEqual(layout.operator.call_args[0][0], "copilot.explain_button")
        self.assertEqual(entry.tool_id, "builtin.bevel")
        self.assertEqual(entry.operator_id, "wm.tool_set_by_id")

    def test_button_menu_without_a_button_adds_nothing(self):
        ops = self.operators
        layout = mock.MagicMock()
        ops.draw_button_menu(types.SimpleNamespace(layout=layout), types.SimpleNamespace())
        layout.operator.assert_not_called()

    def test_new_chat_clears_and_sends_reset(self):
        ops = self.operators
        client = self._client()
        ops.STATE.client = client
        ops.STATE.messages = [{"role": "you", "text": "q", "meta": "", "show_me_tab": None}]
        ops.STATE.questions = {4: "q"}
        ops.STATE.guide = {"id": "g1", "step": 1, "total": 3, "steps": [], "title": "t"}
        ops.STATE.memory = {"turns": 2, "tokens": 40, "budget": 1200}
        result = ops.COPILOT_OT_new_chat().execute(mock.MagicMock())
        self.assertEqual(result, {"FINISHED"})
        self.assertEqual(ops.STATE.messages, [])
        self.assertEqual(ops.STATE.questions, {})
        self.assertIsNone(ops.STATE.guide)
        self.assertIsNone(ops.STATE.memory)
        client.drop_pending.assert_called_once_with()
        client.reset.assert_called_once_with()

    def _screen(self):
        ns = types.SimpleNamespace
        view = ns(type="VIEW_3D", ui_type="VIEW_3D", x=0, y=0, width=100, height=100,
                  regions=[ns(type="WINDOW", x=0, y=0, width=100, height=100)])
        props = ns(type="PROPERTIES", ui_type="PROPERTIES", x=100, y=0, width=60, height=100,
                   regions=[ns(type="WINDOW", x=100, y=0, width=60, height=100)],
                   spaces=ns(active=ns(context="OBJECT")))
        return ns(areas=[view, props])

    def test_ask_here_sends_the_hover_snapshot(self):
        ops = self.operators
        client = self._client()
        client.ask.return_value = 9
        context = types.SimpleNamespace(mode="OBJECT", screen=self._screen(), area=None,
                                        window_manager=types.SimpleNamespace(operators=[]))
        op = ops.COPILOT_OT_ask_here()
        op.question = "what is this editor"
        op.mouse_x = 120
        op.mouse_y = 50
        with mock.patch.object(ops, "_client", return_value=client):
            self.assertEqual(op.execute(context), {"FINISHED"})
        snap = client.ask.call_args[0][1]
        self.assertEqual(snap["hover"]["area"], "PROPERTIES")
        self.assertEqual(ops.STATE.last_snapshot["hover"]["area"], "PROPERTIES")
        self.assertEqual(ops.STATE.questions[9], "what is this editor")

    def test_explain_button_sends_an_empty_question_with_the_button(self):
        ops = self.operators
        client = self._client()
        client.ask.return_value = 3
        context = types.SimpleNamespace(mode="EDIT_MESH", screen=None, area=None)
        op = ops.COPILOT_OT_explain_button()
        op.operator_id = "wm.tool_set_by_id"
        op.tool_id = "builtin.extrude_region"
        op.prop_path = ""
        op.label = "Extrude Region"
        with mock.patch.object(ops, "_client", return_value=client):
            op.execute(context)
        question, snap = client.ask.call_args[0]
        self.assertEqual(question, "")
        self.assertEqual(snap["button"], {"operator": "wm.tool_set_by_id",
                                          "tool": "builtin.extrude_region",
                                          "prop": None, "label": "Extrude Region"})

    # -- v2: memory line and guides --------------------------------------------

    def _answer(self, request_id, **extra):
        reply = {"type": "answer", "source": "router", "text": "t",
                 "highlight": {"kind": "none"}, "usage": {"latency_ms": 0.1, "cost_usd": 0.0}}
        reply.update(extra)
        return {"kind": "reply", "id": request_id, "reply": reply}

    def test_answer_sets_the_memory_line(self):
        ops = self.operators
        memory = {"turns": 3, "tokens": 410, "budget": 1200}
        ops._handle(self._answer(1, memory=memory))
        self.assertEqual(ops.STATE.memory, memory)
        self.assertEqual(ops.memory_line(memory), "Memory: 3 turns · 410/1200 tokens")

    def test_answer_with_a_guide_starts_the_guide_timer(self):
        ops = self.operators
        guide = {"id": "g1", "title": "Make a point", "step": 1, "total": 3,
                 "steps": [{"text": "a", "highlight": {"kind": "none"}}] * 3}
        ops._handle(self._answer(1, guide=guide))
        self.assertEqual(ops.STATE.guide["id"], "g1")
        self.bpy.app.timers.register.assert_any_call(ops._guide_tick,
                                                     first_interval=ops.GUIDE_INTERVAL_S)

    def test_guide_step_replies_update_the_guide(self):
        ops = self.operators
        ops.STATE.guide = {"id": "g1", "title": "t", "step": 1, "total": 3, "steps": []}
        ops._handle({"kind": "reply", "id": 2, "reply": {
            "type": "guide_step", "guide": "g1", "step": 2, "total": 3, "done": False}})
        self.assertEqual(ops.STATE.guide["step"], 2)
        ops._handle({"kind": "reply", "id": 3, "reply": {
            "type": "guide_step", "guide": "g0", "step": 1, "total": 3, "done": False,
            "stale": True}})
        self.assertEqual(ops.STATE.guide["step"], 2)
        ops._handle({"kind": "reply", "id": 4, "reply": {
            "type": "guide_step", "guide": "g1", "step": 3, "total": 3, "done": True}})
        self.assertIsNone(ops.STATE.guide)
        self.assertEqual(ops.STATE.messages[-1]["text"], "Guide done: t")

    def test_reset_done_adds_no_message(self):
        ops = self.operators
        ops._handle({"kind": "reply", "id": 5, "reply": {"type": "reset_done", "id": 5}})
        self.assertEqual(ops.STATE.messages, [])

    def test_back_and_next_send_guide_goto_and_stop_sends_cancel(self):
        ops = self.operators
        client = self._client()
        ops.STATE.client = client
        ops.STATE.guide = {"id": "g1", "title": "t", "step": 2, "total": 3, "steps": []}
        snap = {"mode": "EDIT_MESH"}
        with mock.patch.object(ops, "_guide_snapshot", return_value=snap):
            ops.COPILOT_OT_guide_next().execute(mock.MagicMock())
            client.goto_step.assert_called_with("g1", 3, snap)
            ops.COPILOT_OT_guide_back().execute(mock.MagicMock())
            client.goto_step.assert_called_with("g1", 1, snap)
        ops.COPILOT_OT_guide_stop().execute(mock.MagicMock())
        client.cancel_guide.assert_called_once_with("g1")

    def test_guide_timer_sends_progress_only_on_a_fingerprint_change(self):
        ops = self.operators
        client = self._client()
        ops.STATE.client = client
        ops.STATE.guide = {"id": "g1", "title": "t", "step": 1, "total": 3, "steps": []}
        a = {"mode": "OBJECT", "op_seq": 1}
        b = {"mode": "EDIT_MESH", "op_seq": 1}
        with mock.patch.object(ops, "_guide_snapshot", side_effect=[a, a, b]):
            for _ in range(3):
                self.assertEqual(ops._guide_tick(), ops.GUIDE_INTERVAL_S)
        self.assertEqual([c[0][1] for c in client.progress.call_args_list], [a, b])

    def test_guide_timer_stops_without_a_guide_and_never_raises(self):
        ops = self.operators
        self.assertIsNone(ops._guide_tick())
        ops.STATE.client = self._client()
        ops.STATE.guide = {"id": "g1", "title": "t", "step": 1, "total": 3, "steps": []}
        with mock.patch.object(ops, "_guide_snapshot", side_effect=RuntimeError("no window")):
            self.assertEqual(ops._guide_tick(), ops.GUIDE_INTERVAL_S)

    def test_guide_snapshot_works_without_windows(self):
        ops = self.operators
        self.bpy.context.window_manager.windows = []
        snap = ops._guide_snapshot()
        self.assertIn("mode", snap)


    # -- v2: pulse timer and region handlers ------------------------------------

    def test_pulse_timer_is_added_and_removed(self):
        hl = self.highlight
        hl.apply({"kind": "viewport_point", "keys": ["E"]})
        self.bpy.app.timers.register.assert_any_call(hl._pulse_tick,
                                                     first_interval=hl.PULSE_INTERVAL_S)
        self.bpy.app.timers.is_registered.side_effect = lambda fn: fn is hl._pulse_tick
        hl.clear()
        self.bpy.app.timers.unregister.assert_any_call(hl._pulse_tick)

    def test_no_pulse_timer_when_the_preference_is_off(self):
        hl = self.highlight
        with mock.patch.object(hl.prefs, "pulse_enabled", return_value=False):
            hl.apply({"kind": "viewport_point", "keys": ["E"]})
        registered = [c[0][0] for c in self.bpy.app.timers.register.call_args_list]
        self.assertNotIn(hl._pulse_tick, registered)

    def test_region_highlight_adds_one_handler_on_its_region(self):
        hl = self.highlight
        hl.apply({"kind": "region", "area_type": "VIEW_3D", "region_type": "TOOLS",
                  "keys": ["E"]})
        regions = [h[2] for h in hl.STATE.handles]
        self.assertEqual(regions, ["TOOLS"])
        hl.clear()
        self.assertEqual(hl.STATE.handles, [])

    def _ops(self, *ids):
        ops = []
        for op_id in ids:
            op = mock.MagicMock()
            op.bl_idname = op_id
            ops.append(op)
        self.bpy.context.window_manager.operators = ops
        return ops

    def test_an_editing_operator_after_the_answer_clears_the_highlight(self):
        hl = self.highlight
        ops = self._ops("MESH_OT_select_all")
        hl.apply({"kind": "viewport_point", "keys": ["M"]})
        self.bpy.app.timers.register.assert_any_call(hl._watch_tick,
                                                     first_interval=hl.WATCH_INTERVAL_S)
        self._ops(*[o.bl_idname for o in ops], "VIEW3D_OT_select")
        self.assertEqual(hl._watch_tick(), hl.WATCH_INTERVAL_S)
        self.assertIsNotNone(hl.STATE.plan)
        self._ops("MESH_OT_select_all", "VIEW3D_OT_select", "MESH_OT_merge")
        self.assertIsNone(hl._watch_tick())
        self.assertIsNone(hl.STATE.plan)

    def test_the_watch_timer_is_removed_with_the_highlight(self):
        hl = self.highlight
        self._ops()
        hl.apply({"kind": "viewport_point", "keys": ["E"]})
        self.bpy.app.timers.is_registered.side_effect = lambda fn: fn is hl._watch_tick
        hl.clear()
        self.bpy.app.timers.unregister.assert_any_call(hl._watch_tick)

    def test_pulse_tick_stops_after_the_highlight(self):
        hl = self.highlight
        hl.STATE.plan = None
        self.assertIsNone(hl._pulse_tick())


    def test_addon_register_adds_the_hotkey_and_the_menu_entry(self):
        sys.modules.pop("blender_copilot", None)
        addon = importlib.import_module("blender_copilot")
        menu = self.bpy.types.UI_MT_button_context_menu
        km = self.bpy.context.window_manager.keyconfigs.addon.keymaps.new.return_value
        addon.register()
        ops = sys.modules["blender_copilot.operators"]
        menu.append.assert_called_once_with(ops.draw_button_menu)
        km.keymap_items.new.assert_called_once()
        addon.unregister()
        menu.remove.assert_called_once_with(ops.draw_button_menu)
        km.keymap_items.remove.assert_called_once()


if __name__ == "__main__":
    unittest.main()
