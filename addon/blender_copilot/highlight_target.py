"""Maps a reply's highlight to what the addon draws, and formats panel text. No bpy."""

import textwrap

CLEAR_AFTER_S = 30.0

# Operators that prepare a step (select, look, change mode, open a menu):
# they keep the highlight. Any other operator ends it (finding F6).
KEEP_PREFIXES = (
    "VIEW3D_OT_select", "MESH_OT_select", "OBJECT_OT_select", "VIEW3D_OT_view",
    "VIEW3D_OT_zoom", "VIEW3D_OT_rotate", "VIEW3D_OT_move", "VIEW3D_OT_toggle",
    "VIEW3D_OT_localview", "OBJECT_OT_mode_set", "OBJECT_OT_editmode_toggle", "WM_OT_",
    "SCREEN_OT_", "MESH_OT_hide", "MESH_OT_reveal",
)


def ends_highlight(op_id):
    """True when an operator run means the learner did the step."""
    return bool(op_id) and not op_id.startswith(KEEP_PREFIXES)

# Panel label text, in pixels at scale 1.0, from the V9 measure on Windows
# (Blender 4.5.17, widget font 11 pt, 150 % and 100 %): real answer text is
# 4.8 to 5.66 px a character (blf), so 6.0 keeps a margin; an icon label line
# has 289 px of a 420 px sidebar at 150 %, so the category tabs, the box
# border and padding and the first line's icon take 87 px.
CHAR_PX = 6.0
PANEL_MARGIN_PX = 88.0
MIN_WRAP_CHARS = 10

TAB_NAMES = {
    "TOOL": "Tool",
    "RENDER": "Render",
    "OUTPUT": "Output",
    "SCENE": "Scene",
    "WORLD": "World",
    "COLLECTION": "Collection",
    "OBJECT": "Object",
    "CONSTRAINT": "Object Constraint",
    "MODIFIER": "Modifier",
    "DATA": "Data",
    "MATERIAL": "Material",
    "TEXTURE": "Texture",
    "PARTICLES": "Particles",
    "PHYSICS": "Physics",
}

TAB_ICONS = {
    "OBJECT": "orange square",
    "MODIFIER": "wrench",
    "DATA": "green triangle",
    "MATERIAL": "red sphere",
}

EDITOR_NAMES = {
    "VIEW_3D": "3D Viewport",
    "PROPERTIES": "Properties editor",
    "OUTLINER": "Outliner",
    "NODE_EDITOR": "node editor",
    "IMAGE_EDITOR": "Image Editor",
    "TEXT_EDITOR": "Text Editor",
    "DOPESHEET_EDITOR": "Dope Sheet",
    "GRAPH_EDITOR": "Graph Editor",
}


REGION_TYPES = ("HEADER", "TOOL_HEADER", "TOOLS", "UI", "WINDOW", "NAVIGATION_BAR")

REGION_NAMES = {
    "HEADER": "header",
    "TOOL_HEADER": "tool settings bar",
    "TOOLS": "toolbar",
    "UI": "sidebar",
    "WINDOW": "main region",
    "NAVIGATION_BAR": "tab column",
}


def _empty():
    return {"label": None, "status": None, "ring": False, "outline": None, "show_me_tab": None,
            "hover_area": False, "fallback": None}


def _title(identifier):
    return identifier.replace("_", " ").title()


def _keys(highlight):
    keys = highlight.get("keys")
    if not isinstance(keys, list) or not keys or not all(isinstance(k, str) for k in keys):
        return None
    return " + ".join(keys)


