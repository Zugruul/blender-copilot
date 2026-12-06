"""Saves a .blend again without its UI data (validation helper only).

The UI data of a .blend keeps the file browser's last folders, which hold the
user's home path. Opened with load_ui=False, the file gets the factory UI, and
the save writes only the scene.

    blender --background --factory-startup --python scripts/validation/strip_ui.py -- <in.blend> <out.blend>
"""

import sys

import bpy

args = sys.argv[sys.argv.index("--") + 1:]
src, dst = args[0], args[1]
bpy.ops.wm.open_mainfile(filepath=src, load_ui=False)
bpy.ops.wm.save_as_mainfile(filepath=dst, copy=True)
print("saved", dst)
