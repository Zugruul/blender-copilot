"""Opens the Claude Code session at Blender start (validation helper only).

Given with `blender --python`, as docs/demo-subscription.md says. It picks
provider anthropic, access cli, model haiku. It does not touch the scene.
"""

import bpy


def _open():
    bpy.ops.copilot.use_session(provider="anthropic", access="cli", model="haiku")
    print("demo session: Claude Code haiku")
    return None


bpy.app.timers.register(_open, first_interval=3.0)
