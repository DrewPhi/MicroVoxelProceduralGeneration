"""Small CPU controls for the survey tools. No game process required."""

import unittest
import numpy as np
from PIL import Image

from earth_probe import score
from flyover import random_views, quality


class Controls(unittest.TestCase):
    def test_capture_policy(self):
        for rgb, reason in [
            ("black", "clipped"),
            ("white", "clipped"),
            ("brown", "flat"),
        ]:
            self.assertEqual(quality(Image.new("RGB", (80, 45), rgb))[0], reason)
        # A dark gradient can still be useful.
        sky = Image.fromarray(np.tile(np.arange(80, dtype=np.uint8), (45, 1)))
        self.assertEqual(quality(sky)[0], "ok")
        a = list(random_views(123, 9, 4, False))
        self.assertEqual(a, list(random_views(123, 9, 4, False)))
        self.assertEqual(len(set(r[2][0] for r in a)), 3)

    def test_probe_controls(self):
        # No separation at all versus a trivial class-wide brightness shift.
        labels = np.repeat([0, 1], 12)
        groups = np.arange(len(labels))
        folds = groups % 3
        constant = np.full((24, 32), 0.5)
        self.assertEqual(
            score(constant, groups, labels, folds)["balanced_accuracy"], 0.5
        )
        contrast = constant + 0.25 * (labels[:, None] * 2 - 1)
        self.assertEqual(
            score(contrast, groups, labels, folds)["balanced_accuracy"], 1.0
        )


if __name__ == "__main__":
    unittest.main()
