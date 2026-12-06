"""Packages the addon as an installable zip: dist/blender_copilot-<version>.zip.

The zip holds one top-level folder, blender_copilot/, with __init__.py and
bl_info: a legacy add-on, which Blender 4.2+ installs with Edit > Preferences >
Add-ons > Install from Disk. It holds no core binary: the binary is
platform-specific, and Blender's zip install does not keep the Unix execute
bit. Set the addon's "Core path" preference to copilot-cli (copilot-cli.exe).

Usage: python3 scripts/package_addon.py [--out dist]
"""

import argparse
import ast
import os
import sys
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ADDON_DIR = os.path.join(ROOT, "addon", "blender_copilot")
# A fixed timestamp, so each build of the same files gives the same bytes.
ZIP_DATE = (2024, 1, 1, 0, 0, 0)


def addon_version(addon_dir):
    """The bl_info["version"] of the addon as "major.minor.patch"."""
    with open(os.path.join(addon_dir, "__init__.py"), encoding="utf-8") as f:
        tree = ast.parse(f.read())
    for node in tree.body:
        if isinstance(node, ast.Assign) and any(
            isinstance(t, ast.Name) and t.id == "bl_info" for t in node.targets
        ):
            info = ast.literal_eval(node.value)
            return ".".join(str(part) for part in info["version"])
    raise ValueError("no bl_info in {}".format(addon_dir))


def _sources(addon_dir):
    for dirpath, dirnames, filenames in os.walk(addon_dir):
        dirnames[:] = sorted(d for d in dirnames if d != "__pycache__")
        for name in sorted(filenames):
            if name.endswith(".pyc"):
                continue
            path = os.path.join(dirpath, name)
            yield path, os.path.relpath(path, addon_dir).replace(os.sep, "/")


def build_zip(addon_dir, out_dir):
    """Writes the zip into out_dir and returns its path."""
    package = os.path.basename(os.path.normpath(addon_dir))
    os.makedirs(out_dir, exist_ok=True)
    path = os.path.join(out_dir, "{}-{}.zip".format(package, addon_version(addon_dir)))
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zf:
        for source, rel in _sources(addon_dir):
            info = zipfile.ZipInfo("{}/{}".format(package, rel), date_time=ZIP_DATE)
            info.compress_type = zipfile.ZIP_DEFLATED
            # ZipInfo takes create_system from the host (0 on Windows): fix it to
            # Unix, which also matches the Unix mode in external_attr.
            info.create_system = 3
            info.external_attr = 0o644 << 16
            with open(source, "rb") as f:
                zf.writestr(info, f.read())
    return path


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", default=os.path.join(ROOT, "dist"), help="output folder")
    args = parser.parse_args(argv)
    print(build_zip(ADDON_DIR, args.out))
    return 0


if __name__ == "__main__":
    sys.exit(main())
