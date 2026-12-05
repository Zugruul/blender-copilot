"""build_snapshot with fake Blender context objects (no bpy)."""

import unittest
from types import SimpleNamespace as NS

import _paths  # noqa: F401

from blender_copilot.snapshot import build_snapshot


def fake_context(mode="OBJECT", active=None, selected=(), area_type="VIEW_3D",
                 areas=(), operators=()):
    return NS(
        mode=mode,
        active_object=active,
        selected_objects=list(selected),
        area=NS(type=area_type) if area_type else None,
        screen=NS(areas=list(areas)),
        window_manager=NS(operators=list(operators)),
    )


CUBE = NS(name="Cube", type="MESH")


class SnapshotTest(unittest.TestCase):
    def test_object_mode(self):
        props = NS(type="PROPERTIES", spaces=NS(active=NS(context="MODIFIER")))
        ctx = fake_context(
            active=CUBE, selected=[CUBE, NS(name="Light", type="LIGHT")],
            areas=[NS(type="VIEW_3D"), props],
            operators=[NS(bl_idname="OBJECT_OT_select_all"), NS(bl_idname="TRANSFORM_OT_translate")],
        )
        self.assertEqual(build_snapshot(ctx), {
            "mode": "OBJECT",
            "active_object": {"name": "Cube", "type": "MESH"},
            "selected_count": 2,
            "editor": "VIEW_3D",
            "properties_tab": "MODIFIER",
            "last_operator": "TRANSFORM_OT_translate",
        })

    def test_edit_mode_adds_counts(self):
        ctx = fake_context(mode="EDIT_MESH", active=CUBE, selected=[CUBE])
        seen = []

        def stats(obj):
            seen.append(obj)
            return {"verts": 4, "edges": 4, "faces": 1}

        snap = build_snapshot(ctx, edit_stats=stats)
        self.assertEqual(snap["edit_counts"], {"verts": 4, "edges": 4, "faces": 1})
        self.assertEqual(seen, [CUBE])

    def test_edit_stats_failure_is_left_out(self):
        ctx = fake_context(mode="EDIT_MESH", active=CUBE, selected=[CUBE])

        def broken(obj):
            raise RuntimeError("no bmesh")

        self.assertNotIn("edit_counts", build_snapshot(ctx, edit_stats=broken))

    def test_empty_scene(self):
        ctx = fake_context(area_type=None)
        self.assertEqual(build_snapshot(ctx), {
            "mode": "OBJECT",
            "active_object": None,
            "selected_count": 0,
            "editor": None,
            "properties_tab": None,
            "last_operator": None,
        })

    def test_missing_attributes_do_not_raise(self):
        snap = build_snapshot(NS(mode="SCULPT"))
        self.assertEqual(snap["mode"], "SCULPT")
        self.assertEqual(snap["selected_count"], 0)


if __name__ == "__main__":
    unittest.main()
