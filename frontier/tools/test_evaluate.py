"""CPU checks for the fast workflow. Never launches the game."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from evaluate import (check_sampling, check_live_hangar, collapse_intervals, diagnostics, digest, flight_settings, quick, reusable,
                      select, survey_options, timings, water_scene)


class Evaluation(unittest.TestCase):
    def test_collapse_intervals_capture_stall_at_trigger_excluding_warmup(self):
        rows = [{"frame_ms": ms} for ms in [0, 500, 10, 10, 100, 10, 10]]
        report = dict(frame_observations=dict(frames=rows), frames=dict(sample_count=5, accepted_frames=5))
        phases = collapse_intervals(report, 7, 3)
        self.assertAlmostEqual(phases["all"]["mean_fps"], 5000 / 140)
        self.assertEqual(phases["before"]["mean_fps"], 100)
        self.assertEqual(phases["first_second"]["worst_at"], 3)
        self.assertEqual(phases["first_second"]["p99_ms"], 100)
        self.assertEqual(phases["first_second"]["over_33ms"], 1)
        with self.assertRaises(ValueError):
            collapse_intervals(report, 8, 3)
        rows[5]["frame_ms"] = float("nan")
        with self.assertRaises(ValueError):
            collapse_intervals(report, 7, 3)

    def test_live_hangar_requires_all_deadlines_and_measured_intervals(self):
        run = dict(complete=True, scene_steps=2400, scene_hz=120, wall_s=21.2,
                   trigger_frame=12, six_second_frame=16)
        clock = dict(requested_ns=20_000_000_000, admitted_ns=20_000_000_000, outstanding_ns=0)
        report = dict(live_hangar=run, interactive_physics=clock, fixed_replay=False,
                      frame_observations=dict(frames=[{"frame_ms": 10}] * 20),
                      frames=dict(sample_count=9, accepted_frames=9))
        self.assertEqual(check_live_hangar(report), 20)
        phases = collapse_intervals(report, 20, 12, 16)
        self.assertEqual(phases["seconds_2_to_6"]["count"], 4)
        self.assertEqual(phases["later"]["count"], 3)
        for part, key, value in [(run, "scene_steps", 2399), (clock, "outstanding_ns", 1),
                                   (report, "fixed_replay", True), (report["frames"], "sample_count", 8)]:
            old = part[key]
            part[key] = value
            with self.assertRaises(ValueError):
                check_live_hangar(report)
            part[key] = old

    def test_development_launcher_is_explicit(self):
        with patch("evaluate.build") as build, patch("builtins.print"):
            quick({"launcher"}, shaders=True)
            build.assert_called_once_with(True)
            quick({"launcher"})
            build.assert_called_with(False)

    def test_water_capture_uses_live_camera_and_a_private_ship_checkpoint(self):
        def run(command, env, **kwargs):
            self.assertIn("--benchmark-input-lock", command)
            self.assertNotIn("--capture", command)
            self.assertEqual(command[command.index("--frames") + 1], "72")
            default = args.sampling == "default"
            if default:
                self.assertNotIn("FRONTIER_SAMPLING", env)
                self.assertNotIn("FRONTIER_EVAL_MEADOW", env)
            else:
                self.assertEqual(env["FRONTIER_SAMPLING"], args.sampling)
            self.assertEqual(env["FRONTIER_FIXED_REPLAY"], "1")
            path = Path(command[command.index("--report") + 1])
            image = Path(command[command.index("--capture-on-exit") + 1])
            self.assertEqual(path.parent, image.parent)
            self.assertEqual(Path(env["FRONTIER_SAIL_SAVE"]).parent, path.parent)
            image.touch()
            path.write_text(json.dumps({"seed": 0, "ocean_launch_m": [4, 0, 7], "fixed_replay": True,
                                        "benchmark_requested_frames": 72, "wake_impulses": {"worker_failures": 0},
                                        "native_volume": {"worktree_shader": False,
                                                          "display_sampling": "adaptive" if default else args.sampling,
                                                          "integrated_meadow": default or args.meadow},
                                        "voxel_ripples": {"transfers": 44}}))

        args = SimpleNamespace(seed=0, water_scene="ship", sampling="adaptive", ticks=72, width=640, meadow=True, shaders=False)
        with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)), \
                patch("evaluate.subprocess.run", side_effect=run), patch("builtins.print"):
            water_scene(args)
            args.sampling, args.meadow = "native", False
            water_scene(args)
            args.sampling = "default"
            water_scene(args)
            args.shaders = True
            with self.assertRaisesRegex(ValueError, "shader source"):
                water_scene(args)
            args.shaders = False
            args.seed = 1
            with self.assertRaisesRegex(ValueError, "requested seed"):
                water_scene(args)

    def test_earth_watercraft_select_one_seed_and_isolate_ship_save(self):
        with tempfile.TemporaryDirectory() as tmp:
            recorder = Path(tmp) / "frontier"
            recorder.write_text("""#!/bin/bash
