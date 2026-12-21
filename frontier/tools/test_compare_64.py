import unittest
from compare_64 import evaluate, LIMITS


class Comparison(unittest.TestCase):
    def setUp(self):
        self.a = dict.fromkeys(LIMITS, 10)
        self.a.update(identity=["camera", 2100], intervals=2100, seconds=63, warm_seconds=11, hitches=0)

    def test_delays_and_missing_work(self):
        for changed in (dict(frame_p95=11), dict(hitches=1), dict(gpu_p50=15)):
            self.assertFalse(evaluate([(self.a, self.a | changed)] * 10)["within"])
        with self.assertRaises(ValueError):
            evaluate([(self.a, self.a | dict(identity=["camera", 2099]))])

    def test_short_run_is_never_sustained(self):
        self.assertFalse(evaluate([(self.a, self.a)])["sustained"])
        same = evaluate([(self.a, self.a)] * 10)
        self.assertTrue(same["within"] and same["sustained"])
