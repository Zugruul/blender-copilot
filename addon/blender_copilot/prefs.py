"""Addon preferences: the path of the Rust core binary."""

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

    def draw(self, context):
        layout = self.layout
        layout.prop(self, "core_path")
        layout.label(text="The API key comes only from the XAI_API_KEY environment variable.")
        layout.label(text="Without it, shortcut answers still work.")


def core_path(context):
    addon = context.preferences.addons.get(__package__)
    return addon.preferences.core_path if addon else ""


CLASSES = [CopilotPreferences]
