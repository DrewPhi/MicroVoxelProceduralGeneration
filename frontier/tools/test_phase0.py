"""The Phase 0 comparison must reject invisible hit changes as well as color changes."""
import json
from pathlib import Path
import struct
import tempfile
import unittest

from PIL import Image

import phase0


class NativeCaptureTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.prefix = Path(folder.name) / "test"
        self.meta = {key: 1 for key in phase0.FIELDS}
        self.meta.update(native_lattice={"compute": True}, native_hits="lattice_encode_hit_v1_le",
                         native_shading_filter=False, native_voxel_m=.0625, far=6000)
        self.prefix.with_suffix(".capture.json").write_text(json.dumps(self.meta))
        self.hits = self.prefix.with_suffix(".hits.bin")
        self.hits.write_bytes(struct.pack("<fI", 10., 0x31))
        self.prefix.with_suffix(".linear_rgb.f32").write_bytes(bytes(12))
        Image.new("RGBA", (1, 1)).save(self.prefix.with_suffix(".png"))
        self.original = phase0.snapshot(self.prefix)

    def test_stable(self):
        phase0.compare(self.original, phase0.snapshot(self.prefix))

    def test_wrong_face_identical_rgb(self):
        self.hits.write_bytes(struct.pack("<fI", 10., 0x32))
        with self.assertRaisesRegex(ValueError, "hits.bin"):
            phase0.compare(self.original, phase0.snapshot(self.prefix))

    def test_truncated(self):
        self.hits.write_bytes(bytes(7))
        with self.assertRaisesRegex(ValueError, "truncated"):
            phase0.snapshot(self.prefix)

    def test_moved_camera(self):
        changed = phase0.snapshot(self.prefix)
        changed["settings"]["eye"] = [1, 2, 3]
        with self.assertRaisesRegex(ValueError, "eye"):
            phase0.compare(self.original, changed)

    def test_changed_pixel(self):
        Image.new("RGBA", (1, 1), (1, 0, 0, 0)).save(self.prefix.with_suffix(".png"))
        with self.assertRaisesRegex(ValueError, "rgba"):
            phase0.compare(self.original, phase0.snapshot(self.prefix))


class RouteTests(unittest.TestCase):
    def test_still_pose_is_preserved(self):
        still = phase0.common("walk", 720)
        walk = phase0.common("walk", 720, benchmark=True)
        self.assertEqual(still[still.index("--eye")+1], "-7,70.7525,-3040")
        self.assertEqual(walk[walk.index("--eye")+1], "-7.0,70.8125,-3039.0")

    def test_blocked_camera_fails_even_with_good_frame_count(self):
        report = dict(fixed_replay=True, native_shading_filter=False, benchmark_failed=False,
                      benchmark_interrupted=False, output=dict(width=1280, height=720),
                      seed=phase0.SCENES["walk"][0], route_clock="frame", msaa_samples=1,
                      projection=dict(far_m=6000), visual=dict(render_scale=1, settings_may_have_changed=False),
                      rolling_cache=dict(native_lattice=dict(compute=True)),
                      vegetation=dict(mode="shared_native_modules"), adapter="Radeon",
                      route_step_seconds=.016666667, warmup=dict(frames=36), route="WalkStopResume",
                      frames=dict(sample_count=123),
                      frame_observations=dict(frames=[dict(eye=[0, 2, 0], yaw=0)] * 160))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "run.json"
            path.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "walk blocked"):
                phase0.bench_summary(path, 720, "walk", 160, 36)


if __name__ == "__main__":
    unittest.main()
