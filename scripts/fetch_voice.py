#!/usr/bin/env python3
"""Downloads the voice tools for Blender Copilot, with pinned SHA-256 values.

- whisper.cpp (whisper-cli) release b5907, for speech to text.
- A whisper model (base.en by default; tiny.en is faster, small.en is better).
- ffmpeg 9.1 essentials, on Windows only (Linux: apt install ffmpeg).

Each file is checked against its SHA-256 and removed when it does not match.
The default folder is the one the core searches: BLENDER_COPILOT_VOICE_DIR,
else %LOCALAPPDATA%\\blender-copilot\\voice (Windows),
~/Library/Application Support/blender-copilot/voice (macOS) or
~/.local/share/blender-copilot/voice (Linux).

Usage: python3 scripts/fetch_voice.py [--dest DIR] [--model base.en] [--no-ffmpeg]
"""

import argparse
import hashlib
import os
import posixpath
import shutil
import sys
import tarfile
import zipfile
from urllib.request import urlopen

WHISPER_TAG = "b5907"
_WHISPER = "https://github.com/ggml-org/whisper.cpp/releases/download/" + WHISPER_TAG
_MODELS = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main"

DOWNLOADS = {
    "whisper-windows": {
        "url": _WHISPER + "/whisper-bin-x64.zip",
        "size": 9168428,
        "sha256": "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
    },
    "whisper-linux": {
        "url": _WHISPER + "/whisper-bin-ubuntu-x64.tar.gz",
        "size": 10413708,
        "sha256": "a6199027fe5b4239c84171d2bca4c0ff44ec86a515494d5a39b237b212d429bd",
    },
    "model-base.en": {
        "url": _MODELS + "/ggml-base.en.bin",
        "size": 147964211,
        "sha256": "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
    },
    "model-tiny.en": {
        "url": _MODELS + "/ggml-tiny.en.bin",
        "size": 77704715,
        "sha256": "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f",
    },
    "model-small.en": {
        "url": _MODELS + "/ggml-small.en.bin",
        "size": 487614201,
        "sha256": "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
    },
    "ffmpeg-windows": {
        "url": "https://github.com/GyanD/codexffmpeg/releases/download/9.1/"
               "ffmpeg-9.1-essentials_build.zip",
        "size": 119467219,
        "sha256": "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd",
    },
}

MODELS = ("tiny.en", "base.en", "small.en")
CHUNK = 1 << 20


class ChecksumError(Exception):
    """A download does not match its pinned SHA-256."""


class UnsafeArchive(Exception):
    """An archive member would land outside the target folder."""


def _sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(CHUNK), b""):
            digest.update(block)
    return digest.hexdigest()


def download(item, dest):
    """Downloads item["url"] to dest unless dest already has the pinned SHA-256."""
    if os.path.isfile(dest) and _sha256(dest) == item["sha256"]:
        return dest
    part = dest + ".part"
    os.makedirs(os.path.dirname(dest) or ".", exist_ok=True)
    try:
        with urlopen(item["url"], timeout=60) as response, open(part, "wb") as out:
            done = 0
            for block in iter(lambda: response.read(CHUNK), b""):
                out.write(block)
                done += len(block)
                if sys.stderr.isatty():
                    pct = 100 * done // max(item["size"], 1)
                    print(f"\r  {os.path.basename(dest)}: {pct}%", end="", file=sys.stderr)
        if sys.stderr.isatty():
            print(file=sys.stderr)
        actual = _sha256(part)
        if actual != item["sha256"]:
            raise ChecksumError(
                f"{item['url']}: SHA-256 {actual} does not match {item['sha256']}")
        os.replace(part, dest)
        return dest
    finally:
        if os.path.exists(part):
            os.remove(part)


def _safe_target(root, name):
    norm = posixpath.normpath(name.replace("\\", "/"))
    if norm.startswith("/") or norm == ".." or norm.startswith("../") or ":" in norm:
        raise UnsafeArchive(f"unsafe member {name!r}")
    return os.path.join(root, *norm.split("/"))


def extract_zip(archive, root, only=None, flatten=False):
    """Extracts a zip into root. `only` keeps members that end with one of
    these paths; `flatten` drops their folders."""
    with zipfile.ZipFile(archive) as z:
        members = [m for m in z.infolist() if not m.is_dir()]
        for m in members:
            _safe_target(root, m.filename)
        for m in members:
            if only and not any(m.filename.endswith(o) for o in only):
                continue
            name = posixpath.basename(m.filename) if flatten else m.filename
            target = _safe_target(root, name)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with z.open(m) as src, open(target, "wb") as out:
                shutil.copyfileobj(src, out)


