"""Smoke test of the addon zip in a real Blender (4.2+), run in background mode.

Run it through scripts/smoke.sh, or:

    BLENDER_USER_RESOURCES=<temp dir> BLENDER_USER_SCRIPTS=<temp dir>/scripts \\
    BLENDER_USER_CONFIG=<temp dir>/config \\
    blender --background --factory-startup --python-exit-code 1 \\
        --python scripts/smoke_blender.py -- --zip dist/blender_copilot-0.1.0.zip \\
        --core target/release/copilot-cli

It refuses to run unless BLENDER_USER_SCRIPTS is set and Blender uses it, so
the zip never goes into your real Blender config. It prints one PASS or FAIL
line per check and exits 1 when a check fails. The LLM check runs only when
XAI_API_KEY is set; the key value is never printed.
"""

import argparse
import json
import os
import sys
import time
import traceback

import bpy

MODULE = "blender_copilot"
ROUTER_QUESTION = "how do I extrude?"
ROUTER_SHORTCUT = "press E"
TAB_QUESTION = "how do I add a modifier?"
LLM_QUESTION = "In one sentence: why would a normal map look inverted in Eevee?"
ROUTER_TIMEOUT_S = 10.0
LLM_TIMEOUT_S = 60.0

RESULTS = []


def check(name):
    """Runs a check function; records PASS, or FAIL with the error."""

    def wrap(fn):
        try:
            detail = fn()
        except Exception as exc:  # A failed check must not stop the others.
            line = "FAIL {}: {}: {}".format(name, type(exc).__name__, exc)
            print(line)
            traceback.print_exc(file=sys.stdout)
            RESULTS.append(False)
            return None
        print("PASS {}{}".format(name, ": " + detail if detail else ""))
        RESULTS.append(True)
        return detail

    return wrap


def expect(condition, message):
    if not condition:
        raise AssertionError(message)


def parse_args():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    parser = argparse.ArgumentParser(prog="smoke_blender.py")
    parser.add_argument("--zip", required=True, help="addon zip from scripts/package_addon.py")
    parser.add_argument("--core", required=True, help="copilot-cli binary")
    return parser.parse_args(argv)


# -- Blender context helpers ---------------------------------------------------


def _window():
    return bpy.context.window_manager.windows[0]


def _area(area_type):
    for area in _window().screen.areas:
        if area.type == area_type:
            return area
    raise AssertionError("no {} area in the default screen".format(area_type))


def _region(area, region_type):
    for region in area.regions:
        if region.type == region_type:
            return region
    raise AssertionError("no {} region in the {} area".format(region_type, area.type))


def _override(area_type, region_type="WINDOW"):
    area = _area(area_type)
    return bpy.context.temp_override(window=_window(), area=area, region=_region(area, region_type))


# -- A layout that checks what the panel draws ---------------------------------

ICONS = set(bpy.types.UILayout.bl_rna.functions["label"].parameters["icon"].enum_items.keys())


def _check_icon(icon):
    expect(icon in ICONS, "unknown icon {!r}".format(icon))


class _OperatorProps:
    """Accepts only the operator's own properties, as Blender does."""

    def __init__(self, rna):
        object.__setattr__(self, "_names", set(rna.properties.keys()))

    def __setattr__(self, name, value):
        expect(name in self._names, "operator has no property {!r}".format(name))


class CheckLayout:
    """Stands in for bpy.types.UILayout: checks props, operators and icons."""

    def __init__(self, calls):
        self.calls = calls

    def _child(self, *args, **kwargs):
        return CheckLayout(self.calls)

    row = column = box = split = _child

    def prop(self, data, prop, text=None, icon="NONE", **kwargs):
        expect(prop in data.bl_rna.properties.keys(),
               "{} has no property {!r}".format(type(data).__name__, prop))
        _check_icon(icon)
        self.calls.append(("prop", prop))

    def label(self, text="", icon="NONE", **kwargs):
        _check_icon(icon)
        self.calls.append(("label", text))

    def operator(self, idname, text=None, icon="NONE", **kwargs):
        _check_icon(icon)
        module, name = idname.split(".")
        expect(name in dir(getattr(bpy.ops, module)), "unknown operator {!r}".format(idname))
        self.calls.append(("operator", idname))
        return _OperatorProps(getattr(getattr(bpy.ops, module), name).get_rna_type())


