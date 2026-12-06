"""build_snapshot and its helpers with fake Blender context objects (no bpy)."""

import unittest
from types import SimpleNamespace as NS

import _paths  # noqa: F401

from blender_copilot import snapshot
from blender_copilot.snapshot import (
    OpCounter,
    build_snapshot,
    button_info,
    find_hover,
    to_bl_idname,
    to_operator_id,
)


class _Op:
    """A fake wm.operators entry with its own pointer."""

    _next = 1000

    def __init__(self, bl_idname, name=""):
        self.bl_idname = bl_idname
        self.name = name
        _Op._next += 8
        self._ptr = _Op._next

    def as_pointer(self):
        return self._ptr


def fake_context(mode="OBJECT", active=None, selected=(), area_type="VIEW_3D",
                 areas=(), operators=(), select_mode=(True, False, False)):
    return NS(
        mode=mode,
        active_object=active,
        selected_objects=list(selected),
        area=NS(type=area_type) if area_type else None,
        screen=NS(areas=list(areas)),
        window_manager=NS(operators=list(operators)),
        tool_settings=NS(mesh_select_mode=list(select_mode)),
    )


CUBE = NS(name="Cube", type="MESH", modifiers=[], material_slots=[])


class SnapshotTest(unittest.TestCase):
    def test_object_mode(self):
        props = NS(type="PROPERTIES", spaces=NS(active=NS(context="MODIFIER")))
        cube = NS(name="Cube", type="MESH",
                  modifiers=[NS(type="SUBSURF")],
                  material_slots=[NS(material=NS(name="Material")), NS(material=None)])
        ctx = fake_context(
            active=cube, selected=[cube, NS(name="Light", type="LIGHT")],
            areas=[NS(type="VIEW_3D"), props],
            operators=[_Op("OBJECT_OT_select_all", "(De)select All"),
                       _Op("TRANSFORM_OT_translate", "Move")],
        )
        snap = build_snapshot(ctx, counter=OpCounter())
        self.assertEqual(snap["mode"], "OBJECT")
        self.assertEqual(snap["active_object"], {"name": "Cube", "type": "MESH"})
        self.assertEqual(snap["selected_count"], 2)
        self.assertEqual(snap["editor"], "VIEW_3D")
        self.assertEqual(snap["properties_tab"], "MODIFIER")
        self.assertEqual(snap["last_operator"], "TRANSFORM_OT_translate")
        self.assertEqual(snap["recent_operators"], [
            {"id": "OBJECT_OT_select_all", "name": "(De)select All"},
            {"id": "TRANSFORM_OT_translate", "name": "Move"},
        ])
        self.assertEqual(snap["op_seq"], 0)
        self.assertEqual(snap["selection"], {
            "types": {"MESH": 1, "LIGHT": 1}, "modifiers": ["SUBSURF"],
            "material_slots": 2, "materials": 1,
        })
        self.assertEqual(snap["areas"], ["VIEW_3D", "PROPERTIES"])
        self.assertNotIn("select_mode", snap)

    def test_edit_mode_adds_counts_and_select_mode(self):
        ctx = fake_context(mode="EDIT_MESH", active=CUBE, selected=[CUBE],
                           select_mode=(False, True, True))
        seen = []

        def stats(obj):
            seen.append(obj)
            return {"verts": 4, "edges": 4, "faces": 1}

        snap = build_snapshot(ctx, edit_stats=stats)
        self.assertEqual(snap["edit_counts"], {"verts": 4, "edges": 4, "faces": 1})
        self.assertEqual(snap["select_mode"], ["EDGE", "FACE"])
        self.assertEqual(seen, [CUBE])

    def test_edit_stats_failure_is_left_out(self):
        ctx = fake_context(mode="EDIT_MESH", active=CUBE, selected=[CUBE])

        def broken(obj):
            raise RuntimeError("no bmesh")

        self.assertNotIn("edit_counts", build_snapshot(ctx, edit_stats=broken))

    def test_empty_scene(self):
        ctx = fake_context(area_type=None)
        snap = build_snapshot(ctx)
        self.assertIsNone(snap["active_object"])
        self.assertEqual(snap["selected_count"], 0)
        self.assertIsNone(snap["editor"])
        self.assertIsNone(snap["properties_tab"])
        self.assertIsNone(snap["last_operator"])
        self.assertEqual(snap["recent_operators"], [])

    def test_missing_attributes_do_not_raise(self):
        snap = build_snapshot(NS(mode="SCULPT"))
        self.assertEqual(snap["mode"], "SCULPT")
        self.assertEqual(snap["selected_count"], 0)

    def test_explicit_screen_without_area_or_screen_in_context(self):
        props = NS(type="PROPERTIES", spaces=NS(active=NS(context="MATERIAL")))
        ctx = NS(mode="OBJECT", area=None, screen=None, active_object=None)
        snap = build_snapshot(ctx, screen=NS(areas=[NS(type="VIEW_3D"), props]))
        self.assertEqual(snap["properties_tab"], "MATERIAL")
        self.assertEqual(snap["areas"], ["VIEW_3D", "PROPERTIES"])

    def test_caps(self):
        ops = [_Op("OP_{}".format(i), "x" * 100) for i in range(9)]
        ctx = fake_context(operators=ops, areas=[NS(type="A{}".format(i)) for i in range(20)],
                           active=NS(name="n" * 100, type="MESH",
                                     modifiers=[NS(type="M{}".format(i)) for i in range(12)],
                                     material_slots=[]))
        snap = build_snapshot(ctx)
        self.assertEqual(len(snap["recent_operators"]), 5)
        self.assertEqual(snap["recent_operators"][-1]["id"], "OP_8")
        self.assertEqual(len(snap["recent_operators"][0]["name"]), 64)
        self.assertEqual(len(snap["areas"]), 12)
        self.assertEqual(len(snap["selection"]["modifiers"]), 8)
        self.assertEqual(len(snap["active_object"]["name"]), 64)

    def test_hover_and_button_pass_through(self):
        hover = {"area": "PROPERTIES", "ui_type": "PROPERTIES", "region": "WINDOW"}
        button = {"operator": "wm.tool_set_by_id", "tool": "builtin.extrude_region",
                  "prop": None, "label": "Extrude Region"}
        snap = build_snapshot(fake_context(), hover=hover, button=button)
        self.assertEqual(snap["hover"], hover)
        self.assertEqual(snap["button"], button)