def _strip(name, strip_top):
    norm = posixpath.normpath(name.replace("\\", "/"))
    if not strip_top:
        return norm
    parts = norm.split("/", 1)
    return parts[1] if len(parts) == 2 else ""


def _safe_link(root, target, linkname):
    """A symlink target must be relative and resolve inside root."""
    norm = posixpath.normpath(linkname.replace("\\", "/"))
    if (not linkname or norm.startswith("/") or ":" in norm or norm == ".."
            or norm.startswith("../") or "/../" in "/" + linkname + "/"):
        raise UnsafeArchive(f"link {linkname!r} leaves the folder")
    real_root = os.path.realpath(root)
    resolved = os.path.realpath(os.path.join(os.path.dirname(target), *norm.split("/")))
    if not resolved.startswith(real_root + os.sep):
        raise UnsafeArchive(f"link {linkname!r} leaves the folder")


def extract_tar(archive, root, strip_top=False):
    """Extracts a .tar.gz into root. strip_top drops the first folder of each
    member. Relative symlinks inside root are kept (the .so links whisper-cli
    needs); hard links, devices and links that leave root are refused."""
    with tarfile.open(archive, "r:gz") as t:
        plan_files, plan_links = [], []
        for m in t.getmembers():
            name = _strip(m.name, strip_top)
            if not name or name == ".":
                continue
            target = _safe_target(root, name)
            if m.issym():
                _safe_link(root, target, m.linkname)
                plan_links.append((target, m.linkname))
            elif m.islnk() or m.isdev() or m.isfifo():
                raise UnsafeArchive(f"hard link or device member {m.name!r}")
            elif m.isfile() or m.isdir():
                plan_files.append((target, m))
        for target, m in plan_files:
            if m.isdir():
                os.makedirs(target, exist_ok=True)
                continue
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with t.extractfile(m) as src, open(target, "wb") as out:
                shutil.copyfileobj(src, out)
            if m.mode & 0o111:
                os.chmod(target, 0o755)
        for target, linkname in plan_links:
            os.makedirs(os.path.dirname(target), exist_ok=True)
            if os.path.lexists(target):
                os.remove(target)
            os.symlink(linkname, target)


def plan(platform, model, ffmpeg):
    """The (download name, action) pairs for a platform."""
    if model not in MODELS:
        raise ValueError(f"unknown model {model!r}; choose one of {', '.join(MODELS)}")
    if platform == "windows":
        steps = [("whisper-windows", "zip"), ("model-" + model, "file")]
        if ffmpeg:
            steps.append(("ffmpeg-windows", "ffmpeg"))
        return steps
    if platform == "linux":
        return [("whisper-linux", "tar"), ("model-" + model, "file")]
    raise ValueError(f"no pinned voice tools for {platform!r}; build whisper.cpp yourself")


def default_dest():
    env = os.environ.get("BLENDER_COPILOT_VOICE_DIR")
    if env:
        return env
    if sys.platform == "win32":
        base = os.environ.get("LOCALAPPDATA") or os.path.expanduser("~")
    elif sys.platform == "darwin":
        base = os.path.expanduser("~/Library/Application Support")
    else:
        base = os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")
    return os.path.join(base, "blender-copilot", "voice")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dest", default=default_dest(), help="voice folder")
    parser.add_argument("--model", default="base.en", choices=MODELS)
    parser.add_argument("--no-ffmpeg", action="store_true", help="skip ffmpeg (Windows)")
    parser.add_argument("--platform", default="windows" if sys.platform == "win32" else
                        "linux" if sys.platform.startswith("linux") else sys.platform)
    args = parser.parse_args(argv)
    dest = os.path.abspath(args.dest)
    downloads = os.path.join(dest, "downloads")
    try:
        steps = plan(args.platform, args.model, ffmpeg=not args.no_ffmpeg)
        for name, action in steps:
            item = DOWNLOADS[name]
            file_name = posixpath.basename(item["url"])
            print(f"{name}: {item['size'] / 1e6:.0f} MB from {item['url']}")
            if action == "file":
                download(item, os.path.join(dest, file_name))
                continue
            archive = download(item, os.path.join(downloads, file_name))
            if action == "zip":
                extract_zip(archive, os.path.join(dest, "whisper"))
            elif action == "tar":
                extract_tar(archive, os.path.join(dest, "whisper"), strip_top=True)
            elif action == "ffmpeg":
                extract_zip(archive, os.path.join(dest, "ffmpeg", "bin"),
                            only=("bin/ffmpeg.exe",), flatten=True)
    except (ChecksumError, UnsafeArchive, ValueError, OSError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    print(f"Voice tools are in {dest}")
    if dest != os.path.abspath(default_dest()):
        print(f"Set BLENDER_COPILOT_VOICE_DIR={dest}, or set the paths in Copilot Settings.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