echo "$FRONTIER_EARTH/$FRONTIER_HIGHLANDS_EXPLORE/$FRONTIER_CONSTITUTION/$FRONTIER_JETSKI/$FRONTIER_ROWBOAT"
echo "$FRONTIER_SAIL_SAVE"
printf '%s\\n' "$@"
""")
            recorder.chmod(0o700)
            env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
            env["FRONTIER_HIGHLANDS_BIN"] = str(recorder)
            for mode, expected in [("ship", "1//1//"), ("jetski", "1///1/"), ("rowboat", "1////head")]:
                for args in (["--seed", "00044"], []):
                    result = subprocess.run(["./tools/play_earth.sh", mode, *args], text=True,
                                            capture_output=True, env=env, check=True)
                    trial, save, *flags = result.stdout.splitlines()
                    self.assertEqual(trial, expected)
                    self.assertEqual(flags.count("--seed"), 1)
                    seed = flags[flags.index("--seed") + 1]
                    self.assertTrue(0 <= int(seed) < 2**32)
                    if args:
                        self.assertEqual(seed, "44")
                    self.assertEqual(save, f"output/earth-ship/{seed}.bin" if mode == "ship" else "")
                    self.assertNotIn("--red-pickaxe", flags)
                    self.assertIn(f"{mode} --seed {seed}", result.stderr)

    def test_earth_spillway_reopens_legacy_waterfall_seeds(self):
        with tempfile.TemporaryDirectory() as tmp:
            recorder = Path(tmp) / "frontier"
            recorder.write_text("""#!/bin/bash
echo "$FRONTIER_EARTH/$FRONTIER_HIGHLANDS_EXPLORE/$FRONTIER_EARTH_SPILLWAY"
printf '%s\\n' "$@"
""")
            recorder.chmod(0o700)
            env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
            env.update(FRONTIER_HIGHLANDS_BIN=str(recorder), FRONTIER_EARTH_SPILLWAY="1")
            for mode, args, seed in [("spillway", [], "12"), ("spillway", ["--seed", "44"], "44"),
                                      ("waterfall", ["--seed", "44"], "44")]:
                result = subprocess.run(["./tools/play_earth.sh", mode, *args], text=True,
                                        capture_output=True, env=env, check=True)
                trial, *flags = result.stdout.splitlines()
                self.assertEqual(trial, "1/waterfall/" + ("1" if mode == "spillway" else ""))
                self.assertEqual(flags.count("--seed"), 1)
                self.assertEqual(flags[flags.index("--seed") + 1], seed)
                self.assertEqual("--eye" in flags, not args)
                self.assertIn(f"{mode} --seed {seed}", result.stderr)

    def test_earth_creature_presets_preserve_game_flags(self):
        with tempfile.TemporaryDirectory() as tmp:
            recorder = Path(tmp) / "frontier"
            recorder.write_text("""#!/bin/bash
