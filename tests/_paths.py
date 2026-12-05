"""Puts addon/ on sys.path so tests can import the pure addon modules."""

import os
import sys

ADDON_DIR = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "addon")
if ADDON_DIR not in sys.path:
    sys.path.insert(0, ADDON_DIR)
