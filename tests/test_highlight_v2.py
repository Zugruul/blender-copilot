"""Protocol 2 highlight plans: region outlines with a key label, the hovered
area, and the fallback text for targets Blender's API cannot reach (no bpy)."""

import unittest

import _paths  # noqa: F401

from blender_copilot.highlight_target import plan_highlight, wrap_text


class RegionPlanTest(unittest.TestCase):
    def test_toolbar_region_with_keys(self):
        plan = plan_highlight({"kind": "region", "area_type": "VIEW_3D",
                               "region_type": "TOOLS", "keys": ["E"]})
        self.assertEqual(plan["outline"], {"area_type": "VIEW_3D", "region_type": "TOOLS"})
        self.assertEqual(plan["label"], "E")
        self.assertFalse(plan["ring"])
        self.assertEqual(plan["status"], "Copilot: look at the outlined toolbar, press E")
        self.assertEqual(plan["fallback"],
                         "The tool is in the outlined toolbar on the left (T shows it); "
                         "its key is E.")

    def test_header_region_without_keys(self):
        plan = plan_highlight({"kind": "region", "area_type": "VIEW_3D",
                               "region_type": "HEADER"})
        self.assertIsNone(plan["label"])
        self.assertEqual(plan["status"], "Copilot: look at the outlined header")
        self.assertEqual(plan["fallback"],
                         "Look for it in the outlined header of the 3D Viewport.")

    def test_sidebar_region(self):
        plan = plan_highlight({"kind": "region", "area_type": "VIEW_3D", "region_type": "UI"})
        self.assertEqual(plan["fallback"],
                         "Look for it in the outlined sidebar of the 3D Viewport (N shows it).")

    def test_bad_region_draws_nothing(self):
        for value in ({"kind": "region", "area_type": "VIEW_3D", "region_type": "BOGUS"},
                      {"kind": "region", "area_type": "", "region_type": "TOOLS"},
                      {"kind": "region", "area_type": "VIEW_3D", "region_type": "TOOLS",
                       "keys": "E"}):
            self.assertIsNone(plan_highlight(value)["status"], value)

    def test_hover_area(self):
        plan = plan_highlight({"kind": "hover_area"})
        self.assertTrue(plan["hover_area"])
        self.assertEqual(plan["status"], "Copilot: look at the outlined area")
        self.assertIsNone(plan["fallback"])

    def test_properties_tab_fallback_names_show_me(self):
        plan = plan_highlight({"kind": "properties_tab", "tab": "MATERIAL"})
        self.assertEqual(plan["fallback"],
                         "Look for the Material tab (red sphere) in the outlined tab column, "
                         "or click Show me.")

    def test_unknown_kind_has_no_fallback(self):
        self.assertIsNone(plan_highlight({"kind": "sparkle"})["fallback"])

    def test_fallback_and_guide_text_wrap(self):
        plan = plan_highlight({"kind": "region", "area_type": "VIEW_3D",
                               "region_type": "TOOLS", "keys": ["Ctrl", "R"]})
        lines = wrap_text(plan["fallback"], 24)
        self.assertGreater(len(lines), 1)
        self.assertTrue(all(len(line) <= 24 for line in lines))
        step = "Press Alt+A to select nothing, press 3 for face select, then click the top face."
        self.assertTrue(all(len(line) <= 24 for line in wrap_text(step, 24)))


if __name__ == "__main__":
    unittest.main()