echo "$FRONTIER_EARTH/$FRONTIER_HIGHLANDS_EXPLORE/$FRONTIER_CONURE/$FRONTIER_FOX/$FRONTIER_KOI$FRONTIER_WALKERS"
echo "$FRONTIER_ECOLOGY/$FRONTIER_EXPEDITION"
if [[ $FRONTIER_EXPEDITION ]]; then echo "expedition-save=$FRONTIER_EXPEDITION_SAVE"; fi
printf '%s\\n' "$@"
""")
            recorder.chmod(0o700)
            clean = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
            clean["FRONTIER_HIGHLANDS_BIN"] = str(recorder)
            # An older expedition launcher ignores custom species and would
            # otherwise open the stock wildlife save for the same world.
            args = ["./tools/play_earth.sh", "expedition", "--species",
                    "creatures/examples/newt.json", "--seed", "68"]
            failed = subprocess.run(args, env=clean, text=True, capture_output=True)
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("custom species launcher", failed.stderr)
            self.assertEqual(failed.stdout, "")
            with recorder.open("a") as f:
                f.write('if [[ $FRONTIER_WILDLIFE_FILE ]]; then echo "species=$FRONTIER_WILDLIFE_FILE"; fi\n')
            ok = subprocess.run(args, env=clean, text=True, capture_output=True, check=True)
            self.assertIn("species=" + str(Path(args[3]).absolute()), ok.stdout)
            for preset, seed, flags in [("companions", "1270969192", "1/random/1/1/"),
                                        ("pack", "1270969192", "1/random/1/16/"),
                                        ("wildlife", "1270969192", "1/random/1/1/meerkat,fox,humanoid,deer,spider"),
                                        ("browse", "2715813613", "1/random/0/0/0deer"),
                                        ("herd", "3744885251", "1/random/0/0/0deer,deer,deer,deer,deer,deer"),
                                        ("hunt", "1270969192", "1/random/0/0/0fox,meerkat,meerkat,meerkat,meerkat"),
                                        ("flock", "3744885251", "1/random/1/0/0"),
                                        ("school", "44", "1/random/0/0/1"),
                                        ("nature", "3744885251", "1/random/1/0/0deer,deer,deer,deer,deer,deer"),
                                        ("koi", "44", "1/random///1"), ("flowers", "3744885251", "1/random///")]:
                result = subprocess.run(["./tools/play_earth.sh", preset, "--frames", "32"],
                                        env=clean, text=True, capture_output=True, check=True)
                line, mode, *args = result.stdout.splitlines()
                self.assertEqual(mode, "1/" if preset in ("nature", "browse", "herd", "flock", "school", "hunt") else "/")
                self.assertEqual(line, flags)
                self.assertEqual(args[args.index("--seed") + 1], seed)
                self.assertEqual(args[args.index("--frames") + 1], "32")
                self.assertEqual(args.count("--eye"), 1)
                self.assertEqual(args.count("--target"), 1)
            for seed in ("0", "4294967295"):
                result = subprocess.run(["./tools/play_earth.sh", "expedition", "--seed", seed],
                                        env=clean, text=True, capture_output=True, check=True)
                _, mode, *args = result.stdout.splitlines()
                self.assertEqual(mode, "/1")
                self.assertIn("expedition-save=1", args)
                self.assertNotIn("--eye", args)
                self.assertEqual(args[args.index("--seed") + 1], seed)
                self.assertIn("expedition --seed " + seed, result.stderr)
                fresh = subprocess.run(["./tools/play_earth.sh", "expedition", "--fresh", "--seed", seed],
                                       env=clean, text=True, capture_output=True, check=True)
                self.assertIn("expedition-save=0", fresh.stdout.splitlines())
                self.assertNotIn("--fresh", fresh.stdout)
                self.assertIn("expedition --fresh --seed " + seed, fresh.stderr)
                self.assertEqual(fresh.stdout.splitlines().count("--seed"), 1)

    def test_expensive_physics_profile_is_opt_in(self):
        self.assertNotIn("physics-load", select({"Cargo.lock"}))
        with patch("evaluate.run") as run, patch("builtins.print"):
            quick({"physics-load"})
        self.assertEqual(run.call_count, 3)
        self.assertIn("mixed_material_collapse_pressure", run.call_args_list[0].args[-1])
        self.assertIn("highlands_edit_packet_pressure", run.call_args_list[1].args)
        self.assertIn("compact_body_carve_pressure", run.call_args_list[1].args)
        self.assertIn("earth_hangar_", run.call_args_list[2].args)
        for call in run.call_args_list:
            self.assertIn("--release", call.args)
            self.assertIn("--ignored", call.args)
            self.assertIn("--test-threads=1", call.args)
            self.assertNotIn("--config", call.args)
        self.assertTrue(run.call_args.kwargs["earth"])
        self.assertIn("earth_blast_edit_cost", run.call_args.args)
        self.assertIn("earth_blast_releases_supported_deck", run.call_args.args)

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

    def test_wreckage_debits_must_balance_solved_pair_loss(self):
        from evaluate import verify_wreckage_work
        damage = dict(wreckage_pair_loss_j=420., wreckage_pair_joints_j=350.,
                      wreckage_pair_launch_j=30., wreckage_pair_heat_j=40.)
        verify_wreckage_work(damage)
        for extra in (float("nan"), 31., -10.):
            with self.assertRaises(ValueError):
                verify_wreckage_work(dict(damage, wreckage_pair_launch_j=extra))

    def test_blast_checks_individual_owners_mass_and_work(self):
        from evaluate import verify_blast
        event = dict(chips=2, removed=9, retained=3, exported=6,
                     detached_materials={"Wood": 3}, detached_exported=3, detached_exported_kg=.44,
                     removed_kg=4.5, retained_kg=1.5, exported_kg=3.,
                     pressure_work_j=10., pressure_damage_j=2., chip_motion_j=15.,
                     release_motion_j=1., remaining_j=1572., budget_j=1600.,
                     materials=dict(Stone=dict(removed=8, retained=3, exported=5),
                                    Wood=dict(removed=1, retained=0, exported=1)))
        verify_blast(event)
        for key, bad in [("chips", 33), ("remaining_j", -1.), ("pressure_work_j", float("nan")),
                         ("detached_exported", 2), ("detached_exported_kg", 0.),
                         ("detached_materials", {"Wood": 4, "Stone": -1}), ("budget_j", 1599.), ("retained_kg", 0.9), ("exported", 7)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                verify_blast(dict(event, **{key: bad}))
        event["materials"]["Stone"]["removed"] -= 1
        event["materials"]["Wood"]["removed"] += 1
        with self.assertRaises(ValueError):
            verify_blast(event)

    def test_range_flags_do_not_leak_to_regular_bombs(self):
        with tempfile.TemporaryDirectory() as tmp:
            recorder = Path(tmp) / "frontier"
            recorder.write_text("""#!/bin/bash