def draw_panel():
    """Calls the panel's draw() with a checking layout, in the sidebar context."""
    panel_cls = bpy.types.VIEW3D_PT_copilot
    calls = []
    fake = type("PanelSelf", (), {"layout": CheckLayout(calls)})()
    with _override("VIEW_3D", "UI"):
        context = bpy.context
        poll = getattr(panel_cls, "poll", None)
        expect(poll is None or poll(context), "panel poll() is False in the 3D Viewport")
        panel_cls.draw(fake, context)
    return calls


# -- Core round trips through the addon ----------------------------------------


def ask_through_addon(question, timeout_s):
    """Runs the Ask operator and pumps the reply queue as the timer would."""
    ops = sys.modules[MODULE + ".operators"]
    wm = bpy.context.window_manager
    wm.copilot_question = question
    before = len(ops.STATE.messages)
    with _override("VIEW_3D"):
        result = bpy.ops.copilot.ask()
    expect(result == {"FINISHED"}, "copilot.ask returned {}".format(result))
    client = ops.STATE.client
    expect(client is not None, "no core client after Ask")
    pending_calls = draw_panel()  # Draws the "Thinking..." line, or the answer if it came.
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        for event in client.poll():
            ops._handle(event)  # Not _poll(): an error here must fail the check.
        if not client.pending():
            break
        time.sleep(0.02)
    expect(not client.pending(), "no reply after {:g} s".format(timeout_s))
    new = ops.STATE.messages[before:]
    expect([m["role"] for m in new][:1] == ["you"], "no question entry: {}".format(new))
    expect(len(new) == 2, "expected the question and one answer, got {}".format(new))
    return new[1], pending_calls



# -- Protocol 2 checks ---------------------------------------------------------


def _ops():
    return sys.modules[MODULE + ".operators"]


def pump(timeout_s=ROUTER_TIMEOUT_S):
    """Handles replies as the timer would, until no request waits."""
    ops = _ops()
    client = ops.STATE.client
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        for event in client.poll():
            ops._handle(event)
        if not client.pending():
            return
        time.sleep(0.02)
    raise AssertionError("no reply after {:g} s".format(timeout_s))


def run_and_answer(run, timeout_s=ROUTER_TIMEOUT_S):
    """Runs an operator call that sends a question; returns the new answer entry."""
    ops = _ops()
    before = len(ops.STATE.messages)
    result = run()
    expect(result == {"FINISHED"}, "operator returned {}".format(result))
    pump(timeout_s)
    new = ops.STATE.messages[before:]
    expect(len(new) == 2, "expected the question and one answer, got {}".format(new))
    return new[1]


def ask(question, area="VIEW_3D", timeout_s=ROUTER_TIMEOUT_S):
    bpy.context.window_manager.copilot_question = question

    def run():
        with _override(area):
            return bpy.ops.copilot.ask()

    return run_and_answer(run, timeout_s)


def _menu_funcs():
    draw = bpy.types.UI_MT_button_context_menu.draw
    return list(getattr(draw, "_draw_funcs", None) or ())


def _addon_keymap_items():
    keyconfig = bpy.context.window_manager.keyconfigs.addon
    if keyconfig is None:
        return None
    keymap = keyconfig.keymaps.get("Window")
    if keymap is None:
        return []
    return [item for item in keymap.keymap_items if item.idname == "copilot.ask_here"]


