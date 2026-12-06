"""Builds the context snapshot sent with each question. No bpy import at module level.

Protocol 2 adds the select mode, recent operators with an op_seq counter,
selection details, the screen's area types, and (from the caller) the area
under the mouse and the button the user asked about. Lists and strings are
capped here and again in the core.
"""

MAX_STRING_CHARS = 64
MAX_RECENT_OPERATORS = 5
MAX_MODIFIERS = 8
MAX_AREAS = 12
MAX_TYPES = 8

SELECT_MODES = ("VERT", "EDGE", "FACE")
TOOL_SET_BL_IDNAME = "WM_OT_tool_set_by_id"


def _cut(text):
    if text is None:
        return None
    return str(text)[:MAX_STRING_CHARS]


def bmesh_edit_stats(obj):
    """Selected vertex, edge and face counts of a mesh in Edit Mode."""
    import bmesh  # Only inside Blender.

    bm = bmesh.from_edit_mesh(obj.data)
    return {
        "verts": sum(1 for v in bm.verts if v.select),
        "edges": sum(1 for e in bm.edges if e.select),
        "faces": sum(1 for f in bm.faces if f.select),
    }


def to_operator_id(identifier):
    """MESH_OT_x -> mesh.x; a dotted id stays as it is."""
    if not identifier:
        return None
    if "_OT_" in identifier:
        module, name = identifier.split("_OT_", 1)
        return "{}.{}".format(module.lower(), name)
    return identifier


def to_bl_idname(identifier):
    """mesh.x -> MESH_OT_x; a MESH_OT_x id stays as it is."""
    if not identifier:
        return None
    if "_OT_" in identifier or "." not in identifier:
        return identifier
    module, name = identifier.split(".", 1)
    return "{}_OT_{}".format(module.upper(), name)


def button_info(button_operator, button_prop, button_pointer, label=None):
    """Plain strings for the button under the mouse, or None when nothing is readable.

    A toolbar button runs wm.tool_set_by_id; its tool id is the operator's
    "name" property (for example builtin.extrude_region).
    """
    operator = tool = prop = None
    if button_operator is not None:
        rna = getattr(button_operator, "bl_rna", None)
        identifier = getattr(rna, "identifier", None)
        operator = to_operator_id(identifier)
        if identifier == TOOL_SET_BL_IDNAME:
            tool = getattr(button_operator, "name", None) or None
        if label is None:
            label = getattr(rna, "name", None)
    if button_prop is not None:
        prop_id = getattr(button_prop, "identifier", None)
        owner = getattr(getattr(button_pointer, "bl_rna", None), "identifier", None)
        if prop_id:
            prop = "{}.{}".format(owner, prop_id) if owner else prop_id
        if label is None:
            label = getattr(button_prop, "name", None)
    info = {"operator": _cut(operator), "tool": _cut(tool), "prop": _cut(prop),
            "label": _cut(label) or None}
    if not any(info.values()):
        return None
    return info


def find_hover(areas, x, y):
    """The area and region at window position (x, y).

    areas: [(area type, ui type, x, y, width, height,
             [(region type, x, y, width, height), ...]), ...].
    Edges: x in [x, x + width), y in [y, y + height). A region other than
    WINDOW wins over WINDOW where they overlap (toolbar, header, sidebar).
    """

    def inside(px, py, w, h):
        return px <= x < px + w and py <= y < py + h

    for area_type, ui_type, ax, ay, aw, ah, regions in areas:
        if not inside(ax, ay, aw, ah):
            continue
        hits = [r[0] for r in regions if inside(r[1], r[2], r[3], r[4])]
        others = [r for r in hits if r != "WINDOW"]
        region = others[0] if others else (hits[0] if hits else None)
        return {"area": area_type, "ui_type": ui_type, "region": region}
    return None


def area_tuples(screen):
    """The areas of a bpy screen as plain tuples for find_hover."""
    result = []
    for area in getattr(screen, "areas", None) or ():
        regions = [(r.type, r.x, r.y, r.width, r.height) for r in area.regions]
        result.append((area.type, getattr(area, "ui_type", area.type),
                       area.x, area.y, area.width, area.height, regions))
    return result


