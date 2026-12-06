"""scripts/package_addon.py: the addon zip that Blender installs from disk."""

import ast
import os
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "scripts"))

import package_addon  # noqa: E402

ADDON_DIR = os.path.join(ROOT, "addon", "blender_copilot")


class PackageAddonTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def test_version_comes_from_bl_info(self):
        self.assertEqual(package_addon.addon_version(ADDON_DIR), "0.1.0")

    def test_zip_name_holds_the_version(self):
        path = package_addon.build_zip(ADDON_DIR, self.tmp.name)
        self.assertEqual(os.path.basename(path), "blender_copilot-0.1.0.zip")

    def test_zip_has_one_top_level_package_with_bl_info(self):
        path = package_addon.build_zip(ADDON_DIR, self.tmp.name)
        with zipfile.ZipFile(path) as zf:
            names = zf.namelist()
            self.assertEqual({n.split("/")[0] for n in names}, {"blender_copilot"})
            init = zf.read("blender_copilot/__init__.py").decode("utf-8")
        tree = ast.parse(init)
        assigned = [t.id for node in tree.body if isinstance(node, ast.Assign)
                    for t in node.targets if isinstance(t, ast.Name)]
        self.assertIn("bl_info", assigned)

    def test_zip_holds_every_module_and_no_cache(self):
        cache = os.path.join(self.tmp.name, "addon", "blender_copilot", "__pycache__")
        os.makedirs(cache)
        src = os.path.join(self.tmp.name, "addon", "blender_copilot")
        for name in os.listdir(ADDON_DIR):
            if name.endswith(".py"):
                with open(os.path.join(ADDON_DIR, name), "rb") as f_in, \
                        open(os.path.join(src, name), "wb") as f_out:
                    f_out.write(f_in.read())
        with open(os.path.join(cache, "x.cpython-312.pyc"), "wb") as f:
            f.write(b"\0")
        out = os.path.join(self.tmp.name, "dist")
        path = package_addon.build_zip(src, out)
        with zipfile.ZipFile(path) as zf:
            names = set(zf.namelist())
        expected = {"blender_copilot/" + n for n in os.listdir(ADDON_DIR) if n.endswith(".py")}
        self.assertEqual(names, expected)

    def test_zip_is_the_same_on_each_build(self):
        first = package_addon.build_zip(ADDON_DIR, os.path.join(self.tmp.name, "a"))
        second = package_addon.build_zip(ADDON_DIR, os.path.join(self.tmp.name, "b"))
        with open(first, "rb") as f1, open(second, "rb") as f2:
            self.assertEqual(f1.read(), f2.read())

    def test_zip_is_the_same_on_windows_and_unix(self):
        # zipfile.ZipInfo sets create_system from sys.platform (0 on Windows,
        # 3 on Unix), so a Windows build gave other bytes.
        unix = package_addon.build_zip(ADDON_DIR, os.path.join(self.tmp.name, "unix"))
        with mock.patch.object(sys, "platform", "win32"):
            windows = package_addon.build_zip(ADDON_DIR, os.path.join(self.tmp.name, "win"))
        with open(unix, "rb") as f1, open(windows, "rb") as f2:
            self.assertEqual(f1.read(), f2.read())


if __name__ == "__main__":
    unittest.main()
