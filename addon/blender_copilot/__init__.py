"""Blender learning copilot: answers "how do I ..." questions and shows where to act.

The bpy modules are imported in register() only, so the pure modules
(core_client, snapshot, highlight_target) import without Blender for tests.
"""

bl_info = {
    "name": "Blender Copilot",
    "author": "blender-copilot",
    "version": (0, 1, 0),
    "blender": (4, 2, 0),
    "location": "3D Viewport > Sidebar (N) > Copilot",
    "description": "Learning copilot: instant shortcut answers, xAI LLM for open questions, highlights",
    "category": "Interface",
}


def _modules():
    from . import highlight, operators, panel, prefs

    return prefs, operators, panel, highlight


def register():
    import bpy

    prefs, operators, panel, _highlight = _modules()
    for cls in prefs.CLASSES + operators.CLASSES + panel.CLASSES:
        bpy.utils.register_class(cls)
    bpy.types.WindowManager.copilot_question = bpy.props.StringProperty(
        name="Question",
        description="Ask how to do something in Blender",
        default="",
    )
    bpy.types.WindowManager.copilot_session = bpy.props.EnumProperty(
        name="Session",
        description="The chat session: one for each backend and model",
        items=operators.session_items,
        update=operators.session_changed,
    )
    operators.register_keymap()
    operators.register_menu()
    # Pre-warm: start the core (and the session of Settings) soon after load.
    # persistent: Blender keeps the timer when a file loads (blender file.blend).
    bpy.app.timers.register(operators.prewarm_tick, first_interval=1.0, persistent=True)


def unregister():
    import bpy

    prefs, operators, panel, highlight = _modules()
    operators.unregister_menu()
    operators.unregister_keymap()
    highlight.clear()
    operators.shutdown()
    for cls in reversed(prefs.CLASSES + operators.CLASSES + panel.CLASSES):
        bpy.utils.unregister_class(cls)
    del bpy.types.WindowManager.copilot_question
    del bpy.types.WindowManager.copilot_session
