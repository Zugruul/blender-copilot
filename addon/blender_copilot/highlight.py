"""Draws the highlights: key label, selection-centre ring, region outline with an
optional key label, the hovered area, status hint.

Blender's Python API gives no rectangle for one button or one Properties tab,
so those highlights outline the whole region and the panel adds fallback text.
Lines use POLYLINE_UNIFORM_COLOR (wide, anti-aliased); when that shader cannot
be made (it raises SystemError in --background), UNIFORM_COLOR with
line_width_set is used. While a highlight shows, an optional pulse timer
redraws the highlighted areas at 30 fps.
"""

import time

import blf
import bpy
import gpu
from bpy_extras.view3d_utils import location_3d_to_region_2d
from gpu_extras.batch import batch_for_shader

from . import prefs
from .highlight_target import CLEAR_AFTER_S, ends_highlight, plan_highlight
from .overlay_geom import label_box, pulse, rect_outline, ring_points, scaled

COLOR = (1.0, 0.62, 0.1, 1.0)
BOX_COLOR = (0.05, 0.05, 0.05, 0.85)
RING_RADIUS_PX = 28
LABEL_SIZE = 28
LINE_WIDTH_PX = 3.0
PULSE_INTERVAL_S = 1 / 30
WATCH_INTERVAL_S = 0.5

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
    started = 0.0
    handles = []  # (space class, handle, region type)
    hover_area = None  # as_pointer() of the area "Ask here" came from
    newest_op = None  # the newest wm.operators entry when the highlight began


STATE = _State()


def _active():
    return STATE.plan is not None and time.monotonic() < STATE.until


def _ui_scale():
    try:
        return bpy.context.preferences.system.ui_scale
    except AttributeError:
        return 1.0


def _pulse_now():
    if not prefs.pulse_enabled(bpy.context):
        return 1.0, 1.0
    return pulse(time.monotonic() - STATE.started)


def _draw_lines(points, alpha=1.0, closed=True):
    if closed:
        points = list(points) + [points[0]]
    color = (COLOR[0], COLOR[1], COLOR[2], COLOR[3] * alpha)
    width = scaled(LINE_WIDTH_PX, _ui_scale())
    gpu.state.blend_set("ALPHA")
    try:
        shader = gpu.shader.from_builtin("POLYLINE_UNIFORM_COLOR")
        batch = batch_for_shader(shader, "LINE_STRIP", {"pos": points})
        _x, _y, w, h = gpu.state.viewport_get()
        shader.uniform_float("viewportSize", (w, h))
        shader.uniform_float("lineWidth", width)
        shader.uniform_float("color", color)
        batch.draw(shader)
    except (ValueError, SystemError):
        shader = gpu.shader.from_builtin("UNIFORM_COLOR")
        batch = batch_for_shader(shader, "LINE_STRIP", {"pos": points})
        gpu.state.line_width_set(width)
        shader.uniform_float("color", color)
        batch.draw(shader)
        gpu.state.line_width_set(1.0)
    gpu.state.blend_set("NONE")


def _draw_label(text, x, y):
    """A key label on a dark box at (x, y)."""
    font = 0
    blf.size(font, scaled(LABEL_SIZE, _ui_scale()))
    width, height = blf.dimensions(font, text)
    pad = scaled(6, _ui_scale())
    box = label_box(x, y, width, height, pad=pad)
    shader = gpu.shader.from_builtin("UNIFORM_COLOR")
    batch = batch_for_shader(shader, "TRI_FAN", {"pos": box})
    gpu.state.blend_set("ALPHA")
    shader.uniform_float("color", BOX_COLOR)
    batch.draw(shader)
    gpu.state.blend_set("NONE")
    blf.color(font, *COLOR)
    blf.position(font, x, y, 0)
    blf.draw(font, text)


def _draw_region_outline():
    if not _active() or STATE.plan["outline"] is None:
        return
    region = bpy.context.region
    alpha, _scale = _pulse_now()
    _draw_lines(rect_outline(0, 0, region.width, region.height), alpha)
    label = STATE.plan.get("label")
    if label and STATE.plan["outline"]["region_type"] != "WINDOW":
        _draw_label(label, scaled(8, _ui_scale()), region.height / 2)


