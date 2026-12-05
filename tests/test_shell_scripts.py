"""scripts/fetch_blender.sh and scripts/smoke.sh, run on a copy in a temporary
root with fake tools on PATH, so no download, build or Blender run happens."""

import os
import shutil
import stat
import subprocess
import tempfile
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SYSTEM_PATH = "/usr/bin:/bin"


def write_exe(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


class ShellScriptTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name
        self.bin = os.path.join(self.root, "fakebin")
        os.makedirs(self.bin)

    def copy_script(self, name):
        dest = os.path.join(self.root, "scripts", name)
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        shutil.copy2(os.path.join(ROOT, "scripts", name), dest)
        return dest

    def fake_blender(self, version):
        path = os.path.join(self.root, ".blender", f"blender-{version}-linux-x64", "blender")
        write_exe(path, "#!/bin/sh\nexit 0\n")
        return path

    def run_script(self, script, *args):
        env = {"PATH": f"{self.bin}:{SYSTEM_PATH}", "HOME": self.root}
        return subprocess.run(["bash", script, *args], env=env, capture_output=True,
                              text=True, timeout=60, check=False)


class FetchX11LibsTest(ShellScriptTest):
    def setUp(self):
        super().setUp()
        self.script = self.copy_script("fetch_blender.sh")
        self.fake_blender("4.5.17")
        self.apt_marker = os.path.join(self.root, "apt-get-called")
        write_exe(os.path.join(self.bin, "apt-get"),
                  f"#!/bin/sh\ntouch '{self.apt_marker}'\nexit 1\n")
        write_exe(os.path.join(self.bin, "dpkg-deb"), "#!/bin/sh\nexit 1\n")

    def test_installed_libsm_found_when_ldconfig_output_overflows_the_pipe(self):
        # libSM.so.6 comes first, then over 64 KiB more: grep -q quits early
        # and ldconfig gets SIGPIPE, which pipefail turned into "missing".
        write_exe(os.path.join(self.bin, "ldconfig"),
                  "#!/bin/sh\n"
                  "echo '\tlibSM.so.6 (libc6,x86-64) => /usr/lib/x86_64-linux-gnu/libSM.so.6'\n"
                  "i=0\nwhile [ $i -lt 4000 ]; do\n"
                  "  echo \"\tlibfiller$i.so.1 (libc6,x86-64) => /usr/lib/libfiller$i.so.1\"\n"
                  "  i=$((i+1))\ndone\n")
        result = self.run_script(self.script)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(os.path.exists(self.apt_marker), "apt-get ran for installed libSM")

    def test_missing_libsm_is_fetched(self):
        write_exe(os.path.join(self.bin, "ldconfig"),
                  "#!/bin/sh\necho '\tlibc.so.6 (libc6,x86-64) => /lib/libc.so.6'\n")
        result = self.run_script(self.script)
        self.assertTrue(os.path.exists(self.apt_marker), "apt-get did not run for missing libSM")
        self.assertNotEqual(result.returncode, 0)


class SmokeBlenderChoiceTest(ShellScriptTest):
    def test_newest_version_is_chosen_not_the_last_in_text_order(self):
        script = self.copy_script("smoke.sh")
        self.fake_blender("4.5.9")
        newest = self.fake_blender("4.5.17")
        # cargo fails, so the run stops right after the Blender choice.
        write_exe(os.path.join(self.bin, "cargo"), "#!/bin/sh\nexit 3\n")
        result = self.run_script(script)
        self.assertEqual(result.returncode, 3, result.stdout + result.stderr)
        self.assertIn(f"Blender: {newest}", result.stdout)


if __name__ == "__main__":
    unittest.main()
