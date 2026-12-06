"""Pure overlay geometry: ring, pulse, outline, label box, UI scale (no bpy)."""

import math
import unittest

import _paths  # noqa: F401

from blender_copilot.overlay_geom import label_box, pulse, rect_outline, ring_points, scaled


class OverlayGeomTest(unittest.TestCase):
    def test_ring_points(self):
        points = ring_points(10, 20, 5, steps=4)
        self.assertEqual(len(points), 4)
        self.assertAlmostEqual(points[0][0], 15)
        self.assertAlmostEqual(points[0][1], 20)
        self.assertAlmostEqual(points[1][0], 10)
        self.assertAlmostEqual(points[1][1], 25)
        for x, y in ring_points(0, 0, 3, steps=48):
            self.assertAlmostEqual(math.hypot(x, y), 3)

    def test_pulse_is_periodic_and_bounded(self):
        for t in [0.0, 0.1, 0.3, 0.6, 0.9, 1.1, 5.55]:
            alpha, scale = pulse(t)
            self.assertGreaterEqual(alpha, 0.4)
            self.assertLessEqual(alpha, 1.0)
            self.assertGreaterEqual(scale, 1.0)
            self.assertLessEqual(scale, 1.3)
        self.assertAlmostEqual(pulse(0.2)[0], pulse(1.4)[0])
        self.assertAlmostEqual(pulse(0.0)[1], 1.0)
        self.assertAlmostEqual(pulse(0.6)[1], 1.3)
        self.assertAlmostEqual(pulse(0.6, period=2.4)[1], pulse(0.3)[1])

    def test_rect_outline(self):
        self.assertEqual(rect_outline(0, 0, 100, 50, margin=2),
                         [(2, 2), (98, 2), (98, 48), (2, 48)])

    def test_label_box(self):
        self.assertEqual(label_box(10, 20, 30, 12, pad=4),
                         [(6, 16), (44, 16), (44, 36), (6, 36)])

    def test_scaled(self):
        self.assertEqual(scaled(3, 1.5), 4.5)
        self.assertEqual(scaled(3, 0), 3)
        self.assertEqual(scaled(3, None), 3)


if __name__ == "__main__":
    unittest.main()
