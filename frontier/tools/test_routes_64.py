import unittest
from compare_64 import LIMITS
from report_routes_64 import summarize


class Gameplay(unittest.TestCase):
    def setUp(self):
        self.t = dict.fromkeys(LIMITS, 1)
        self.t.update(identity=["beam", 240], result={"capsize": "none"}, trajectory="ok",
                      intervals=239, missed=0, hitches=0, worst_ms=8, seconds=5)

    def evaluate(self, **update):
        return summarize(dict(pairs=[[self.t, self.t | update]], timing=dict(sustained=True)))

    def test_changed_view_or_result_cannot_pass(self):
        for change in (dict(result={"capsize": "1.2"}), dict(trajectory="shifted")):
            self.assertFalse(self.evaluate(**change)["eligible_for_sustained_comparison"])
        self.assertTrue(self.evaluate()["eligible_for_sustained_comparison"])

    def test_dropped_frames_and_changed_inputs(self):
        for change in (dict(intervals=99), dict(identity=["calm", 240])):
            with self.assertRaises(ValueError):
                self.evaluate(**change)
