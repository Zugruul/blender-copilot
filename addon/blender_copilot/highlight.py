"""Draws the highlights: key label, selection-centre ring, region outline, status hint.

Only these. Blender's Python API gives no rectangle for one button or one
Properties tab, so the Properties highlight outlines the whole tab column.
"""

import math
import time

import blf
import bpy
import gpu
from bpy_extras.view3d_utils import location_3d_to_region_2d
from gpu_extras.batch import batch_for_shader

from .highlight_target import CLEAR_AFTER_S, plan_highlight

COLOR = (1.0, 0.62, 0.1, 1.0)
RING_RADIUS_PX = 28
LABEL_SIZE = 28

SPACES = {
    "VIEW_3D": "SpaceView3D",
    "PROPERTIES": "SpaceProperties",
    "OUTLINER": "SpaceOutliner",
    "NODE_EDITOR": "SpaceNodeEditor",
    "IMAGE_EDITOR": "SpaceImageEditor",
    "TEXT_EDITOR": "SpaceTextEditor",
    "DOPESHEET_EDITOR": "SpaceDopeSheetEditor",
    "GRAPH_EDITOR": "SpaceGraphEditor",
}


class _State:
    plan = None
    until = 0.0
    handles = []  # (space class, handle, region type)


STATE = _State()


def _active():
    return STATE.plan is not None and time.monotonic() < STATE.until


def _shader():
    return gpu.shader.from_builtin("UNIFORM_COLOR")


def _draw_lines(points, closed=True):
    if closed:
        points = list(points) + [points[0]]
    shader = _shader()
    batch = batch_for_shader(shader, "LINE_STRIP", {"pos": points})
    gpu.state.blend_set("ALPHA")
    gpu.state.line_width_set(3.0)
    shader.uniform_float("color", COLOR)
    batch.draw(shader)
    gpu.state.line_width_set(1.0)
    gpu.state.blend_set("NONE")


def _draw_region_outline():
    if not _active() or STATE.plan["outline"] is None:
        return
    region = bpy.context.region
    w, h, m = region.width, region.height, 2
    _draw_lines([(m, m), (w - m, m), (w - m, h - m), (m, h - m)])


def _selection_centre(context):
    obj = context.active_object
    if obj is None:
        return None
    if context.mode == "EDIT_MESH" and obj.type == "MESH":
        import bmesh

        bm = bmesh.from_edit_mesh(obj.data)
        selected = [v.co for v in bm.verts if v.select]
        if selected:
            total = selected[0].copy()
            for co in selected[1:]:
                total += co
            return obj.matrix_world @ (total / len(selected))
    return obj.matrix_world.translation


def _draw_view3d():
    if not _active():
        return
    context = bpy.context
    region, rv3d = context.region, context.region_data
    plan = STATE.plan
    if plan["ring"] and rv3d is not None:
        centre = _selection_centre(context)
        point = location_3d_to_region_2d(region, rv3d, centre) if centre is not None else None
        if point is not None:
            steps = 48
            ring = [
                (point.x + RING_RADIUS_PX * math.cos(2 * math.pi * i / steps),
                 point.y + RING_RADIUS_PX * math.sin(2 * math.pi * i / steps))
                for i in range(steps)
            ]
            _draw_lines(ring)
    if plan["label"]:
        font = 0
        blf.size(font, LABEL_SIZE)
        blf.color(font, *COLOR)
        width, _height = blf.dimensions(font, plan["label"])
        blf.position(font, (region.width - width) / 2, 60, 0)
        blf.draw(font, plan["label"])


def _add_handler(space_name, fn, region_type):
    space = getattr(bpy.types, space_name, None)
    if space is None:
        return
    try:
        handle = space.draw_handler_add(fn, (), region_type, "POST_PIXEL")
    except (TypeError, ValueError, RuntimeError) as exc:
        print("blender_copilot: no draw handler for {} {}: {}".format(space_name, region_type, exc))
        return
    STATE.handles.append((space, handle, region_type))


def _set_status(text):
    workspace = bpy.context.workspace
    if workspace is not None:
        workspace.status_text_set(text)


def _redraw():
    for window in bpy.context.window_manager.windows:
        if window.screen is None:
            continue
        for area in window.screen.areas:
            area.tag_redraw()


def _expire():
    # A timer callback must not raise: Blender would drop it silently.
    try:
        clear()
    except Exception as exc:
        print("blender_copilot: highlight clear error: {}".format(exc))
    return None


def apply(highlight):
    """Shows a highlight from a reply for CLEAR_AFTER_S seconds."""
    clear()
    plan = plan_highlight(highlight)
    if plan["status"] is None:
        return
    STATE.plan = plan
    STATE.until = time.monotonic() + CLEAR_AFTER_S
    if plan["label"] or plan["ring"]:
        _add_handler("SpaceView3D", _draw_view3d, "WINDOW")
    if plan["outline"] is not None:
        space_name = SPACES.get(plan["outline"]["area_type"])
        if space_name is not None:
            _add_handler(space_name, _draw_region_outline, plan["outline"]["region_type"])
    _set_status(plan["status"])
    bpy.app.timers.register(_expire, first_interval=CLEAR_AFTER_S)
    _redraw()


def clear():
    """Removes every draw handler and the status hint."""
    if bpy.app.timers.is_registered(_expire):
        bpy.app.timers.unregister(_expire)
    for space, handle, region_type in STATE.handles:
        try:
            space.draw_handler_remove(handle, region_type)
        except (TypeError, ValueError, RuntimeError):
            pass
    had_plan = STATE.plan is not None
    STATE.handles = []
    STATE.plan = None
    if had_plan:
        _set_status(None)
        _redraw()
