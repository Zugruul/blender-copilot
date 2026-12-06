"""Tests for scripts/fetch_voice.py, with no network: downloads are local files."""

import hashlib
import importlib.util
import io
import os
import sys
import tempfile
import unittest
import zipfile
from unittest import mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SPEC = importlib.util.spec_from_file_location(
    "fetch_voice", os.path.join(ROOT, "scripts", "fetch_voice.py"))
fetch_voice = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fetch_voice)


def _sha(data):
    return hashlib.sha256(data).hexdigest()


class _Response(io.BytesIO):
    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


class FetchVoiceTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="fetch-voice-test-")
        self.addCleanup(self._cleanup)

    def _cleanup(self):
        import shutil
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_pinned_downloads_have_https_urls_sizes_and_sha256(self):
        for item in fetch_voice.DOWNLOADS.values():
            self.assertTrue(item["url"].startswith("https://"), item)
            self.assertEqual(len(item["sha256"]), 64, item)
            self.assertGreater(item["size"], 0, item)
        self.assertEqual(fetch_voice.DOWNLOADS["model-base.en"]["sha256"],
                         "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002")
        self.assertIn("b5907", fetch_voice.DOWNLOADS["whisper-windows"]["url"])

    def test_a_download_with_a_wrong_checksum_is_removed(self):
        item = {"url": "https://example.invalid/x", "sha256": "0" * 64, "size": 4}
        dest = os.path.join(self.tmp, "x.bin")
        with mock.patch.object(fetch_voice, "urlopen", return_value=_Response(b"data")):
            with self.assertRaises(fetch_voice.ChecksumError):
                fetch_voice.download(item, dest)
        self.assertFalse(os.path.exists(dest))
        self.assertFalse(os.path.exists(dest + ".part"))

    def test_a_good_download_is_kept_and_not_fetched_again(self):
        data = b"model bytes"
        item = {"url": "https://example.invalid/m", "sha256": _sha(data), "size": len(data)}
        dest = os.path.join(self.tmp, "m.bin")
        with mock.patch.object(fetch_voice, "urlopen", return_value=_Response(data)) as get:
            fetch_voice.download(item, dest)
            fetch_voice.download(item, dest)
        self.assertEqual(get.call_count, 1)
        with open(dest, "rb") as f:
            self.assertEqual(f.read(), data)

    def test_zip_members_outside_the_folder_are_refused(self):
        archive = os.path.join(self.tmp, "bad.zip")
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("Release/whisper-cli.exe", b"exe")
            z.writestr("../evil.txt", b"x")
        with self.assertRaises(fetch_voice.UnsafeArchive):
            fetch_voice.extract_zip(archive, os.path.join(self.tmp, "out"))
        self.assertFalse(os.path.exists(os.path.join(self.tmp, "evil.txt")))

    def test_zip_extraction_can_keep_only_some_members_and_flatten(self):
        archive = os.path.join(self.tmp, "ffmpeg.zip")
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("ffmpeg-9.1-essentials_build/bin/ffmpeg.exe", b"ff")
            z.writestr("ffmpeg-9.1-essentials_build/bin/ffplay.exe", b"fp")
            z.writestr("ffmpeg-9.1-essentials_build/doc/readme.txt", b"r")
        out = os.path.join(self.tmp, "ffmpeg", "bin")
        fetch_voice.extract_zip(archive, out, only=("bin/ffmpeg.exe",), flatten=True)
        self.assertEqual(os.listdir(out), ["ffmpeg.exe"])

    def _tar(self, members):
        """members: (name, kind, data_or_target) with kind "file" or "link"."""
        import tarfile
        path = os.path.join(self.tmp, "w.tar.gz")
        with tarfile.open(path, "w:gz") as t:
            for name, kind, value in members:
                info = tarfile.TarInfo(name)
                if kind == "link":
                    info.type = tarfile.SYMTYPE
                    info.linkname = value
                    t.addfile(info)
                else:
                    info.size = len(value)
                    info.mode = 0o755
                    t.addfile(info, io.BytesIO(value))
        return path

    def test_tar_keeps_relative_links_and_strips_the_top_folder(self):
        archive = self._tar([
            ("whisper-bin-ubuntu-x64/whisper-cli", "file", b"elf"),
            ("whisper-bin-ubuntu-x64/libwhisper.so.1.9.6", "file", b"so"),
            ("whisper-bin-ubuntu-x64/libwhisper.so.1", "link", "libwhisper.so.1.9.6"),
        ])
        out = os.path.join(self.tmp, "whisper")
        fetch_voice.extract_tar(archive, out, strip_top=True)
        self.assertTrue(os.path.isfile(os.path.join(out, "whisper-cli")))
        link = os.path.join(out, "libwhisper.so.1")
        self.assertTrue(os.path.islink(link))
        self.assertEqual(os.readlink(link), "libwhisper.so.1.9.6")
        with open(link, "rb") as f:
            self.assertEqual(f.read(), b"so")

    def test_tar_refuses_links_that_leave_the_folder(self):
        for target in ("../outside", "/etc/passwd", "sub/../../x"):
            archive = self._tar([("top/a", "file", b"a"), ("top/bad", "link", target)])
            out = os.path.join(self.tmp, "out-" + str(abs(hash(target))))
            with self.assertRaises(fetch_voice.UnsafeArchive, msg=target):
                fetch_voice.extract_tar(archive, out, strip_top=True)
            self.assertFalse(os.path.exists(out), target)

    def test_the_plan_for_each_platform(self):
        win = [name for name, _ in fetch_voice.plan("windows", "base.en", ffmpeg=True)]
        self.assertEqual(win, ["whisper-windows", "model-base.en", "ffmpeg-windows"])
        linux = [name for name, _ in fetch_voice.plan("linux", "tiny.en", ffmpeg=True)]
        self.assertEqual(linux, ["whisper-linux", "model-tiny.en"])
        with self.assertRaises(ValueError):
            fetch_voice.plan("windows", "large", ffmpeg=False)


if __name__ == "__main__":
    unittest.main()
