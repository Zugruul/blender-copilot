"""Addon preferences: the path of the Rust core binary."""

import os

import bpy


class CopilotPreferences(bpy.types.AddonPreferences):
    bl_idname = __package__

    core_path: bpy.props.StringProperty(
        name="Core path",
        description=(
            "Full path of copilot-cli (copilot-cli.exe on Windows). Empty: use the "
            "BLENDER_COPILOT_CORE environment variable, else bin/ in the addon folder"
        ),
        subtype="FILE_PATH",
        default="",
    )
    pulse: bpy.props.BoolProperty(
        name="Pulse",
        description="Animate the highlight ring and outlines while they show",
        default=True,
    )

    def draw(self, context):
        layout = self.layout
        layout.prop(self, "core_path")
        layout.prop(self, "pulse")
        layout.label(text="The API key comes only from the XAI_API_KEY environment variable.")
        layout.label(text="Without it, shortcut answers still work.")


def core_path(context):
    """The Core path preference as an absolute path, or "" when empty.

    The file browser may write a blend-relative path ("//...") or the user may
    type "~"; subprocess cannot start either as typed.
    """
    addon = context.preferences.addons.get(__package__)
    value = (addon.preferences.core_path if addon else "").strip()
    if not value:
        return ""
    return os.path.expanduser(bpy.path.abspath(value))


CLASSES = [CopilotPreferences]


def pulse_enabled(context):
    """The Pulse preference; on when the addon preferences cannot be read."""
    addon = context.preferences.addons.get(__package__)
    if addon is None:
        return True
    return bool(getattr(addon.preferences, "pulse", True))
