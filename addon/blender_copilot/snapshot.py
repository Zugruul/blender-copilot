"""Builds the context snapshot sent with each question. No bpy import at module level."""


def bmesh_edit_stats(obj):
    """Selected vertex, edge and face counts of a mesh in Edit Mode."""
    import bmesh  # Only inside Blender.

    bm = bmesh.from_edit_mesh(obj.data)
    return {
        "verts": sum(1 for v in bm.verts if v.select),
        "edges": sum(1 for e in bm.edges if e.select),
        "faces": sum(1 for f in bm.faces if f.select),
    }


def _properties_tab(context):
    screen = getattr(context, "screen", None)
    for area in getattr(screen, "areas", None) or ():
        if getattr(area, "type", None) == "PROPERTIES":
            space = getattr(getattr(area, "spaces", None), "active", None)
            return getattr(space, "context", None)
    return None


def _last_operator(context):
    operators = getattr(getattr(context, "window_manager", None), "operators", None)
    if not operators:
        return None
    return getattr(operators[-1], "bl_idname", None)


def build_snapshot(context, edit_stats=bmesh_edit_stats):
    """A JSON-ready dict of the Blender state that matters for an answer."""
    active = getattr(context, "active_object", None)
    area = getattr(context, "area", None)
    mode = getattr(context, "mode", "")
    snap = {
        "mode": mode,
        "active_object": {"name": active.name, "type": active.type} if active else None,
        "selected_count": len(getattr(context, "selected_objects", None) or ()),
        "editor": getattr(area, "type", None),
        "properties_tab": _properties_tab(context),
        "last_operator": _last_operator(context),
    }
    if mode == "EDIT_MESH" and active is not None and active.type == "MESH" and edit_stats:
        try:
            snap["edit_counts"] = edit_stats(active)
        except Exception as exc:  # A snapshot must never stop a question.
            print("blender_copilot: no edit-mode counts: {}".format(exc))
    return snap