class OpCounterTest(unittest.TestCase):
    def test_same_operator_twice_counts_twice(self):
        counter = OpCounter()
        ops = []
        self.assertEqual(counter.update(ops), 0)
        ops.append(_Op("MESH_OT_merge"))
        self.assertEqual(counter.update(ops), 1)
        self.assertEqual(counter.update(ops), 1, "no change, no count")
        ops.append(_Op("MESH_OT_merge"))
        self.assertEqual(counter.update(ops), 2)

    def test_a_full_list_still_counts_by_pointer(self):
        counter = OpCounter()
        ops = [_Op("A"), _Op("B")]
        counter.update(ops)
        ops = [ops[1], _Op("B")]  # same length, the newest entry is new
        self.assertEqual(counter.update(ops), 1)


class FindHoverTest(unittest.TestCase):
    # (area type, ui type, x, y, width, height, [(region type, x, y, w, h)])
    AREAS = [
        ("VIEW_3D", "VIEW_3D", 0, 0, 100, 100,
         [("WINDOW", 0, 0, 100, 100), ("TOOLS", 0, 0, 20, 100), ("HEADER", 0, 90, 100, 10)]),
        ("PROPERTIES", "PROPERTIES", 100, 0, 50, 100, [("WINDOW", 100, 0, 50, 100)]),
    ]

    def test_inside_and_overlap(self):
        self.assertEqual(find_hover(self.AREAS, 50, 50),
                         {"area": "VIEW_3D", "ui_type": "VIEW_3D", "region": "WINDOW"})
        self.assertEqual(find_hover(self.AREAS, 10, 50)["region"], "TOOLS")
        self.assertEqual(find_hover(self.AREAS, 50, 95)["region"], "HEADER")

    def test_edges(self):
        self.assertEqual(find_hover(self.AREAS, 0, 0)["area"], "VIEW_3D")
        self.assertEqual(find_hover(self.AREAS, 100, 0)["area"], "PROPERTIES")
        self.assertEqual(find_hover(self.AREAS, 149, 99)["area"], "PROPERTIES")

    def test_outside_every_area(self):
        self.assertIsNone(find_hover(self.AREAS, 150, 0))
        self.assertIsNone(find_hover(self.AREAS, -1, 5))
        self.assertIsNone(find_hover([], 1, 1))


class ButtonInfoTest(unittest.TestCase):
    def test_operator_ids_both_ways(self):
        self.assertEqual(to_operator_id("MESH_OT_extrude_region_move"), "mesh.extrude_region_move")
        self.assertEqual(to_operator_id("mesh.bevel"), "mesh.bevel")
        self.assertEqual(to_bl_idname("mesh.bevel"), "MESH_OT_bevel")
        self.assertEqual(to_bl_idname("MESH_OT_bevel"), "MESH_OT_bevel")
        self.assertIsNone(to_operator_id(None))

    def test_toolbar_button_gives_the_tool_id(self):
        op = NS(bl_rna=NS(identifier="WM_OT_tool_set_by_id", name="Set Tool by Name"),
                name="builtin.extrude_region")
        info = button_info(op, None, None, label="Extrude Region")
        self.assertEqual(info, {"operator": "wm.tool_set_by_id",
                                "tool": "builtin.extrude_region",
                                "prop": None, "label": "Extrude Region"})

    def test_operator_button(self):
        op = NS(bl_rna=NS(identifier="MESH_OT_bevel", name="Bevel"))
        info = button_info(op, None, None)
        self.assertEqual(info["operator"], "mesh.bevel")
        self.assertIsNone(info["tool"])
        self.assertEqual(info["label"], "Bevel")

    def test_property_button(self):
        prop = NS(identifier="location", name="Location")
        pointer = NS(bl_rna=NS(identifier="Object"))
        info = button_info(None, prop, pointer)
        self.assertEqual(info["prop"], "Object.location")
        self.assertEqual(info["label"], "Location")
        self.assertIsNone(info["operator"])

    def test_nothing_readable(self):
        self.assertIsNone(button_info(None, None, None))


class ModuleTest(unittest.TestCase):
    def test_caps_follow_the_core(self):
        self.assertEqual(snapshot.MAX_STRING_CHARS, 64)
        self.assertEqual(snapshot.MAX_RECENT_OPERATORS, 5)


if __name__ == "__main__":
    unittest.main()
