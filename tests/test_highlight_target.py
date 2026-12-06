"""Reply → highlight plan mapping, and panel text helpers (no bpy)."""

import types
import unittest

import _paths  # noqa: F401

from blender_copilot import highlight_target
from blender_copilot.highlight_target import (
    format_usage,
    panel_wrap_width,
    plan_highlight,
    wrap_text,
)


class PlanHighlightTest(unittest.TestCase):
    def test_key(self):
        plan = plan_highlight({"kind": "key", "keys": ["Ctrl", "B"]})
        self.assertEqual(plan["label"], "Ctrl + B")
        self.assertEqual(plan["status"], "Copilot: press Ctrl + B")
        self.assertFalse(plan["ring"])
        self.assertIsNone(plan["outline"])
        self.assertIsNone(plan["show_me_tab"])

    def test_viewport_point(self):
        plan = plan_highlight({"kind": "viewport_point", "keys": ["E"]})
        self.assertTrue(plan["ring"])
        self.assertEqual(plan["label"], "E")

    def test_properties_tab_outlines_the_tab_column_only(self):
        plan = plan_highlight({"kind": "properties_tab", "tab": "MODIFIER"})
        self.assertEqual(plan["outline"], {"area_type": "PROPERTIES", "region_type": "NAVIGATION_BAR"})
        self.assertEqual(plan["show_me_tab"], "MODIFIER")
        self.assertEqual(plan["status"], "Copilot: Properties editor > Modifier tab (wrench)")
        self.assertIsNone(plan["label"])
        self.assertFalse(plan["ring"])

    def test_unknown_tab_name_is_title_case(self):
        plan = plan_highlight({"kind": "properties_tab", "tab": "VIEW_LAYER"})
        self.assertEqual(plan["status"], "Copilot: Properties editor > View Layer tab")

    def test_editor(self):
        plan = plan_highlight({"kind": "editor", "area_type": "OUTLINER"})
        self.assertEqual(plan["outline"], {"area_type": "OUTLINER", "region_type": "WINDOW"})
        self.assertEqual(plan["status"], "Copilot: look at the Outliner")

    def test_none_and_bad_input_give_nothing(self):
        empty = {"label": None, "status": None, "ring": False, "outline": None, "show_me_tab": None,
                 "hover_area": False, "fallback": None}
        for value in (None, {}, {"kind": "none"}, {"kind": "laser"}, {"kind": "key"},
                      {"kind": "key", "keys": "E"}, {"kind": "properties_tab", "tab": 5}, "x"):
            self.assertEqual(plan_highlight(value), empty, value)

    def test_highlight_stays_up_to_30_s(self):
        # Finding F6: 8 s was gone before the learner opened the menu.
        self.assertEqual(highlight_target.CLEAR_AFTER_S, 30.0)

    def test_selection_view_and_mode_operators_keep_the_highlight(self):
        for op_id in ("VIEW3D_OT_select", "VIEW3D_OT_select_box", "MESH_OT_select_all",
                      "MESH_OT_select_mode", "OBJECT_OT_editmode_toggle", "OBJECT_OT_mode_set",
                      "VIEW3D_OT_view_axis", "VIEW3D_OT_toggle_xray", "WM_OT_call_menu", ""):
            self.assertFalse(highlight_target.ends_highlight(op_id), op_id)

    def test_an_editing_operator_ends_the_highlight(self):
        for op_id in ("MESH_OT_merge", "TRANSFORM_OT_resize", "MESH_OT_extrude_region_move",
                      "OBJECT_OT_shade_flat", "MESH_OT_loopcut_slide"):
            self.assertTrue(highlight_target.ends_highlight(op_id), op_id)


class FormatTest(unittest.TestCase):
    def test_router_usage_has_no_cost(self):
        # A router answer never costs money: no dollar value (R5, V7).
        reply = {"source": "router", "usage": {"latency_ms": 0.42, "cost_usd": 0.0}}
        self.assertEqual(format_usage(reply), "router · 0.4 ms")

    def test_llm_usage(self):
        reply = {"source": "llm", "usage": {
            "latency_ms": 1234.0, "model": "grok-4.3", "input_tokens": 1000,
            "output_tokens": 250, "reasoning_tokens": 40, "cost_usd": 0.001875}}
        self.assertEqual(
            format_usage(reply),
            "LLM grok-4.3 · 1.23 s · $0.0019 · 1000 in / 250 out (40 reasoning)",
        )

    def test_unknown_cost(self):
        reply = {"source": "llm", "usage": {"latency_ms": 10.0, "model": "x", "cost_usd": None}}
        self.assertEqual(format_usage(reply), "LLM x · 10 ms · cost unknown · 0 in / 0 out")

    def test_wrap_text_keeps_line_breaks(self):
        self.assertEqual(wrap_text("one two three\nfour", 8), ["one two", "three", "four"])
        self.assertEqual(wrap_text("", 10), [])


def _context(region_width, view_scale, system_scale):
    ns = types.SimpleNamespace
    return ns(
        region=ns(width=region_width),
        preferences=ns(view=ns(ui_scale=view_scale), system=ns(ui_scale=system_scale)),
    )


class PanelWrapWidthTest(unittest.TestCase):
    # Seen on Windows at 150 % display scale: Resolution Scale 1.0, a 364 px
    # sidebar, and Blender cut the answer in the middle ("press E. ...ress E").
    def test_uses_the_system_scale_with_the_os_dpi(self):
        width = panel_wrap_width(_context(364, 1.0, 1.5))
        self.assertLessEqual(width, 30)
        self.assertGreaterEqual(width, 20)

    def test_the_width_comes_from_the_v9_measure(self):
        # Review 1 finding 7. Measured on Windows (Blender 4.5.17, widget font
        # 11 pt): real answer text is at most 5.66 px a character at scale 1;
        # an icon label line has 289 px of a 420 px sidebar at 150 %.
        self.assertEqual(panel_wrap_width(_context(420, 1.0, 1.5)), 32)
        self.assertEqual(panel_wrap_width(_context(280, 1.0, 1.0)), 32)
        for region, scale in ((420, 1.5), (280, 1.0), (300, 1.5), (600, 1.0)):
            chars = panel_wrap_width(_context(region, 1.0, scale))
            usable = region - 87 * scale
            self.assertLessEqual(chars * 5.66 * scale, usable, (region, scale))

    def test_a_larger_scale_gives_fewer_characters(self):
        self.assertLess(panel_wrap_width(_context(400, 1.0, 2.0)),
                        panel_wrap_width(_context(400, 1.0, 1.0)))

    def test_a_narrow_panel_still_gets_a_few_characters(self):
        self.assertEqual(panel_wrap_width(_context(50, 1.0, 1.0)), 10)

    def test_a_bad_scale_counts_as_one(self):
        self.assertEqual(panel_wrap_width(_context(400, 1.0, 0)),
                         panel_wrap_width(_context(400, 1.0, 1.0)))


if __name__ == "__main__":
    unittest.main()