class OpCounter:
    """Counts operator runs: +1 each time (len(wm.operators), newest pointer) changes.

    The same operator run twice gives a new entry with a new pointer, so the
    core can see "an operator ran since the step began".
    """

    def __init__(self):
        self.seq = 0
        self._key = None

    def update(self, operators):
        operators = list(operators or ())
        if operators:
            newest = operators[-1]
            pointer = newest.as_pointer() if hasattr(newest, "as_pointer") else id(newest)
            key = (len(operators), pointer)
        else:
            key = (0, None)
        if self._key is not None and key != self._key and operators:
            self.seq += 1
        self._key = key
        return self.seq


OP_COUNTER = OpCounter()


def _properties_tab(screen):
    for area in getattr(screen, "areas", None) or ():
        if getattr(area, "type", None) == "PROPERTIES":
            space = getattr(getattr(area, "spaces", None), "active", None)
            return getattr(space, "context", None)
    return None


def _operators(context):
    operators = getattr(getattr(context, "window_manager", None), "operators", None)
    return list(operators or ())


def _select_mode(context):
    flags = getattr(getattr(context, "tool_settings", None), "mesh_select_mode", None)
    if flags is None:
        return []
    return [name for name, on in zip(SELECT_MODES, flags) if on]


def _selection(context, active):
    types = {}
    for obj in getattr(context, "selected_objects", None) or ():
        key = _cut(getattr(obj, "type", "?"))
        if key in types or len(types) < MAX_TYPES:
            types[key] = types.get(key, 0) + 1
    modifiers = [_cut(m.type) for m in list(getattr(active, "modifiers", None) or ())]
    slots = list(getattr(active, "material_slots", None) or ())
    return {
        "types": types,
        "modifiers": modifiers[:MAX_MODIFIERS],
        "material_slots": len(slots),
        "materials": sum(1 for s in slots if getattr(s, "material", None) is not None),
    }


def build_snapshot(context, edit_stats=bmesh_edit_stats, screen=None, hover=None,
                   button=None, counter=None):
    """A JSON-ready dict of the Blender state that matters for an answer.

    screen: the screen to read areas and the Properties tab from, for a
    timer callback where context.screen may be None.
    """
    counter = OP_COUNTER if counter is None else counter
    active = getattr(context, "active_object", None)
    area = getattr(context, "area", None)
    screen = screen if screen is not None else getattr(context, "screen", None)
    mode = getattr(context, "mode", "")
    operators = _operators(context)
    snap = {
        "mode": mode,
        "active_object": (
            {"name": _cut(active.name), "type": _cut(active.type)} if active else None
        ),
        "selected_count": len(getattr(context, "selected_objects", None) or ()),
        "editor": getattr(area, "type", None),
        "properties_tab": _properties_tab(screen),
        "last_operator": getattr(operators[-1], "bl_idname", None) if operators else None,
        "recent_operators": [
            {"id": _cut(getattr(op, "bl_idname", "")), "name": _cut(getattr(op, "name", ""))}
            for op in operators[-MAX_RECENT_OPERATORS:]
        ],
        "op_seq": counter.update(operators),
        "areas": [
            _cut(getattr(a, "type", "?"))
            for a in list(getattr(screen, "areas", None) or ())[:MAX_AREAS]
        ],
    }
    if active is not None:
        snap["selection"] = _selection(context, active)
    if hover:
        snap["hover"] = hover
    if button:
        snap["button"] = button
    if mode == "EDIT_MESH":
        snap["select_mode"] = _select_mode(context)
        if active is not None and active.type == "MESH" and edit_stats:
            try:
                snap["edit_counts"] = edit_stats(active)
            except Exception as exc:  # A snapshot must never stop a question.
                print("blender_copilot: no edit-mode counts: {}".format(exc))
    return snap


def fingerprint(snap):
    """The snapshot fields that guide checks read: progress is sent only when
    they change."""
    selection = snap.get("selection") or {}
    counts = snap.get("edit_counts") or {}
    return (
        snap.get("mode"),
        tuple(snap.get("select_mode") or ()),
        (counts.get("verts"), counts.get("edges"), counts.get("faces")),
        snap.get("properties_tab"),
        selection.get("materials"),
        snap.get("op_seq"),
    )