def _default_keymaps():
    import importlib.util

    path = os.path.join(bpy.utils.system_resource("SCRIPTS"), "presets", "keyconfig",
                        "keymap_data", "blender_default.py")
    spec = importlib.util.spec_from_file_location("copilot_blender_default", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.generate_keymaps(module.Params())


def _select_top_face():
    import bmesh

    obj = bpy.context.active_object
    bm = bmesh.from_edit_mesh(obj.data)
    top = max(bm.faces, key=lambda f: f.calc_center_median().z)
    for face in bm.faces:
        face.select_set(False)
    top.select_set(True)
    bm.select_flush_mode()
    bmesh.update_edit_mesh(obj.data)


def v2_checks(core_path):
    import subprocess

    ops = _ops()
    snapshot = sys.modules[MODULE + ".snapshot"]
    highlight = sys.modules[MODULE + ".highlight"]

    @check("v2 1: hotkey item and button menu entry registered")
    def _():
        expect(ops.draw_button_menu in _menu_funcs(), "menu draw function missing")
        items = _addon_keymap_items()
        if items is None:
            return "menu ok; no addon keyconfig in --background, keymap item not checked"
        expect(len(items) == 1, "keymap items {!r}".format(items))
        item = items[0]
        return "{}{}{}".format("Ctrl+" if item.ctrl else "", "Alt+" if item.alt else "", item.type)

    @check("v2 2: the hotkey is free in Blender's default keymap")
    def _():
        key, mods = ops.choose_hotkey(set())
        want = (key, bool(mods.get("ctrl")), bool(mods.get("alt")), bool(mods.get("shift")))
        clashes = []
        for name, _args, data in _default_keymaps():
            for entry in data.get("items") or ():
                spec = entry[1] if len(entry) > 1 and isinstance(entry[1], dict) else {}
                if spec.get("type") != key:
                    continue
                mods_any = spec.get("any", False)
                have = (spec.get("type"), bool(spec.get("ctrl")), bool(spec.get("alt")),
                        bool(spec.get("shift")))
                if mods_any or have == want:
                    clashes.append("{}: {}".format(name, entry[0]))
        expect(not clashes, "bound: {}".format(clashes))
        return "{} is free".format(want)

    @check("v2 3: snapshot v2 fields")
    def _():
        with _override("VIEW_3D"):
            snap = snapshot.build_snapshot(bpy.context)
            expect(isinstance(snap["recent_operators"], list), "recent_operators")
            expect(isinstance(snap["areas"], list) and "PROPERTIES" in snap["areas"],
                   "areas {!r}".format(snap["areas"]))
            bpy.ops.object.mode_set(mode="EDIT")
            bpy.ops.mesh.select_mode(type="VERT")
            try:
                edit = snapshot.build_snapshot(bpy.context)
            finally:
                bpy.ops.object.mode_set(mode="OBJECT")
            bpy.ops.object.modifier_add(type="SUBSURF")
            try:
                mods = snapshot.build_snapshot(bpy.context)["selection"]["modifiers"]
            finally:
                bpy.ops.object.modifier_remove(modifier=bpy.context.active_object.modifiers[0].name)
        expect(edit["select_mode"] == ["VERT"], "select_mode {!r}".format(edit["select_mode"]))
        expect(mods == ["SUBSURF"], "modifiers {!r}".format(mods))
        props = _area("PROPERTIES")
        hover = snapshot.find_hover(snapshot.area_tuples(_window().screen),
                                    props.x + props.width // 2, props.y + props.height // 2)
        expect(hover and hover["area"] == "PROPERTIES", "hover {!r}".format(hover))
        return "select_mode={} modifiers={} hover={}".format(edit["select_mode"], mods, hover)

    @check("v2 4: pong protocol 2")
    def _():
        expect(sys.modules[MODULE + ".core_client"].PROTOCOL_VERSION == 2, "addon protocol")
        out = subprocess.run([core_path, "serve", "--stdio"], input='{"type":"ping","id":1}\n',
                             capture_output=True, text=True, timeout=10).stdout
        pong = json.loads(out.splitlines()[0])
        expect(pong["protocol"] == 2 and pong["min_protocol"] == 1, "pong {!r}".format(pong))
        return out.strip()

    @check("v2 5 and 8: toolbar button and operator route; TOOLS outline and pulse timer")
    def _():
        with _override("VIEW_3D"):
            bpy.ops.object.mode_set(mode="EDIT")
        try:
            answer = run_and_answer(lambda: bpy.ops.copilot.explain_button(
                tool_id="builtin.extrude_region", operator_id="wm.tool_set_by_id",
                label="Extrude Region"))
            plan = highlight.STATE.plan
            handles = [(space.__name__, region) for space, _h, region in highlight.STATE.handles]
            pulsing = bpy.app.timers.is_registered(highlight._pulse_tick)
            by_operator = run_and_answer(lambda: bpy.ops.copilot.explain_button(
                operator_id="mesh.extrude_region_move"))
        finally:
            with _override("VIEW_3D"):
                bpy.ops.copilot.clear_highlight()
                bpy.ops.object.mode_set(mode="OBJECT")
        expect("press E" in answer["text"], "text {!r}".format(answer["text"]))
        expect(answer["meta"].startswith("router"), "meta {!r}".format(answer["meta"]))
        expect(plan["outline"] == {"area_type": "VIEW_3D", "region_type": "TOOLS"},
               "plan {!r}".format(plan))
        expect(handles == [("SpaceView3D", "TOOLS")], "handles {!r}".format(handles))
        expect(pulsing, "no pulse timer")
        expect(not highlight.STATE.handles and highlight.STATE.plan is None, "not cleared")
        expect(not bpy.app.timers.is_registered(highlight._pulse_tick), "pulse timer left")
        expect("press E" in by_operator["text"], "operator text {!r}".format(by_operator["text"]))
        return answer["text"][:60]

    @check("v2 6: Ask here keeps the area under the mouse")
    def _():
        props = _area("PROPERTIES")
        run_and_answer(lambda: bpy.ops.copilot.ask_here(
            "EXEC_DEFAULT", question="what is this editor",
            mouse_x=props.x + props.width // 2, mouse_y=props.y + props.height // 2))
        hover = ops.STATE.last_snapshot.get("hover")
        expect(hover and hover["area"] == "PROPERTIES", "hover {!r}".format(hover))
        return "hover={}".format(hover)

    @check("v2 7: memory and New chat")
    def _():
        bpy.ops.copilot.new_chat()
        pump()
        ask("how do I bevel?")
        ask("how do I inset?")
        expect(ops.STATE.memory["turns"] == 2, "memory {!r}".format(ops.STATE.memory))
        expect(bpy.ops.copilot.new_chat() == {"FINISHED"}, "new_chat")
        expect(ops.STATE.messages == [] and ops.STATE.memory is None, "not cleared")
        pump()
        ask("how do I bevel?")
        expect(ops.STATE.memory["turns"] == 1, "memory {!r}".format(ops.STATE.memory))
        return ops.memory_line(ops.STATE.memory)

    @check("v2 10: beginner words")
    def _():
        with _override("VIEW_3D"):
            bpy.ops.object.mode_set(mode="EDIT")
        try:
            top = ask("make the top smaller")
        finally:
            with _override("VIEW_3D"):
                bpy.ops.object.mode_set(mode="OBJECT")
        flat = ask("make faces look flat")
        view = ask("make the view smaller")
        expect(top["meta"].startswith("router") and "press S" in top["text"],
               "top {!r}".format(top))
        expect(flat["meta"].startswith("router") and "Shade Flat" in flat["text"],
               "flat {!r}".format(flat))
        expect(not view["meta"].startswith("router"), "view {!r}".format(view))
        return "top/flat by router, view by {}".format(view["meta"] or view["role"])

    @check("v2 11: make_point guide on the factory cube")
    def _():
        bpy.ops.copilot.new_chat()
        pump()
        ask("make it pointy")
        guide = ops.STATE.guide
        expect(guide is not None and guide["step"] == 1, "guide {!r}".format(guide))
        calls = draw_panel()
        for idname in ("copilot.guide_back", "copilot.guide_next", "copilot.guide_stop"):
            expect(("operator", idname) in calls, "panel has no {}: {}".format(idname, calls))
        client = ops.STATE.client
        with _override("VIEW_3D"):
            bpy.ops.object.mode_set(mode="EDIT")
            client.progress(guide["id"], snapshot.build_snapshot(bpy.context))
            pump()
            expect(ops.STATE.guide["step"] == 2, "after Tab {!r}".format(ops.STATE.guide))
            bpy.ops.mesh.select_mode(type="FACE")
            _select_top_face()
            client.progress(guide["id"], snapshot.build_snapshot(bpy.context))
            pump()
            expect(ops.STATE.guide["step"] == 3, "after top face {!r}".format(ops.STATE.guide))
            start = snapshot.build_snapshot(bpy.context)
            bpy.ops.mesh.merge(type="CENTER")
            snap = snapshot.build_snapshot(bpy.context)
            # --background keeps no operator log: set what a window would show.
            snap["op_seq"] = start["op_seq"] + 1
            snap["recent_operators"] = [{"id": "MESH_OT_merge", "name": "Merge"}]
            client.progress(guide["id"], snap)
            pump()
            bpy.ops.object.mode_set(mode="OBJECT")
        expect(ops.STATE.guide is None, "guide not done {!r}".format(ops.STATE.guide))
        mesh = bpy.context.active_object.data
        expect(len(mesh.vertices) == 5, "{} vertices".format(len(mesh.vertices)))
        top = max(mesh.vertices, key=lambda v: v.co.z)
        expect(abs(top.co.x) < 1e-5 and abs(top.co.y) < 1e-5, "top {!r}".format(tuple(top.co)))
        return "5 vertices, top at {}".format(tuple(round(c, 3) for c in top.co))

    @check("v2 12: guide timer snapshot outside a panel")
    def _():
        ops.STATE.guide = {"id": "g-smoke", "title": "t", "step": 1, "total": 1, "steps": []}
        try:
            with bpy.context.temp_override(window=_window(), screen=_window().screen):
                ops._guide_tick()
            ops._guide_tick()
            props = _area("PROPERTIES").spaces.active
            old = props.context
            props.context = "MATERIAL"
            try:
                snap = ops._guide_snapshot()
            finally:
                props.context = old
        finally:
            ops.STATE.guide = None
            pump()
        expect(snap["properties_tab"] == "MATERIAL", "tab {!r}".format(snap["properties_tab"]))
        return "properties_tab={}".format(snap["properties_tab"])

    if os.environ.get("XAI_API_KEY"):
        @check("v2 13: LLM memory and a follow-up")
        def _():
            bpy.ops.copilot.new_chat()
            pump()
            first = ask("In one sentence: what is a normal map?", timeout_s=LLM_TIMEOUT_S)
            second = ask("In one sentence: what is a bump map?", timeout_s=LLM_TIMEOUT_S)
            follow = ask("and why?", timeout_s=LLM_TIMEOUT_S)
            tokens = [int(m["meta"].split(" in /")[0].split()[-1]) for m in (first, second)]
            expect(tokens[1] > tokens[0], "input tokens {}".format(tokens))
            expect(follow["meta"].startswith("LLM"), "follow-up {!r}".format(follow["meta"]))
            return "input tokens {} -> {}".format(*tokens)
    else:
        print("v2 13 skipped: XAI_API_KEY not set")


def main():
    args = parse_args()
    user_scripts = os.environ.get("BLENDER_USER_SCRIPTS", "")
    actual = os.path.realpath(bpy.utils.user_resource("SCRIPTS"))
    if not user_scripts or not actual.startswith(os.path.realpath(user_scripts)):
        print("FAIL isolation: set BLENDER_USER_SCRIPTS to a temporary folder "
              "(Blender uses {}); nothing was installed".format(actual))
        sys.exit(2)
    zip_path = os.path.abspath(args.zip)
    core_path = os.path.abspath(args.core)
    print("Blender {} · zip {} · core {}".format(bpy.app.version_string, zip_path, core_path))

    @check("install zip")
    def _():
        result = bpy.ops.preferences.addon_install(filepath=zip_path, overwrite=True)
        expect(result == {"FINISHED"}, "addon_install returned {}".format(result))
        installed = os.path.join(bpy.utils.user_resource("SCRIPTS"), "addons", MODULE, "__init__.py")
        expect(os.path.isfile(installed), "{} is missing".format(installed))
        return installed

    @check("enable addon")
    def _():
        result = bpy.ops.preferences.addon_enable(module=MODULE)
        expect(result == {"FINISHED"}, "addon_enable returned {}".format(result))
        expect(MODULE in bpy.context.preferences.addons, "addon is not in Preferences")

    @check("register: operators, panel, preferences, property")
    def _():
        for name in ("COPILOT_OT_ask", "COPILOT_OT_show_me", "COPILOT_OT_clear_highlight",
                     "COPILOT_OT_ask_here", "COPILOT_OT_explain_button", "COPILOT_OT_new_chat",
                     "COPILOT_OT_guide_back", "COPILOT_OT_guide_next", "COPILOT_OT_guide_stop",
                     "VIEW3D_PT_copilot"):
            expect(hasattr(bpy.types, name), "bpy.types.{} is missing".format(name))
        for op in ("ask", "show_me", "clear_highlight", "ask_here", "explain_button", "new_chat",
                   "guide_back", "guide_next", "guide_stop"):
            expect(op in dir(bpy.ops.copilot), "bpy.ops.copilot.{} is missing".format(op))
        expect(bpy.types.VIEW3D_PT_copilot.bl_category == "Copilot", "panel tab is not Copilot")
        prefs = bpy.context.preferences.addons[MODULE].preferences
        expect(prefs is not None and hasattr(prefs, "core_path"), "no core_path preference")
        expect(hasattr(bpy.context.window_manager, "copilot_question"), "no copilot_question")

    @check("preferences: Core path")
    def _():
        bpy.context.preferences.addons[MODULE].preferences.core_path = core_path
        resolved = sys.modules[MODULE + ".prefs"].core_path(bpy.context)
        expect(resolved == core_path, "core_path() gave {!r}".format(resolved))
        return resolved

    @check("panel draws (empty chat)")
    def _():
        calls = draw_panel()
        expect(("prop", "copilot_question") in calls, "no question field: {}".format(calls))
        expect(("operator", "copilot.ask") in calls, "no Ask button: {}".format(calls))
        return "{} layout calls".format(len(calls))

    @check("snapshot: Object Mode, default cube")
    def _():
        build = sys.modules[MODULE + ".snapshot"].build_snapshot
        with _override("VIEW_3D"):
            snap = build(bpy.context)
        expect(snap["mode"] == "OBJECT", "mode {!r}".format(snap["mode"]))
        expect(snap["active_object"] == {"name": "Cube", "type": "MESH"},
               "active {!r}".format(snap["active_object"]))
        expect(snap["selected_count"] == 1, "selected {!r}".format(snap["selected_count"]))
        expect(snap["editor"] == "VIEW_3D", "editor {!r}".format(snap["editor"]))
        expect(isinstance(snap["properties_tab"], str), "tab {!r}".format(snap["properties_tab"]))
        return "mode={mode} active={active_object[name]} selected={selected_count} " \
               "editor={editor} tab={properties_tab}".format(**snap)

    @check("snapshot: Edit Mode counts")
    def _():
        build = sys.modules[MODULE + ".snapshot"].build_snapshot
        with _override("VIEW_3D"):
            bpy.ops.object.mode_set(mode="EDIT")
            bpy.ops.mesh.select_all(action="SELECT")
            try:
                snap = build(bpy.context)
            finally:
                bpy.ops.object.mode_set(mode="OBJECT")
        expect(snap["mode"] == "EDIT_MESH", "mode {!r}".format(snap["mode"]))
        expect(snap.get("edit_counts") == {"verts": 8, "edges": 12, "faces": 6},
               "counts {!r}".format(snap.get("edit_counts")))
        return "edit_counts={}".format(snap["edit_counts"])

    @check("router answer through the CLI core")
    def _():
        answer, thinking = ask_through_addon(ROUTER_QUESTION, ROUTER_TIMEOUT_S)
        expect(answer["role"] == "copilot", "answer is {!r}: {}".format(answer["role"], answer["text"]))
        expect(ROUTER_SHORTCUT in answer["text"], "no {!r} in {!r}".format(ROUTER_SHORTCUT, answer["text"]))
        expect(answer["meta"].startswith("router"), "meta {!r}".format(answer["meta"]))
        expect(any(kind == "label" and text.startswith("Thinking") for kind, text in thinking),
               "panel drew no Thinking line while the request waited")
        return "{!r} -> {!r} [{}]".format(ROUTER_QUESTION, answer["text"][-60:], answer["meta"])

    @check("Edit Mode answer: key highlight in the viewport")
    def _():
        highlight = sys.modules[MODULE + ".highlight"]
        with _override("VIEW_3D"):
            bpy.ops.object.mode_set(mode="EDIT")
        try:
            answer, _calls = ask_through_addon(ROUTER_QUESTION, ROUTER_TIMEOUT_S)
            plan = highlight.STATE.plan
        finally:
            with _override("VIEW_3D"):
                bpy.ops.copilot.clear_highlight()
                bpy.ops.object.mode_set(mode="OBJECT")
        expect(answer["role"] == "copilot", "answer is {!r}: {}".format(answer["role"], answer["text"]))
        expect(plan is not None and plan["label"] == "E" and plan["ring"],
               "plan {!r}".format(plan))
        return "label={} ring={} status={!r}".format(plan["label"], plan["ring"], plan["status"])

    @check("properties tab answer, highlight and Show me")
    def _():
        answer, _calls = ask_through_addon(TAB_QUESTION, ROUTER_TIMEOUT_S)
        expect(answer["show_me_tab"] == "MODIFIER", "show_me_tab {!r}".format(answer["show_me_tab"]))
        highlight = sys.modules[MODULE + ".highlight"]
        expect(highlight.STATE.plan is not None, "no highlight plan after the answer")
        expect(len(highlight.STATE.handles) == 1, "handles {!r}".format(highlight.STATE.handles))
        calls = draw_panel()
        expect(("operator", "copilot.show_me") in calls, "no Show me button: {}".format(calls))
        with _override("PROPERTIES"):
            result = bpy.ops.copilot.show_me(tab="MODIFIER")
        expect(result == {"FINISHED"}, "show_me returned {}".format(result))
        tab = _area("PROPERTIES").spaces.active.context
        expect(tab == "MODIFIER", "Properties tab is {!r}".format(tab))
        with _override("VIEW_3D"):
            bpy.ops.copilot.clear_highlight()
        expect(highlight.STATE.plan is None and not highlight.STATE.handles, "highlight not cleared")
        return "Properties editor is on the {} tab".format(tab)

    if os.environ.get("XAI_API_KEY"):
        @check("LLM answer")
        def _():
            answer, _calls = ask_through_addon(LLM_QUESTION, LLM_TIMEOUT_S)
            expect(answer["role"] == "copilot", "answer is {!r}: {}".format(answer["role"], answer["text"]))
            expect(answer["meta"].startswith("LLM"), "meta {!r}".format(answer["meta"]))
            return answer["meta"]
    else:
        print("LLM skipped: XAI_API_KEY not set")

    v2_checks(core_path)

    @check("disable addon")
    def _():
        ops = sys.modules[MODULE + ".operators"]
        client = ops.STATE.client
        draw = ops.draw_button_menu
        result = bpy.ops.preferences.addon_disable(module=MODULE)
        expect(result == {"FINISHED"}, "addon_disable returned {}".format(result))
        expect(not hasattr(bpy.types, "COPILOT_OT_ask"), "operators still registered")
        expect(client is None or not client.is_running(), "core process still running")
        expect(draw not in _menu_funcs(), "button menu entry still there (v2 9)")
        items = _addon_keymap_items()
        expect(not items, "keymap item still there (v2 9): {!r}".format(items))

    @check("enable again, then disable")
    def _():
        expect(bpy.ops.preferences.addon_enable(module=MODULE) == {"FINISHED"}, "enable failed")
        expect(hasattr(bpy.types, "VIEW3D_PT_copilot"), "panel not registered again")
        draw_panel()
        expect(bpy.ops.preferences.addon_disable(module=MODULE) == {"FINISHED"}, "disable failed")
        expect(not hasattr(bpy.types, "VIEW3D_PT_copilot"), "panel still registered")

    failed = RESULTS.count(False)
    print("SMOKE {}: {} passed, {} failed".format("PASS" if not failed else "FAIL",
                                                RESULTS.count(True), failed))
    sys.exit(1 if failed else 0)


main()