echo "$FRONTIER_EARTH $FRONTIER_EARTH_BOMBS $FRONTIER_BOMB_STRENGTH $FRONTIER_HIGHLANDS_EXPLORE ${FRONTIER_EARTH_DEMOLITION:-no}"
printf '%s\\n' "$@"
""")
            recorder.chmod(0o700)
            for mode, args, seed, expected in [
                    ("hangar", [], "44", "1 hangar"),
                    ("hangar", ["--seed", "12"], "12", "1 hangar"),
                    ("demolition", ["25", "--seed", "975"], "975", "25 1"),
                    ("bomb", ["--seed", "7"], "7", "1 no")]:
                result = subprocess.run(["./tools/play_earth.sh", mode, *args],
                    capture_output=True, text=True, check=True,
                    env=dict(os.environ, FRONTIER_HIGHLANDS_BIN=str(recorder), FRONTIER_EARTH_DEMOLITION="hangar"))
                flags = result.stdout.splitlines()
                strength, scene = expected.split()
                self.assertEqual(flags[0], f"1 1 {strength} random {scene}")
                self.assertEqual(flags[flags.index("--seed") + 1], seed)
                self.assertEqual(flags[flags.index("--player-edit")+1], "off")

    def test_motion_error_is_relative_to_reference_change(self):
        from PIL import Image
        from survey_review import adjacent, compare_images
        pose = dict(slot=1, seed=0, eye=[1, 1, 1], direction=[0, 1, 0], far=6000, fov=60)
        self.assertTrue(adjacent(pose, dict(pose, slot=2, roll=2)))
        jump = dict(pose, slot=2, eye=[pose["eye"][0]+33, *pose["eye"][1:]])
        self.assertFalse(adjacent(pose, jump))
        self.assertTrue(adjacent(pose, jump, 48))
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

    def test_coherent_changes_are_local_and_signed(self):
        from PIL import Image
        from survey_review import compare_images
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.png", Path(tmp) / "b.png"
            image = Image.new("L", (33, 17), 100)
            image.save(a)
            _, prior = compare_images(a, a)
            image.paste(124, (16, 0, 32, 16))
            image.save(b)
            metrics, _ = compare_images(a, b, prior)
            self.assertEqual(metrics["peak_tile_change"], 24)
            image.paste(76, (16, 0, 24, 16))
            image.save(b)
            metrics, _ = compare_images(a, b, prior)
            self.assertEqual(metrics["peak_tile_change"], 0)
            self.assertGreater(metrics["temporal_residual"], 0)

    def test_meadow_and_clipped_frames_cannot_pass_as_native(self):
        from evaluate import check_display
        path = Path("renderer/tests/earth_meadow/frames.jsonl")
        options, _ = survey_options(SimpleNamespace(replay=path, far=None, meadow=True))
        self.assertIn("--meadow", options)
        modes = [(None, False), (None, True), (256, False)]
        for distance, meadow in modes:
            report = dict(native_volume=dict(diagnostic_range_m=distance, integrated_meadow=meadow))
            for requested in modes:
                if requested == (distance, meadow):
                    check_display(report, *requested)
                else:
                    with self.assertRaises(ValueError):
                        check_display(report, *requested)

    def test_reference_convergence_uses_identical_cameras(self):
        root = Path("renderer/tests/earth_reconstruction")
        sample = root.with_name("earth_reconstruction_convergence")
        manifest = json.loads((root / "run.json").read_text())
        subset = json.loads((sample / "run.json").read_text())
        for field in ("width", "height", "far", "earth", "sun", "spawn"):
            self.assertEqual(manifest[field], subset[field])
        poses = [json.loads(line) for line in (root / "frames.jsonl").read_text().splitlines()]
        actual = [json.loads(line) for line in (sample / "frames.jsonl").read_text().splitlines()]
        self.assertEqual(actual, [dict(poses[i], slot=j) for j, i in enumerate((24, 49, 87, 125))])

    def test_spatial_reference_survives_replay_options(self):
        path = Path("renderer/tests/earth_motion/frames.jsonl")
        for pattern in ("reference4", "reference16", "reference64", "reference256", "temporal1"):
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

    def test_motion_reports_green_residual_separately_from_real_change(self):
        from PIL import Image
        from survey_review import compare_images
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.png", Path(tmp) / "b.png"
            Image.new("RGB", (9, 6), (20, 30, 40)).save(a)
            _, state = compare_images(a, a)
            Image.new("RGB", (9, 6), (20, 40, 40)).save(a)
            Image.new("RGB", (9, 6), (20, 80, 40)).save(b)
            metrics, _ = compare_images(a, b, state)
            self.assertEqual(metrics["green_bias"], 40)
            self.assertEqual(metrics["green_ref"], 10)
            self.assertEqual(metrics["green_current"], 50)
            self.assertEqual(metrics["green_motion"], 40)
            self.assertEqual(metrics["green_flash"], 1)

    def test_ascent_streak_uses_projected_focus_and_relative_contrast(self):
        import numpy as np
        from survey_review import ascent_streak
        # At fov 90 the focus projects to row 60, 12 below centre.
        pose = dict(eye=[0, 1, 0], direction=[0, -4, 1], fov=90)
        old = dict(pose, eye=[0, 0, 0])
        y, x = np.indices((96, 96), dtype=np.int16)
        ref = 10 * ((x + y) % 2)
        trial = np.zeros_like(ref)
        trial[56:64, 64:] = 20 * (y[56:64, 64:] % 2)
        self.assertEqual(ascent_streak(ref, trial, old, pose), 100)
        self.assertEqual(ascent_streak(trial, ref, old, pose), -100)
        self.assertEqual(ascent_streak(trial, 2 * trial, old, pose), 0)
        self.assertIsNone(ascent_streak(ref, 0 * ref, old, pose))
        for other in (pose, dict(old, roll=1), dict(old, eye=[1, 0, 0]), dict(old, fov=60)):
            self.assertIsNone(ascent_streak(ref, trial, other, pose))

    def test_strong_edges_are_chosen_by_the_reference(self):
        from PIL import Image
        from survey_review import compare_images
        with tempfile.TemporaryDirectory() as tmp:
            a, b = Path(tmp) / "a.png", Path(tmp) / "b.png"
            image = Image.new("L", (4, 3))
            image.putpixel((1, 1), 48)
            image.save(a)
            Image.new("L", image.size).save(b)
            metrics, _ = compare_images(a, b)
            self.assertEqual(metrics["strong_edge_pixels"], 5)
            self.assertAlmostEqual(metrics["strong_edge_luma_error"], 48 / 5)
            self.assertNotIn("strong_edge_pixels", compare_images(b, a)[0])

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
        display_rows = [dict(row) for row in rows]
        for row in display_rows:
            del row["hits"]
        check_garden(display_rows, audit=False)
        rows[6]["native"]["garden"]["light"]["tops"] = 1
        with self.assertRaisesRegex(ValueError, "return changed light"):
            check_garden(display_rows, audit=False)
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

    def test_aa_modes_require_their_own_counters(self):
        for mode in ("stable", "fast", "adaptive", "checker", "flight"):
            with self.subTest(mode=mode):
                data = dict(display_sampling=mode, reconstruction={})
                report = dict(native_volume=data)
                with self.assertRaises(ValueError):
                    check_sampling(report, mode)
                key = "full_resolution_frames" if mode == "stable" else "interleaved_frames"
                data["reconstruction"][key] = 3
                check_sampling(report, mode)
                with self.assertRaises(ValueError):
                    check_sampling(report, "temporal2")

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
        self.assertEqual(select({"creatures/src/locomotion.rs", "creatures/viewer.html"}), {"creatures"})
        self.assertEqual(select({"renderer/src/creature_trial.rs", "renderer/src/creature_contact.rs"}),
                         {"creature-game"})
        self.assertEqual(select({"EARTH_68.md"}), set())
        self.assertEqual(select({"renderer/src/unified/visibility.wgsl"}), {"unified"})
        self.assertEqual(select({"world/src/earth.rs"}), {"earth"})
        self.assertEqual(select({"habitat/src/canopy.rs"}), {"flora"})
        self.assertEqual(select({"habitat/src/gameplay.rs"}), {"flora", "aircraft", "destruction"})
        self.assertEqual(select({"habitat/src/lib.rs"}), {"flora", "renderer"})
        self.assertEqual(select({"renderer/src/aircraft_sr71.rs"}), {"renderer", "aircraft"})
        self.assertEqual(select({"world/src/highlands_water.rs", "tools/flyover.py"}),
                         {"earth", "water", "tools"})

    def test_creature_inputs_validated_before_build(self):
        from evaluate import main
        for flags in [["--film"], ["--stills"], ["--herd"], ["--recovery"], ["--play"],
                      ["--creature", "humanoid", "--herd", "--recovery"],
                      ["--creature", "humanoid", "--play", "--film"],
                      ["--creature", "conure", "--herd"], ["--creature", "koi", "--recovery"],
                      ["--creature", "deer", "--in-game"], ["--in-game"],
                      ["--creature", "wildlife", "--film"], ["--creature", "herd", "--film"],
                      ["--creature", "ecosystem", "--in-game"], ["--creature", "ecosystem", "--play"],
                      ["--creature", "ecosystem", "--herd"], ["--creature", "ecosystem", "--recovery"],
                      ["--creature", "koi", "--in-game", "--seed", "2"],
                      ["--creature", "conure", "--in-game", "--seed", "42"],
                      ["--creature", "pack", "--play"], ["--creature", "climber", "--recovery"],
                      ["--creature", "spider", "--stills", "--film"],
                      ["--turntable", "--creature", "deer"], ["--turntable", "--seed", "-1"],
                      ["--turntable", "--water-scene", "ship"], ["--turntable", "--film"],
                      ["--creature", "meerkat", "--seed", "4294967296"],
                      ["--creature", "meerkat", "--width", "320"],
                      ["--creature", "meerkat", "--water-scene", "waterfall"]]:
            with self.subTest(flags=flags), patch("sys.argv", ["eval", "visual", *flags]), \
                 patch("sys.stderr"), patch("evaluate.acquire", side_effect=AssertionError):
                with self.assertRaises(SystemExit) as error:
                    main()
                self.assertEqual(error.exception.code, 2)

    def test_creature_performance_does_not_build_earth(self):
        from evaluate import main
        with patch("sys.argv", ["eval", "perf", "--creatures"]), patch.dict(os.environ), \
             patch("evaluate.acquire"), patch("evaluate.run") as run:
            main()
            calls = [c.args for c in run.call_args_list]
            self.assertEqual(len(calls), 2)
            self.assertIn("frontier-creatures", calls[0])
            self.assertEqual(calls[1], ("target/release/creature_lab", "perf"))
        with patch("sys.argv", ["eval", "perf", "--creatures", "--workload", "flight"]), \
             patch("sys.stderr"), patch("evaluate.acquire", side_effect=AssertionError):
            with self.assertRaises(SystemExit):
                main()

    def test_wildlife_perf_is_one_optimized_earth_comparison(self):
        from evaluate import main
        with patch("sys.argv", ["eval", "perf", "--wildlife"]), patch.dict(os.environ), \
             patch("evaluate.acquire"), patch("evaluate.run") as run:
            main()
            run.assert_called_once()
            self.assertTrue(run.call_args.kwargs["earth"])
            for arg in ("--release", "--ignored", "--show-output", "frontier-renderer",
                        "creature_trial::cost::earth_wildlife_cost"):
                self.assertIn(arg, run.call_args.args)
        for args in (["--creatures"], ["--workload", "flight"]):
            with patch("sys.argv", ["eval", "perf", "--wildlife", *args]), \
                 patch("sys.stderr"), patch("evaluate.acquire", side_effect=AssertionError):
                with self.assertRaises(SystemExit):
                    main()

    def test_live_companions_use_a_fixed_game_build(self):
        from evaluate import main
        for name, film in (("conure", False), ("fox", False), ("burrow", True),
                           ("trout", True), ("kingfisher", True), ("beetle", True),
                           ("school", True), ("flock", True), ("herd", True), ("hunt", True), ("nature", True)):
            args = ["eval", "visual", "--creature", name, "--in-game"]
            if film:
                args.append("--film")
            with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)), \
                 patch("sys.argv", args), \
                 patch.dict(os.environ, FRONTIER_FOX="3", FRONTIER_CONURE="1"), \
                 patch("evaluate.acquire"), patch("evaluate.build") as build, \
                 patch("evaluate.creature_scene") as scene:
                main()
                self.assertNotIn("FRONTIER_FOX", os.environ)
                self.assertNotIn("FRONTIER_CONURE", os.environ)
                build.assert_called_once_with()
                scene.assert_called_once_with(name, film)

    def test_earth_expedition_keeps_seed_and_uses_the_play_build(self):
        from evaluate import main
        with patch("evaluate.acquire"), patch.dict(os.environ), patch("sys.argv", ["eval", "visual", "--creature", "expedition", "--in-game", "--seed", "181"]), \
                patch("evaluate.build") as build, patch("evaluate.creature_scene") as scene:
            main()
            build.assert_called_once()
            scene.assert_called_once_with("expedition", False, model=None, expedition_seed=181)

    def test_earth_species_bounded_population_and_film_flags(self):
        from evaluate import main
        with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)), \
             patch.dict(os.environ), patch("evaluate.acquire"), patch("evaluate.build") as build, \
             patch("evaluate.creature_scene") as scene, patch("sys.stderr"):
            model = Path(tmp) / "new species.json"
            args = ["eval", "visual", "--species", str(model)]
            game = ["--creature", "expedition", "--in-game"]
            source = b'{"name":"Azure","controller":"fly","wildlife":{"habitat":"air"}}'
            model.write_bytes(source)
            for flags in ([], game[:-1], ["--in-game"], ["--creature", "koi", "--in-game"],
                          [*game, "--model", str(model)], [*game, "--play"]):
                with patch("sys.argv", args + flags), self.assertRaises(SystemExit):
                    main()
            for bad in (b"{", b"x" * 16385, b'{"name":"Drake"}', b'{"name":"Drake","wildlife":[]}'):
                model.write_bytes(bad)
                with patch("sys.argv", args + game), self.assertRaises(SystemExit):
                    main()
            build.assert_not_called()
            model.write_bytes(source)
            with patch("sys.argv", args + game + ["--film", "--seed", "0"]):
                main()
            scene.assert_called_once_with("expedition", True, model=("fly", "Azure", source), expedition_seed=0)

    def test_earth_population_uses_snapshot_and_counts_actual_custom_animals(self):
        from evaluate import main
        # A stock group with the same display name must not count towards the custom population.
        def capture(command, env, **kwargs):
            self.assertEqual(command[:4], ["tools/play_earth.sh", "expedition", "--fresh", "--species"])
            self.assertEqual(Path(command[4]).read_bytes(), source)
            self.assertEqual(command[5:7], ["--seed", "181"])
            self.assertEqual(env["FRONTIER_HIGHLANDS_SAVE"], "off")
            image = Path(command[command.index("--capture-on-exit") + 1])
            image.touch()
            image.with_suffix(".capture.json").write_text(json.dumps({"camera_submerged": controller == "swim"}))
            report = Path(command[command.index("--report") + 1])
            report.write_text(json.dumps({
                "fixed_replay": True, "seed": 181, "benchmark_requested_frames": 32,
                "native_volume": {"display_sampling": sampling, "integrated_meadow": meadow,
                                  "worktree_shader": worktree, "reconstruction": {"interleaved_frames": 31}},
                "wildlife": {"territories": [{}, {}], "families": [
                    {"custom": custom, "actors": 2}, {"custom": False, "actors": 1}]},
                key + "_models": [name] * count,
                key + "_positions": [[x, 0, 1] for x in range(count)],
                key + "_parts": 12, key + "_ticks": 256,
            }))

        with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)), \
             patch.dict(os.environ), patch("evaluate.acquire"), patch("builtins.print") as log, \
             patch("evaluate.subprocess.run", side_effect=capture):
            model = Path(tmp) / "wildlife.json"
            sampling, meadow, worktree = "adaptive", True, False
            args = ["eval", "visual", "--creature", "expedition", "--species", str(model), "--in-game", "--seed", "181"]
            with patch("sys.argv", args), patch("evaluate.build", side_effect=lambda: model.write_text("changed")):
                for controller, habitat, key, name in (("walk", "land", "custom", "Emerald"),
                                                        ("fly", "air", "conure", "Conure"),
                                                        ("swim", "water", "koi", "Koi")):
                    count = 2 if controller == "walk" else 3
                    source = json.dumps({"name": name, "controller": controller,
                                         "wildlife": {"habitat": habitat, "group": 2}}).encode()
                    custom = True
                    model.write_bytes(source)
                    main()
                    log.assert_any_call(f"Custom wildlife {name} · active actors 2 · groups 1", flush=True)
                    self.assertTrue((Path(tmp) / "species-earth-181" / "expedition.png").is_file())
                    custom = False
                    model.write_bytes(source)
                    with self.assertRaisesRegex(ValueError, "No active"):
                        main()
                custom = True
                for sampling, meadow, worktree, message in [
                    ("native", True, False, "sampler"), ("adaptive", False, False, "Meadow"),
                    ("adaptive", True, True, "embedded shaders")
                ]:
                    model.write_bytes(source)
                    with self.assertRaisesRegex(ValueError, message):
                        main()

    def test_creature_model_is_bounded_and_shared_with_live_controller(self):
        from evaluate import main
        with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)), \
             patch.dict(os.environ), patch("evaluate.acquire"), patch("builtins.print"), \
             patch("evaluate.run") as run:
            model = Path(tmp) / "user model.json"
            model.write_text('{"name":"Beetle"}')
            args = ["eval", "visual", "--model", str(model), "--play"]
            with patch("sys.argv", args):
                main()
                self.assertEqual(os.environ["CREATURE_MODEL_JSON"], model.read_text())
                self.assertEqual(run.call_args_list[-1].args[-2:], ("custom", "play"))
            for invalid in (b"x"*16385, b"\0", b"\xff"):
                model.write_bytes(invalid)
                run.reset_mock()
                with patch("sys.argv", args), patch("sys.stderr"), self.assertRaises(SystemExit):
                    main()
                run.assert_not_called()

    def test_custom_earth_models_choose_habitat_from_the_actual_snapshot(self):
        from evaluate import main
        with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)), \
             patch.dict(os.environ), patch("evaluate.acquire"), patch("evaluate.build") as build, \
             patch("evaluate.creature_scene") as scene, patch("sys.stderr"):
            model = Path(tmp) / "edited animal.json"
            args = ["eval", "visual", "--model", str(model), "--in-game", "--film"]
            for controller in ("walk", "swim", "fly"):
                content = {"name": "My pet"}
                if controller != "walk":
                    content["controller"] = controller
                source = json.dumps(content).encode()
                model.write_bytes(source)
                with patch("sys.argv", args):
                    main()
                scene.assert_called_with("custom", True, (controller, "My pet", source))
            build.reset_mock()
            for bad in (b"[]", b"{}", b'{"name":"Fish","controller":"rocket"}', b"{"):
                model.write_bytes(bad)
                with patch("sys.argv", args), self.assertRaises(SystemExit):
                    main()
            build.assert_not_called()

    def test_creature_motion_and_lineup_use_separate_outputs(self):
        from evaluate import main
        for mode in ("herd", "recovery", "film", "play"):
            with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)), \
                 patch("sys.argv", ["eval", "visual", "--creature", "humanoid", "--"+mode]), \
                 patch.dict(os.environ), patch("evaluate.acquire"), patch("builtins.print"), \
                 patch("evaluate.shutil.disk_usage", return_value=SimpleNamespace(free=1024**3)), \
                 patch("evaluate.run") as run:
                main()
                calls = [c.args for c in run.call_args_list]
                folder = Path(tmp) / "humanoid-68"
                self.assertEqual(calls[1], ("target/release/creature_lab", folder, "68", "humanoid",
                                            *(("herd",) if mode == "herd" else ())))
                self.assertEqual(calls[2], ("node", "creatures/record.mjs", folder, "humanoid", mode))

    def test_turntable_shares_one_seed_and_one_encoder(self):
        from evaluate import main
        with tempfile.TemporaryDirectory() as tmp, patch("evaluate.OUT", Path(tmp)), \
             patch("sys.argv", ["eval", "visual", "--turntable", "--seed", "0"]), \
             patch.dict(os.environ), patch("evaluate.acquire"), patch("builtins.print"), \
             patch("evaluate.shutil.disk_usage", return_value=SimpleNamespace(free=1024**3)), \
             patch("evaluate.run") as run:
            main()
            calls = [c.args for c in run.call_args_list]
            names = ("fox", "deer", "meerkat", "spider")
            self.assertEqual(calls[1:-1], [
                ("target/release/creature_lab", Path(tmp) / f"{name}-0", "0", name)
                for name in names
            ])
            self.assertEqual(calls[-1], ("node", "creatures/record.mjs", Path(tmp), "0", "turntable", *names))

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
                    self.assertEqual(filters, ("highlands_clearance_", "desktop_runway_surface",
                                               "earth_flight_checkpoint_", "flight_and_motion_are_one_record",
                                               "--show-output"))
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


class MetricsOnlyReplay(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name).resolve()
        # Keep the reference under OUT, like an ordinary visual capture.
        self.ref = self.out / "replay-keep"
        self.row = dict(slot=0, seed=12, eye=[0, 0, 0], direction=[0, 0, 1],
                        far=6000, fov=60, file="0.png", status="ok")
        self.capture(self.ref, self.row, 10)
        inventory = dict(key="original", files={p.name: digest(p) for p in self.ref.iterdir()})
        (self.ref / "complete.json").write_text(json.dumps(inventory))
        self.args = SimpleNamespace(replay=self.ref / "frames.jsonl", far=None, horizon=False,
                                    shaders=False, metrics_only=True, fresh=False)

    def capture(self, folder, row, value):
        from PIL import Image
        folder.mkdir()
        Image.new("RGB", (3, 3), (value, 0, 0)).save(folder / row["file"])
        (folder / "run.json").write_text(json.dumps(dict(far=6000, marker=value)))
        (folder / "frames.jsonl").write_text(json.dumps(row))

    def replay(self, *, keys=None, **changes):
        from evaluate import visual

        def simulate_flyover(python, script, folder, *options):
            self.assertEqual(script, "tools/flyover.py")
            self.capture(folder, dict(self.row, **changes), 13)

        before = {p.name: p.read_bytes() for p in self.ref.iterdir()}
        with patch("evaluate.OUT", self.out), patch("evaluate.visual_key", return_value="trial", side_effect=keys), \
             patch("evaluate.run", side_effect=simulate_flyover) as launch, patch("builtins.print"):
            try:
                visual(self.args)
            finally:
                self.assertEqual(before, {p.name: p.read_bytes() for p in self.ref.iterdir()})
                if self.args.metrics_only and launch.called:
                    self.assertFalse(launch.call_args.args[2].parent.exists())

    def test_rejects_misuse_before_lock_or_build(self):
        from evaluate import main
        replay = ["--replay", str(self.args.replay)]
        for flags in ([], ["--replay", "renderer/tests/earth_meadow/frames.jsonl"],
                      ["--replay", str(self.ref / "run.json")], [*replay, "--desktop"],
                      [*replay, "--desktop-package", "frontier"], [*replay, "--unified"]):
            with self.subTest(flags=flags), patch("sys.argv", ["eval", "visual", "--metrics-only", *flags]), \
                 patch("sys.stderr"), patch("evaluate.acquire", side_effect=AssertionError):
                with self.assertRaises(SystemExit) as error:
                    main()
                self.assertEqual(error.exception.code, 2)

    def test_regular_replay_still_keeps_a_reusable_gallery(self):
        self.args.metrics_only = False
        self.replay()
        gallery, = self.out.glob("visual-*/gallery")
        self.assertTrue(reusable(gallery, "trial"))
        self.assertTrue((gallery / "0.png").is_file())
        self.assertTrue((gallery / "compare.html").is_file())
        self.args.metrics_only = True
        self.replay()
        report, = self.out.glob("metrics-*")
        self.assertEqual((gallery / "comparison.json").read_bytes(), (report / "comparison.json").read_bytes())
        self.assertTrue(reusable(gallery, "trial"))

    def test_keeps_only_measurements_and_provenance(self):
        self.replay()
        report, = self.out.glob("metrics-*")
        self.assertEqual({p.name for p in report.iterdir()},
                         {"comparison.json", "source.json", "frames.jsonl", "run.json"})
        self.assertEqual(json.loads((report / "source.json").read_text()),
                         dict(key="trial", reference=str(self.ref)))
        self.assertEqual(json.loads((report / "run.json").read_text())["marker"], 13)
        self.assertEqual(json.loads((report / "frames.jsonl").read_text()), self.row)
        self.assertEqual(json.loads((report / "comparison.json").read_text())["0"]["changed_pixels"], 9)

    def test_metrics_only_can_borrow_scratch_space(self):
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, {"EVAL_REPLAY_TMPDIR": temp}):
            with patch.object(self, "capture", wraps=self.capture) as capture:
                self.replay()
            self.assertEqual(capture.call_args.args[0].parent.parent, Path(temp))
            self.assertEqual(list(Path(temp).iterdir()), [])
        report, = self.out.glob("metrics-*")
        self.assertTrue((report / "comparison.json").is_file())

    def test_incomplete_or_moved_replay_leaves_no_report(self):
        with self.assertRaisesRegex(SystemExit, "Incomplete metrics replay"):
            self.replay(status="rejected")
        with self.assertRaisesRegex(ValueError, "Unmatched camera"):
            self.replay(roll=2)
        with self.assertRaisesRegex(SystemExit, "Worktree changed"):
            self.replay(keys=["trial", "changed"])
        self.assertEqual(list(self.out.iterdir()), [self.ref])

    def test_requires_verified_reference_at_matching_range(self):
        self.args.far = 10000
        with self.assertRaisesRegex(SystemExit, "verified"):
            self.replay()
        self.args.far = None
        (self.ref / "complete.json").unlink()
        with self.assertRaisesRegex(SystemExit, "verified"):
            self.replay()
        self.assertEqual(list(self.out.iterdir()), [self.ref])
