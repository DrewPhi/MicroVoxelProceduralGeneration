"""CPU checks for the fast workflow. Never launches the game."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from evaluate import (check_sampling, diagnostics, digest, flight_settings, quick, reusable,
                      select, survey_options, timings)


class Evaluation(unittest.TestCase):
    def test_bomb_launcher_strength_and_seed(self):
        # Exercise both shell launchers with an argument recorder in place of the GPU game.
        with tempfile.TemporaryDirectory() as tmp:
            recorder = Path(tmp) / "frontier"
            recorder.write_text("""#!/bin/bash
echo "$FRONTIER_EARTH $FRONTIER_EARTH_BOMBS $FRONTIER_BOMB_STRENGTH $FRONTIER_HIGHLANDS_EXPLORE"
printf '%s\\n' "$@"
""")
            recorder.chmod(0o700)
            def launch(*args):
                return subprocess.run(["./tools/play_earth.sh", "bomb", *args], text=True,
                                      capture_output=True, env=dict(os.environ, FRONTIER_HIGHLANDS_BIN=str(recorder)))
            for args, strength in [((), 1), (("25",), 25), (("100",), 100), (("--seed", "44"), 1),
                                   (("101",), 101), (("1000", "--seed", "44"), 1000),
                                   (("4294967296",), 4294967296), (("25", "--seed", "44"), 25)]:
                result = launch(*args)
                self.assertEqual(result.returncode, 0, result.stderr)
                flags = result.stdout.splitlines()
                self.assertEqual(flags[0], f"1 1 {strength} random")
                seed = flags[flags.index("--seed") + 1]
                self.assertTrue(0 <= int(seed) < 2**32)
                if "--seed" in args:
                    self.assertEqual(seed, "44")
                self.assertIn(f"bomb {strength} --seed {seed}", result.stderr)
            for invalid in ["0", "-2", "2.5", "nan", ""]:
                self.assertEqual(launch(invalid).returncode, 2)

    def test_motion_error_is_relative_to_reference_change(self):
        from PIL import Image
        from survey_review import adjacent, compare_images
        pose = dict(slot=1, seed=0, eye=[1, 1, 1], direction=[0, 1, 0], far=6000, fov=60)
        self.assertTrue(adjacent(pose, dict(pose, slot=2, roll=2)))
        self.assertFalse(adjacent(pose, dict(pose, slot=2, seed=1)))
        self.assertFalse(adjacent(pose, dict(pose, slot=2, eye=[50, 1, 1])))
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.png", Path(tmp) / "b.png"
            Image.new("L", (2, 2), 20).save(a)
            Image.new("L", (2, 2), 10).save(b)
            _, prior = compare_images(a, b)
            Image.new("L", (2, 2), 40).save(a)
            Image.new("L", (2, 2), 30).save(b)
            result, _ = compare_images(a, b, prior)
            self.assertEqual(result["temporal_residual"], 0)
            result, _ = compare_images(b, a, prior)
            self.assertEqual(result["temporal_residual"], 20)

    def test_spatial_reference_survives_replay_options(self):
        path = Path("renderer/tests/earth_motion/frames.jsonl")
        for pattern in ("reference4", "reference16", "temporal1"):
            options, _ = survey_options(SimpleNamespace(replay=path, far=None, sampling=pattern))
            self.assertEqual(options[-2:], ["--sampling", pattern])
            extended, _ = survey_options(
                SimpleNamespace(replay=path, far=None, sampling=pattern, horizon=True)
            )
            self.assertEqual(extended, [*options, "--horizon"])

    def test_pair_compares_the_same_pose_and_leaves_the_reference_alone(self):
        from PIL import Image
        from survey_review import pair
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a", Path(tmp) / "b"
            a.mkdir()
            b.mkdir()
            row = dict(slot=0, seed=12, eye=[0, 0, 0], direction=[0, 0, 1], far=6000,
                       fov=60, status="ok", file="0.png", hits=dict(sha256="same"))
            for folder, color in [(a, (0, 0, 0)), (b, (0, 0, 3))]:
                Image.new("RGB", (2, 2), color).save(folder / "0.png")
                (folder / "frames.jsonl").write_text(json.dumps(row))
            with patch("builtins.print"):
                pair(a, {0: row}, b)
            self.assertEqual(len(list(a.iterdir())), 2)
            metric = json.loads((b / "comparison.json").read_text())["0"]
            self.assertEqual(metric["changed_pixels"], 4)
            self.assertEqual(metric["mean_absolute_channel_error"], 1)
            self.assertTrue(metric["identical_hits"])
            with self.assertRaises(ValueError):
                pair(a, {0: dict(row, roll=1)}, b)

    def test_horizon_reference_uses_native_hit_centres_and_excludes_sky(self):
        import numpy as np
        from flyover import native_ranges
        from PIL import Image
        from survey_review import pair

        # Eye and hits share half-cell phase in X and Z. Vary only Y
        # to catch a missed or double application of the world datum.
        eye = [0.03125, 0.03125, 0.03125]
        hits = np.zeros((6, 6), dtype=np.int32)
        hits[:, 1] = np.array([0, 5900, 6000, 6050, 6150, -9000]) * 16 - 1440
        hits[:, 5] = [0, 1, 1, 2, 1, 1]
        hits[4, 3] = 1
        tags = native_ranges(hits, eye).reshape((2, 3))
        self.assertEqual(tags.tolist(), [[0, 10, 0], [19, 28, 14]])
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a", Path(tmp) / "b"
            a.mkdir()
            b.mkdir()
            row = dict(slot=0, seed=12, eye=eye, direction=[0, 0, 1], far=10000,
                       fov=60, status="ok", file="0.png", hits=dict(ranges="000000.ranges.npz"))
            other = dict(row, far=6000, native=dict(horizon="test"))
            (b / "frames.jsonl").write_text(json.dumps(other))
            np.savez_compressed(a / row["hits"]["ranges"], tags=tags)
            Image.new("RGB", (3, 2), (20, 0, 0)).save(a / "0.png")
            Image.new("RGB", (3, 2), (17, 0, 3)).save(b / "0.png")
            with self.assertRaises(ValueError):
                pair(a, {0: row}, b)
            with patch("builtins.print"):
                pair(a, {0: row}, b, horizon_pair=True)
            metric = json.loads((b / "comparison.json").read_text())["0"]
            self.assertNotIn("identical_hits", metric)
            ranges = metric["native_range_m"]
            self.assertEqual(sum(v["count"] for v in ranges.values()), 4)
            self.assertEqual(ranges["6000_6150"]["water"]["bias_rgb"], [-3, 0, 3])
            self.assertEqual(ranges["6150_6600"]["plants"]["mean_absolute_channel_error"], 2)
            self.assertIsNone(ranges["over_8000"]["reference_edge_contrast"])

    def test_first_hits_cover_geometry_face_pigment_and_water(self):
        import struct
        from flyover import hit_digest
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "frame.hits"
            path.write_bytes(bytes(24) + struct.pack("<6i", -1, 12, 8, -2, -3, 1)
                             + struct.pack("<6i", 99, 1, 3, 0, 2, 2))
            report = hit_digest(path, 3)
            self.assertEqual(report["sky_solid_water"], [1, 1, 1])
            self.assertEqual(report["sha256"], digest(path))
            with self.assertRaises(ValueError):
                hit_digest(path, 4)
            path.write_bytes(struct.pack("<6i", 0, 1, 0, 0, 4, 1))
            with self.assertRaises(ValueError):
                hit_digest(path, 1)

    def test_flight_diagnostics_keep_warmup_and_unavailable_gpu_samples_out(self):
        report = dict(frames=dict(sample_count=3, accepted_frames=3),
                      frame_observations=dict(frames=[dict(frame_ms=t) for t in (500, 44, 33, 20)]),
                      native_visibility_gpu=dict(stages=["beam", "trace", "resume"]),
                      native_beam_gpu=dict(samples=0, p50_ms=None),
                      native_trace_gpu=dict(samples=2, p50_ms=10.8))
        details = diagnostics(report)
        self.assertEqual(details["max_frame_ms"], 44)
        self.assertEqual(details["frames_over_33ms"], 1)
        self.assertEqual(details["frames_over_16ms"], 3)
        self.assertEqual(details["measured_intervals"], 3)
        self.assertEqual(set(details["gpu"]), {"trace"})
        report["frames"]["sample_count"] = 5
        self.assertNotIn("max_frame_ms", diagnostics(report))

    def test_display_budgets_exclude_exact_boundary_and_report_appearance(self):
        rows = [dict(frame_ms=t) for t in (10, 1000 / 60, 1000 / 30, 34)]
        details = diagnostics(dict(frames=dict(sample_count=4, accepted_frames=4),
                                   frame_observations=dict(frames=rows),
                                   render_appearance_version=10,
                                   native_volume=dict(source_version=65578, nearby=dict(side=2048))))
        self.assertEqual(details["frames_over_16ms"], 2)
        self.assertEqual(details["frames_over_33ms"], 1)
        self.assertEqual(details["render_appearance_version"], 10)
        self.assertEqual(details["source_version"], 65578)
        self.assertEqual(details["nearby"], dict(side=2048))

    def test_publications_align_with_subsequent_frame_intervals(self):
        native = dict(encoded_frames=10, local_publication=dict(
            recent=[dict(encode_index=i) for i in [0, 2, 4, 8, 9]]))
        report = dict(frames=dict(sample_count=7, accepted_frames=7), native_volume=native,
                      frame_observations=dict(frames=[dict(frame_ms=t) for t in
                          (500, 400, 300, 11, 12, 13, 14, 15, 19, 17)]))
        info = diagnostics(report)["publication_intervals"]
        self.assertEqual([x["following_ms"] for x in info["windows"]],
                         [[11, 12, 13], [13, 14, 15], [17]])
        self.assertEqual(info["intervals"], 6)
        self.assertEqual(info["max_following_ms"], 17)
        self.assertEqual(info["max_other_ms"], 19)
        native["encoded_frames"] = 20
        self.assertNotIn("publication_intervals", diagnostics(report))

    def test_motion_replay_preserves_subcell_pose_and_roll(self):
        from flyover import replay
        path = Path("renderer/tests/earth_motion/frames.jsonl")
        records = [json.loads(row) for row in path.read_text().splitlines()]
        requests = [request for _, _, request in replay(path)]
        self.assertEqual(requests, [r["request"] for r in records])
        self.assertEqual(len(requests), json.loads(path.with_name("run.json").read_text())["requested"])
        self.assertTrue(any(req[7] != 0 for req in requests))
        self.assertTrue(0 < requests[1][1] - requests[0][1] < .0625)

    def test_garden_keeps_its_anchor_and_rejects_stale_lighting(self):
        from flyover import GARDEN, check_garden, garden_delta, replay
        import numpy as np
        from PIL import Image
        path = Path("renderer/tests/earth_garden/frames.jsonl")
        jobs = list(replay(path, garden=True))
        self.assertEqual([s for s, _, _ in jobs], list(range(len(GARDEN))))
        self.assertTrue(all(req == jobs[0][2] for _, _, req in jobs))
        rows, previous = [], None
        for slot, state in enumerate([0, 1, 2, 3, 4, 4, 4, 0]):
            light = dict(tops=state, crown_maps=int(state > 0),
                         flags=512 * (state >= 3) + 1024 * (state == 4), excavated=int(state == 4))
            record = dict(phase=GARDEN[slot], light=light, released=int(slot == 2), edits=state)
            row = dict(slot=slot, status="ok", hits=state, eye=[int(slot == 5), 0, 0],
                       native=dict(garden=record))
            hits = np.array([[state, 0, 0, 0, 1, 1], [9, 0, 0, 0, 1, 1]], dtype="<i4")
            previous = garden_delta(row, previous, hits, Image.new("RGB", (2, 1), (state, 0, 0)))
            rows.append(row)
        self.assertEqual(rows[4]["native"]["garden"]["changed_receivers"], 1)
        check_garden(rows)
        rows[6]["native"]["garden"]["light"]["tops"] = 1
        with self.assertRaisesRegex(ValueError, "return changed light"):
            check_garden(rows)
        rows[6]["native"]["garden"]["light"]["tops"] = 4
        rows[7]["hits"] = 2
        with self.assertRaisesRegex(ValueError, "undo changed hits"):
            check_garden(rows)

    def test_temporal_flights_must_use_the_requested_sampler(self):
        check_sampling({}, "native")  # Embedded baselines before reconstruction
        with self.assertRaises(ValueError):
            check_sampling({}, "temporal2")
        dense = dict(display_sampling="temporal1", reconstruction=dict(interleaved_frames=4))
        with self.assertRaises(ValueError):
            check_sampling(dict(native_volume=dense), "temporal1")
        dense["reconstruction"] = dict(full_resolution_frames=4)
        check_sampling(dict(native_volume=dense), "temporal1")
        native = dict(display_sampling="temporal2", reconstruction=dict(interleaved_frames=0))
        with self.assertRaises(ValueError):
            check_sampling(dict(native_volume=native), "temporal2")
        native["reconstruction"]["interleaved_frames"] = 119
        check_sampling(dict(native_volume=native), "temporal2")
        with self.assertRaises(ValueError):
            check_sampling(dict(native_volume=native), "native")

    def test_weather_overrides_include_clear_sky_and_default_to_inheritance(self):
        path = Path("renderer/tests/earth_weather/frames.jsonl")
        inherited, _ = survey_options(SimpleNamespace(replay=path, far=None))
        clear, _ = survey_options(SimpleNamespace(replay=path, far=None, cloud_coverage=0., overcast=0.))
        self.assertEqual(clear, [*inherited, "--cloud-coverage", "0.0", "--overcast", "0.0"])
        rain, _ = survey_options(SimpleNamespace(replay=path, far=None, weather="rain", weather_phase=0.))
        self.assertEqual(rain, [*inherited, "--weather", "rain", "--weather-phase", "0.0"])
        storm, _ = survey_options(SimpleNamespace(replay=path, far=None, weather="convective", weather_age=240))
        self.assertEqual(storm, [*inherited, "--weather", "convective", "--weather-age", "240"])
        poses = [json.loads(row) for row in path.read_text().splitlines()]
        self.assertEqual(len(poses), json.loads(path.with_name("run.json").read_text())["requested"])
        self.assertLess(poses[-5]["eye"][1], 1450)
        self.assertGreater(poses[-1]["eye"][1], 2750)

    def test_replay_uses_both_source_files(self):
        path = Path("renderer/tests/earth_views/frames.jsonl").resolve()
        options, sources = survey_options(SimpleNamespace(replay=path, far=18000))
        self.assertEqual(sources, (path, path.with_name("run.json")))
        self.assertIn("--keep-similar", options)
        self.assertIn("--close", options)
        self.assertEqual(options[-2:], ["--far", "18000"])
        manifest = json.loads(sources[1].read_text())
        views = [json.loads(line) for line in path.read_text().splitlines()]
        self.assertEqual(len(views), manifest["requested"])
        self.assertEqual([v["slot"] for v in views], list(range(len(views))))
        for view in views:
            seed, x, z, _, _, _, y = view["request"]
            self.assertEqual(view["seed"], seed)
            self.assertEqual(view["eye"], [x, y, z])

    def test_native_output_is_checked_at_both_sizes(self):
        report = dict(renderer_backend="volumetric-highlands", seed=0, camera_start={},
                      projection={}, adapter="test", route_step_seconds=1 / 60,
                      route_speed_mps=80, msaa_samples=1, vsync=False, route_clock="frame",
                      route="Fly", warmup=dict(frames=30), visual=dict(render_scale=1),
                      voxel_filter=False, native_shading_filter=False,
                      representation=dict(levels=1, finest_spacing_m=0.0625, triangles=0))
        report["output"] = dict(width=1920, height=1080)
        self.assertEqual(flight_settings(report, 1920)["seed"], 0)
        with self.assertRaises(ValueError):
            flight_settings(report)
        report["output"] = dict(width=1280, height=720)
        self.assertEqual(flight_settings(report)["seed"], 0)
        report["route"] = "BankReturn"
        self.assertEqual(flight_settings(report, route="BankReturn")["seed"], 0)
        with self.assertRaises(ValueError):
            flight_settings(report)

    def test_change_selection(self):
        self.assertEqual(select({"EARTH_68.md"}), set())
        self.assertEqual(select({"world/src/earth.rs"}), {"earth"})
        self.assertEqual(select({"habitat/src/canopy.rs"}), {"flora"})
        self.assertEqual(select({"habitat/src/gameplay.rs"}), {"flora", "aircraft", "destruction"})
        self.assertEqual(select({"habitat/src/lib.rs"}), {"flora", "renderer"})
        self.assertEqual(select({"renderer/src/aircraft_sr71.rs"}), {"renderer", "aircraft"})
        self.assertEqual(select({"world/src/highlands_water.rs", "tools/flyover.py"}),
                         {"earth", "water", "tools"})

    def test_clearance_runs_in_both_packages_and_generators(self):
        with patch("evaluate.run") as run:
            with patch("builtins.print"):
                quick({"aircraft", "flora"})
        seen = set()
        for args, kwargs in run.call_args_list:
            package = args[args.index("-p") + 1]
            if "--include-ignored" in args:
                filters = args[args.index("--include-ignored") + 1:]
                self.assertTrue(filters)
                if package == "frontier-renderer":
                    self.assertEqual(filters, ("highlands_clearance_", "desktop_runway_surface", "--show-output"))
            if "highlands_clearance_" in args:
                seen.add((package, kwargs.get("earth", False)))
        self.assertEqual(seen, {(pkg, earth)
                                for pkg in ("frontier-habitat", "frontier-renderer")
                                for earth in (False, True)})

    def test_gallery_requires_unchanged_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            gallery = Path(tmp)
            image = gallery / "frame.jpg"
            image.write_bytes(b"saved")
            self.assertFalse(reusable(gallery, "a"))
            (gallery / "complete.json").write_text(json.dumps(
                {"key": "a", "files": {image.name: digest(image)}}))
            self.assertTrue(reusable(gallery, "a"))
            self.assertFalse(reusable(gallery, "b"))
            image.write_bytes(b"truncated")
            self.assertFalse(reusable(gallery, "a"))
            image.unlink()
            self.assertFalse(reusable(gallery, "a"))

    def test_truncated_flights_are_not_timings(self):
        data = dict(benchmark_failed=False, benchmark_interrupted=False,
                    benchmark_requested_frames=120, projection=dict(far_m=6000),
                    frames=dict(sample_count=89, p50_ms=10, p95_ms=12, p99_ms=15))
        self.assertEqual(timings(data, 120), [10, 12, 15])
        data["frames"]["sample_count"] = 5
        with self.assertRaises(ValueError):
            timings(data, 120)
