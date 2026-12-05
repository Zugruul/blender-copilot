"""The bpy modules (operators, highlight, prefs) with mocked Blender modules.

These tests check failure handling only; they do not prove that the drawing
works in a real Blender.
"""

import importlib
import os
import sys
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
        self.operators.STATE.timer_running = False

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


if __name__ == "__main__":
    unittest.main()
