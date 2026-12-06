"""Pure overlay geometry for highlight.py: no bpy, so it is unit-tested."""

import math

PULSE_ALPHA_MIN = 0.4
PULSE_GROWTH = 0.3


def ring_points(cx, cy, radius, steps=48):
    """Points of a circle, counter-clockwise from (cx + radius, cy)."""
    return [
        (cx + radius * math.cos(2 * math.pi * i / steps),
         cy + radius * math.sin(2 * math.pi * i / steps))
        for i in range(steps)
    ]


def pulse(t, period=1.2):
    """(alpha, radius scale) at time t: alpha 1.0 -> 0.4 and scale 1.0 -> 1.3
    at half the period, then back."""
    phase = (t % period) / period
    s = (1.0 - math.cos(2.0 * math.pi * phase)) / 2.0
    return 1.0 - (1.0 - PULSE_ALPHA_MIN) * s, 1.0 + PULSE_GROWTH * s


def rect_outline(x, y, width, height, margin=2):
    """The corners of a rectangle, `margin` pixels inside its edges."""
    return [(x + margin, y + margin), (x + width - margin, y + margin),
            (x + width - margin, y + height - margin), (x + margin, y + height - margin)]


def label_box(x, y, width, height, pad=4):
    """The corners of a box around a label at (x, y) of size width x height."""
    return [(x - pad, y - pad), (x + width + pad, y - pad),
            (x + width + pad, y + height + pad), (x - pad, y + height + pad)]


def scaled(px, ui_scale):
    """Pixels times preferences.system.ui_scale; a missing or bad scale is 1."""
    if not ui_scale or ui_scale <= 0:
        return px
    return px * ui_scale