def plan_highlight(highlight):
    """What to draw for a highlight dict from the core. Bad input draws nothing."""
    plan = _empty()
    if not isinstance(highlight, dict):
        return plan
    kind = highlight.get("kind")
    if kind in ("key", "viewport_point"):
        label = _keys(highlight)
        if label is None:
            return plan
        plan["label"] = label
        plan["status"] = "Copilot: press " + label
        plan["ring"] = kind == "viewport_point"
    elif kind == "properties_tab":
        tab = highlight.get("tab")
        if not isinstance(tab, str) or not tab:
            return plan
        plan["outline"] = {"area_type": "PROPERTIES", "region_type": "NAVIGATION_BAR"}
        plan["show_me_tab"] = tab
        name = TAB_NAMES.get(tab, _title(tab))
        plan["status"] = "Copilot: Properties editor > {} tab".format(name)
        icon = " ({})".format(TAB_ICONS[tab]) if tab in TAB_ICONS else ""
        plan["status"] += icon
        plan["fallback"] = (
            "Look for the {} tab{} in the outlined tab column, or click Show me.".format(name, icon)
        )
    elif kind == "editor":
        area_type = highlight.get("area_type")
        if not isinstance(area_type, str) or not area_type:
            return plan
        plan["outline"] = {"area_type": area_type, "region_type": "WINDOW"}
        plan["status"] = "Copilot: look at the " + EDITOR_NAMES.get(area_type, _title(area_type))
    elif kind == "region":
        return _plan_region(highlight, plan)
    elif kind == "hover_area":
        plan["hover_area"] = True
        plan["status"] = "Copilot: look at the outlined area"
    return plan


def _plan_region(highlight, plan):
    area_type = highlight.get("area_type")
    region_type = highlight.get("region_type")
    if not isinstance(area_type, str) or not area_type or region_type not in REGION_TYPES:
        return plan
    label = None
    if "keys" in highlight:
        label = _keys(highlight)
        if label is None:
            return plan
    region_name = REGION_NAMES[region_type]
    editor = EDITOR_NAMES.get(area_type, _title(area_type))
    plan["outline"] = {"area_type": area_type, "region_type": region_type}
    plan["label"] = label
    plan["status"] = "Copilot: look at the outlined " + region_name
    if label:
        plan["status"] += ", press " + label
    if region_type == "TOOLS":
        plan["fallback"] = "The tool is in the outlined toolbar on the left (T shows it)"
        plan["fallback"] += "; its key is {}.".format(label) if label else "."
    elif region_type in ("HEADER", "TOOL_HEADER"):
        plan["fallback"] = "Look for it in the outlined {} of the {}.".format(region_name, editor)
    elif region_type == "UI":
        plan["fallback"] = "Look for it in the outlined sidebar of the {} (N shows it).".format(
            editor)
    return plan


def _latency(ms):
    if ms < 1:
        return "{:.1f} ms".format(ms)
    if ms < 1000:
        return "{:.0f} ms".format(ms)
    return "{:.2f} s".format(ms / 1000)


def format_usage(reply):
    """One line: source, latency, cost and tokens of a reply. A CLI
    (subscription) answer and a router answer have no charge, so they have no
    dollar value."""
    usage = reply.get("usage") or {}
    latency = _latency(float(usage.get("latency_ms") or 0.0))
    cost = usage.get("cost_usd")
    if usage.get("access") == "cli":
        tokens = "{} in / {} out".format(usage.get("input_tokens", 0),
                                         usage.get("output_tokens", 0))
        return "LLM {} · {} · {}".format(usage.get("model", "?"), latency, tokens)
    if reply.get("source") != "llm":
        # A router or shortcut answer never costs money: no dollar value.
        return "{} · {}".format(reply.get("source", "?"), latency)
    if cost is None:
        cost_text = "cost unknown"
    elif cost == 0:
        cost_text = "$0"
    else:
        cost_text = "${:.4f}".format(cost)
    tokens = "{} in / {} out".format(usage.get("input_tokens", 0), usage.get("output_tokens", 0))
    if usage.get("reasoning_tokens"):
        tokens += " ({} reasoning)".format(usage["reasoning_tokens"])
    return "LLM {} · {} · {} · {}".format(usage.get("model", "?"), latency, cost_text, tokens)


def panel_wrap_width(context):
    """Characters per panel label line, so Blender does not cut the text.

    preferences.system.ui_scale is the Resolution Scale times the OS display
    scale (150 % on many Windows laptops); preferences.view.ui_scale is only
    the Resolution Scale, and with it the lines were too long.
    """
    scale = float(context.preferences.system.ui_scale or 0.0)
    if scale <= 0:
        scale = 1.0
    usable = context.region.width - PANEL_MARGIN_PX * scale
    return max(int(usable / (CHAR_PX * scale)), MIN_WRAP_CHARS)


def wrap_text(text, width):
    """Wraps text for panel labels; keeps the line breaks of the answer."""
    lines = []
    for paragraph in text.splitlines():
        lines.extend(textwrap.wrap(paragraph, max(width, 10)) or [""])
    return lines if text else []
