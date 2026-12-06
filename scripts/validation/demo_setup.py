"""Installs and sets up the addon for the newbie demo v2 (validation helper only).

Runs in a background Blender with its own user folder (start_blender.ps1 sets
BLENDER_USER_*). It installs the zip, enables the addon, sets the Core path,
the Listen input file and Speak answers, and saves the preferences. It sets
no API key: the demo uses the Claude Code subscription backend.

    blender --background --factory-startup --python demo_setup.py -- <zip> <core exe> <listen wav>
"""

import sys

import bpy

zip_path, core, listen = sys.argv[sys.argv.index("--") + 1:][:3]
bpy.ops.preferences.addon_install(filepath=zip_path, overwrite=True)
bpy.ops.preferences.addon_enable(module="blender_copilot")
p = bpy.context.preferences.addons["blender_copilot"].preferences
p.core_path = core
p.listen_file = listen
p.speak_answers = True
bpy.context.preferences.use_preferences_save = True
bpy.ops.wm.save_userpref()
print("demo setup done")
