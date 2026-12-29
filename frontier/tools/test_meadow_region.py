"""Paired PNG diagnostics for the published 2× meadow crop."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from PIL import Image

from evaluate import digest
from survey_review import cached_pair, compare_images, pair


class MeadowRegion(unittest.TestCase):
    def test_reconstruction_fixture_skips_cuts_and_separates_long_steps(self):
        from flyover import replay
        path = Path("renderer/tests/earth_reconstruction/frames.jsonl")
        poses = [r for _, _, r in replay(path)]
        self.assertEqual(len(poses), 128)
        self.assertEqual(len(set(r[0] for r in poses)), 4)
        with tempfile.TemporaryDirectory() as tmp, patch("builtins.print"):
            root = Path(tmp)
            rows = {}
            for slot, r in enumerate(poses):
                rows[slot] = dict(slot=slot, status="ok", file="test.png", seed=r[0],
                                  eye=[r[1], r[6], r[2]], direction=[0, 0, 1], fov=60, far=6000)
            Image.new("RGB", (3, 2)).save(root / "test.png")

            def compare():
                (root / "frames.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows.values()))
                pair(root, rows, root)
                return list(json.loads((root / "comparison.json").read_text()).values())

            scores = compare()
            self.assertEqual([i for i, s in enumerate(scores) if "temporal_mse" not in s],
                             [0, 32, 64, 96])
            rows = {0: rows[0], 1: rows[1]}
            rows[1]["eye"][0] += 36
            step = compare()[1]
            self.assertNotIn("temporal_mse", step)
            self.assertEqual(step["fast_temporal_mse"], 0)

    def test_squared_errors_use_signed_differences_and_do_not_overflow(self):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.png", Path(tmp) / "b.png"
            ref = Image.new("L", (2, 1))
            ref.putdata([0, 255])
            ref.save(a)
            replay = Image.new("L", (2, 1))
            replay.putdata([255, 0])
            replay.save(b)
            first, prior = compare_images(a, b)
            self.assertEqual(first["rgb_mse"], 255 ** 2)
            self.assertEqual(first["luma_mse"], 255 ** 2)
            self.assertEqual(first["block_luma_mse"], 0)
            self.assertEqual(first["luma_bias"], 0)
            self.assertEqual(first["gradient_mse"], 510 ** 2)
            self.assertNotIn("temporal_mse", first)
            self.assertEqual(compare_images(a, b, prior)[0]["temporal_mse"], 0)
            self.assertEqual(compare_images(b, a, prior)[0]["temporal_mse"], 510 ** 2)

    def test_pitch_measurement_only_counts_central_pixels_and_internal_edges(self):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.png", Path(tmp) / "b.png"
            Image.new("L", (32, 24), 0).save(a)
            replay = Image.new("L", (32, 24), 255)
            replay.paste(0, (14, 10, 18, 14))
            replay.paste(12, (16, 10, 18, 14))
            replay.save(b)
            score = compare_images(a, b)[0]["centre_detail"]
            self.assertEqual(score["rgb_mse"], 72)
            self.assertEqual(score["gradient_mse"], 24)
            self.assertEqual(score["reference_edge_contrast"], 0)
            self.assertEqual(score["replay_edge_contrast"], 2)

    def test_block_means_weight_partial_tiles_by_pixel_count(self):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.png", Path(tmp) / "b.png"
            Image.new("L", (9, 11), 128).save(a)
            replay = Image.new("L", (9, 11), 128)
            replay.paste(0, (0, 0, 8, 8))
            replay.paste(255, (8, 8, 9, 11))
            replay.save(b)
            result, _ = compare_images(a, b)
            self.assertAlmostEqual(result["luma_bias"], (3 * 127 - 64 * 128) / 99)
            self.assertAlmostEqual(result["block_luma_mse"], (3 * 127**2 + 64 * 128**2) / 99)
            self.assertAlmostEqual(result["block_luma_mse"], result["luma_mse"])

    def test_original_crop_and_signed_frame_changes(self):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.png", Path(tmp) / "b.png"
            size = (1280, 720)
            Image.new("RGB", size, (30, 30, 30)).save(a)
            first, prior = compare_images(a, a, meadow_detail=True)
            self.assertNotIn("green_motion", first["meadow_2x"])
            # Outside the crop the images disagree strongly. Inside, opposite
            # changes cancel in a signed average but remain visible per pixel.
            reference = Image.new("RGB", size, "white")
            reference.paste((40, 40, 40), (640, 180, 1120, 540))
            reference.save(a)
            replay = Image.new("RGB", size, "black")
            replay.paste((30, 50, 30), (640, 180, 880, 540))
            replay.paste((30, 10, 30), (880, 180, 1120, 540))
            replay.save(b)
            result, _ = compare_images(a, b, prior, meadow_detail=True)
            crop = result["meadow_2x"]
            self.assertEqual(crop["green_ref"], 0)
            self.assertEqual(crop["green_current"], 20)
            self.assertEqual(crop["green_motion"], 20)
            self.assertEqual(crop["luma_ref"], 10)
            self.assertEqual(crop["luma_current"], 12)
            self.assertEqual(crop["temporal_residual"], 12)
            self.assertEqual(crop["temporal_mse"], (2 ** 2 + 22 ** 2) / 2)
            self.assertEqual(crop["green_change_mse"], 20 ** 2)
            sparse = result["meadow_sparse"]
            self.assertEqual(sparse["temporal_mse"], 22 ** 2)
            self.assertEqual(sparse["green_change_mse"], 20 ** 2)
            self.assertEqual(sparse["green_outliers"], 0.)
            self.assertEqual(sparse["rgb_mse"], (2 * 10 ** 2 + 30 ** 2) / 3)
            self.assertAlmostEqual(crop["rgb_mse"], (5 * 10 ** 2 + 30 ** 2) / 6)
            self.assertAlmostEqual(crop["mean_absolute_channel_error"], 80 / 6)
            self.assertNotIn("meadow_2x", compare_images(a, b)[0])

    def test_cached_pair_keeps_both_captures_intact(self):
        with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)):
            folders = [Path(tmp) / key for key in ("ref", "replay")]
            row = dict(slot=0, status="ok", file="000000.png", eye=[0, 0, 0], seed=1,
                       direction=[0, -1, 0], fov=60, far=6000)
            for folder in folders:
                folder.mkdir()
                Image.new("RGB", (4, 4)).save(folder / row["file"])
                (folder / "frames.jsonl").write_text(json.dumps(row))
                (folder / "comparison.json").write_text("unchanged")
                files = {p.name: digest(p) for p in folder.iterdir()}
                (folder / "complete.json").write_text(json.dumps(dict(key="test", files=files)))
            with patch("builtins.print"):
                report = cached_pair(*folders)
            result = json.loads((report / "comparison.json").read_text())["0"]
            self.assertNotIn("meadow_2x", result)
            for folder in folders:
                self.assertEqual((folder / "comparison.json").read_text(), "unchanged")
                self.assertFalse((folder / "compare.html").exists())
            (folders[1] / row["file"]).write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "changed since capture"):
                cached_pair(*folders)
