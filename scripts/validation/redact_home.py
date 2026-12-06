"""Replaces the Windows user folder name in a file with a same-length mask.

Validation helper only. A .blend saved on Windows keeps Blender's default
folder (C:\\Users\\<name>\\Documents) in a fixed-size text field. The mask has
the same length, so the file layout does not change.

    python3 scripts/validation/redact_home.py <file> <name>
"""

import sys


def redact(data, name):
    """data with every b"\\Users\\<name>\\" changed to the same length of "x"."""
    needle = b"\\Users\\" + name.encode("utf-8") + b"\\"
    mask = b"\\Users\\" + b"x" * len(name) + b"\\"
    return data.replace(needle, mask), data.count(needle)


def main():
    path, name = sys.argv[1], sys.argv[2]
    with open(path, "rb") as f:
        data = f.read()
    new, count = redact(data, name)
    with open(path, "wb") as f:
        f.write(new)
    print("{}: {} replaced".format(path, count))


if __name__ == "__main__":
    main()