def _draw_hover_area():
    if not _active() or not STATE.plan.get("hover_area") or STATE.hover_area is None:
        return
    area = bpy.context.area
    if area is None or area.as_pointer() != STATE.hover_area:
        return
    region = bpy.context.region
    alpha, _scale = _pulse_now()
    _draw_lines(rect_outline(0, 0, region.width, region.height, margin=3), alpha)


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
    alpha, grow = _pulse_now()
    if plan["ring"] and rv3d is not None:
        centre = _selection_centre(context)
        point = location_3d_to_region_2d(region, rv3d, centre) if centre is not None else None
        if point is not None:
            radius = scaled(RING_RADIUS_PX, _ui_scale()) * grow
            _draw_lines(ring_points(point.x, point.y, radius), alpha)
    if plan["label"] and plan["outline"] is None:
        font = 0
        blf.size(font, scaled(LABEL_SIZE, _ui_scale()))
        width, _height = blf.dimensions(font, plan["label"])
        _draw_label(plan["label"], (region.width - width) / 2, scaled(60, _ui_scale()))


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


def _highlighted_area_types():
    plan = STATE.plan or {}
    types = set()
    if plan.get("label") or plan.get("ring"):
        types.add("VIEW_3D")
    if plan.get("outline"):
        types.add(plan["outline"]["area_type"])
    return types


def _pulse_tick():
    """Timer: redraws only the highlighted areas while the highlight shows."""
    if not _active():
        return None
    try:
        types = _highlighted_area_types()
        hover = STATE.hover_area if (STATE.plan or {}).get("hover_area") else None
        for window in bpy.context.window_manager.windows:
            if window.screen is None:
                continue
            for area in window.screen.areas:
                if area.type in types or (hover is not None and area.as_pointer() == hover):
                    area.tag_redraw()
    except Exception as exc:  # A timer callback must not raise.
        print("blender_copilot: pulse timer error: {}".format(exc))
    return PULSE_INTERVAL_S


def _newest_operator():
    """(pointer, bl_idname) of the newest wm.operators entry, or None.

    Each read of wm.operators gives new Python objects, so the pointer, not
    the object, tells a new run apart.
    """
    operators = list(getattr(bpy.context.window_manager, "operators", None) or ())
    if not operators:
        return None
    newest = operators[-1]
    return (newest.as_pointer(), len(operators)), getattr(newest, "bl_idname", "")


def _watch_tick():
    """Timer: ends the highlight when a new editing operator ran (F6)."""
    if not _active():
        return None
    try:
        newest = _newest_operator()
        if newest is not None and newest[0] != (STATE.newest_op or (None,))[0]:
            STATE.newest_op = newest
            if ends_highlight(newest[1]):
                clear()
                return None
    except Exception as exc:  # A timer callback must not raise.
        print("blender_copilot: highlight watch error: {}".format(exc))
    return WATCH_INTERVAL_S


def _expire():
    # A timer callback must not raise: Blender would drop it silently.
    try:
        clear()
    except Exception as exc:
        print("blender_copilot: highlight clear error: {}".format(exc))
    return None


def apply(highlight):
    """Shows a highlight from a reply until an editing operator runs, the next
    answer comes, or CLEAR_AFTER_S seconds pass."""
    clear()
    plan = plan_highlight(highlight)
    if plan["status"] is None:
        return
    STATE.plan = plan
    STATE.started = time.monotonic()
    STATE.until = STATE.started + CLEAR_AFTER_S
    if (plan["label"] and plan["outline"] is None) or plan["ring"]:
        _add_handler("SpaceView3D", _draw_view3d, "WINDOW")
    if plan["outline"] is not None:
        space_name = SPACES.get(plan["outline"]["area_type"])
        if space_name is not None:
            _add_handler(space_name, _draw_region_outline, plan["outline"]["region_type"])
    if plan["hover_area"]:
        for space_name in SPACES.values():
            _add_handler(space_name, _draw_hover_area, "WINDOW")
    _set_status(plan["status"])
    bpy.app.timers.register(_expire, first_interval=CLEAR_AFTER_S)
    STATE.newest_op = _newest_operator()
    bpy.app.timers.register(_watch_tick, first_interval=WATCH_INTERVAL_S)
    if prefs.pulse_enabled(bpy.context):
        bpy.app.timers.register(_pulse_tick, first_interval=PULSE_INTERVAL_S)
    _redraw()


def clear():
    """Removes every draw handler, the timers and the status hint."""
    for timer in (_expire, _pulse_tick, _watch_tick):
        if bpy.app.timers.is_registered(timer):
            bpy.app.timers.unregister(timer)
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
