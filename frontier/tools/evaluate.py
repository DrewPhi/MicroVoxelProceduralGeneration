"""Run serial checks from frontier/. Keep timing separate from image capture."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from eval_lock import acquire

BIN = Path("target/release/frontier")
TRACE = Path("renderer/src/bin/volume_fbm/trace.wgsl")
SHADERS = (TRACE, Path("renderer/src/interleaved.wgsl"), Path("renderer/src/horizon.wgsl"),
           Path("renderer/src/nearby.wgsl"), Path("renderer/src/highlands_weather.wgsl"),
           Path("renderer/src/bin/volume_fbm/static_weather.wgsl"))
SAMPLING = ("native", "temporal1", "temporal2", "temporal3")
OUT = Path("output/engine/eval")
AREAS = ("earth", "flora", "water", "destruction", "aircraft", "renderer",
         "physics", "runtime", "tools", "reference", "launcher", "parity")
# Explicit smoke fixtures. Broad prefixes like "highlands" pull the entire
# plant atlas and six-tree destruction into every shader iteration.
RENDERER = {
    "aircraft": ["sr71_high_altitude_acceleration", "da62_asymmetric_thrust",
                 "scout_takes_off_from_the_runway", "highlands_clearance_",
                 "new_wingtip_obstacle_blocks_flight"],
    "water": ["actual_contact_reaches_water", "thin_sheet_survives",
              "grouping_native_steps", "highlands_contacts_use_published_wake",
              "cardinal_parcel_sweeps_match"],
    "destruction": ["highlands_edits_preserve", "edit_light_tests::", "highlands_save_identity",
                    "falling_body::fracture", "mining::worker", "mining::bomb::", "isolated_native_cell_changes_owner"],
    "renderer": ["desktop_launcher_options", "wgsl_is_valid", "local_camera_is_stable", "highlands_edits_preserve",
                 "edit_light_tests::", "highlands_incremental_edits_match_fresh_traversal", "highlands_camera_",
                 "window_tests::"],
}
HABITAT = {
    "destruction": ["edited_crowns_"],
    "aircraft": ["highlands_clearance_"],
    "flora": ["displaced_stands_have_unique_owners", "highlands_local_climate",
              "shoot_band_", "packed_stand_",
              "soil_cache_handles", "soil_margin_is_continuous",
              "atlas_rows_match_independent_native_rays", "empty_cubes_match_independent_summed_volumes"],
}
WORLD = {
    "earth": ["inland_incision_follows_the_bed"],
    "water": ["graph_and_external_ledger_conserve", "surveyed_spring_has_a_connected_channel"],
    "flora": ["coherent_meadow_and_colonies", "record_seed_drives_growth",
              "tree_clearance_crosses_negative_tile_borders"],
    "destruction": ["excavated_native_ceiling", "bridge_last_abutment", "foliage_does_not_brace",
                    "atlas_support::"],
}


def changed():
    # Include staged, unstaged and new files. Only consider the Frontier workspace.
    paths = set()
    for args in (["diff", "--relative", "--name-only", "-z", "HEAD"],
                 ["ls-files", "-z", "--others", "--exclude-standard"]):
        paths.update(subprocess.check_output(["git", *args, "--", "."]).decode().split("\0"))
    return paths - {""}


def select(paths):
    if not paths:
        return {"earth"}
    areas = set()
    for name in paths:
        if name.endswith((".md", ".pdf")):
            continue
        part = name.split("/")[0]
        if name.startswith("tools/src/bin/"):
            areas.add("bin:" + Path(name).stem if Path(name).is_file() else "launcher")
        elif name.startswith("tools/src/"):
            areas.add("launcher")
        elif name.startswith("tools/tests/"):
            areas.add("parity")
        elif name.endswith(("Cargo.lock", "Cargo.toml", "rust-toolchain.toml")):
            areas.update(AREAS)
        elif part in ("physics", "runtime", "tools", "reference") or name == "eval":
            areas.add("tools" if name == "eval" else part)
        elif part == "habitat":
            areas.add("flora")
            if name == "habitat/src/gameplay.rs":
                areas.update(("aircraft", "destruction"))
            if name == "habitat/src/lib.rs":
                areas.add("renderer")
        elif part in ("world", "renderer"):
            areas.add("earth" if part == "world" else "renderer")
            for area, keywords in {
                "water": ("water", "wave", "fluid", "ocean", "hydro", "drainage"),
                "flora": ("plant", "flora", "tree", "vegetation", "shoots", "habitat"),
                "aircraft": ("aircraft", "runway", "flight"),
                "destruction": ("destr", "falling", "fracture", "mining", "support", "stone", "edit"),
            }.items():
                if any(word in name for word in keywords):
                    areas.add(area)
        else:
            areas.update(("tools", "earth"))
    return areas


def run(*command, earth=False):
    print("+", *command, flush=True)
    start = time.monotonic()
    # Cargo reprints every cached compiler warning on each no-op build.
    # Keep full diagnostics on failure without flooding the iteration log.
    if command[0] == "cargo":
        env = dict(os.environ, FRONTIER_EARTH="1") if earth else None
        proc = subprocess.run(command, stderr=subprocess.PIPE, pass_fds=(9,), env=env)
        if proc.returncode:
            sys.stderr.buffer.write(proc.stderr)
            proc.check_returncode()
        warnings = proc.stderr.count(b"warning:")
        if warnings:
            print(f"  {warnings} compiler warnings. Run the above command directly for details.")
    else:
        subprocess.run(command, check=True, pass_fds=(9,))
    print(f"  {time.monotonic()-start:.2f}s", flush=True)


def build(shaders=False):
    features = ["--features", "frontier-renderer/worktree-shaders"] if shaders else []
    run("cargo", "build", "--release", "--locked", "-q", "-p", "frontier-tools", "--bin", "frontier",
        *features)


def python_tests():
    run(sys.executable, "-m", "unittest", "discover", "-s", "tools", "-p", "test_*.py")


def quick(areas):
    print("Checks", ", ".join(sorted(areas)) or "documentation only")
    if "tools" in areas:
        python_tests()
    if "launcher" in areas:
        build()
    if "parity" in areas:
        run("cargo", "test", "--release", "--locked", "-p", "frontier-tools", "--test", "native_parity")
    for area in sorted(areas):
        if area.startswith("bin:"):
            run("cargo", "check", "--locked", "-p", "frontier-tools", "--bin", area[4:])
    cargo = ["cargo", "test", "--locked", "--release", "-q"]
    if areas.intersection(("earth", "water")):
        run(*cargo, "-p", "frontier-world", "--test", "earth_ranges")
    for area in ("physics", "runtime", "reference"):
        if area in areas:
            run(*cargo, "-p", "frontier-" + area, "--lib")
    for crate, groups in [("world", WORLD), ("habitat", HABITAT), ("renderer", RENDERER)]:
        filters = sorted({f for a in areas for f in groups.get(a, [])})
        if filters:
            config = ["--config", "profile.release.package.frontier-renderer.opt-level=0"] if crate == "renderer" else []
            run(*cargo, *config, "-p", "frontier-" + crate, "--lib", "--", *filters)
    # The generator is fixed at process startup. Exercise the Earth-only
    # seam and climate fixtures separately from the classic smoke tests.
    if areas.intersection(("flora", "aircraft")):
        filters = []
        if "flora" in areas:
            filters.extend(["earth_stem_crosses_666m", "earth_shoot_",
                            "empty_cubes_match_independent_summed_volumes",
                            "soil_margin_is_continuous",
                            "highlands_local_climate", "coppice_keeps_every_branch_connected_to_wood",
                            "earth_beach_grass_has_one_supported_owner", "earth_outcrop_loses_every_exposed"])
        if "aircraft" in areas:
            filters.append("highlands_clearance_")
        run(*cargo, "-p", "frontier-habitat", "--lib", "--", "--include-ignored", *filters, earth=True)
    if "destruction" in areas:
        run(*cargo, "--config", "profile.release.package.frontier-renderer.opt-level=0",
            "-p", "frontier-renderer", "--lib", "--", "--ignored",
            "mining::bomb::tests::earth_throw_", earth=True)
    # The plant provider and the vehicle, debris and contact fixtures
    # exercise the same clearance contract in separate packages.
    if "aircraft" in areas:
        run(*cargo, "--config", "profile.release.package.frontier-renderer.opt-level=0",
            "-p", "frontier-renderer", "--lib", "--", "--include-ignored", "highlands_clearance_", "desktop_runway_surface", "--show-output", earth=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def desktop_menu(folder, package):
    """Capture only the new launcher's X11 window, identified by PID and title."""
    import re
    from PIL import Image
    with subprocess.Popen([package] if package else [BIN, "--launcher"], pass_fds=(9,)) as menu:
        try:
            for _ in range(150):
                time.sleep(0.2)
                if menu.poll() is not None:
                    raise RuntimeError(f"Launcher exited early ({menu.returncode})")
                tree = subprocess.check_output(["xwininfo", "-root", "-tree"], text=True, errors="replace")
                for xid in re.findall(r'(0x[0-9a-f]+) "MicroVoxel [|] Earth"', tree):
                    pid = subprocess.run(["xprop", "-id", xid, "_NET_WM_PID"], capture_output=True, text=True)
                    if not pid.stdout.strip().endswith("= " + str(menu.pid)):
                        continue
                    dest = folder / "menu.png"
                    subprocess.run(["import", "-window", xid, str(dest)], check=True)
                    with Image.open(dest) as im:
                        if len(im.convert("RGB").getcolors(128) or []) == 0:
                            return
            raise RuntimeError("No rendered launcher window")
        finally:
            if menu.poll() is None:
                menu.terminate()


def machine_info():
    # The CPU shares memory and power with an integrated GPU. Preserve
    # processor and kernel information alongside the measured adapter.
    host = os.uname()
    info = dict(system=host.sysname, kernel=host.release, architecture=host.machine)
    try:
        for row in Path("/proc/cpuinfo").read_text(errors="replace").splitlines():
            field, _, value = row.partition(":")
            if field.strip() == "model name" and value.strip():
                info["cpu"] = value.strip()
                break
    except OSError:
        pass
    return info


def visual_key(options, sources=()):
    files = [BIN, Path("tools/play_highlands.sh"), Path("tools/flyover.py"),
             Path("tools/survey_review.py"), *sources]
    identity = [os.uname().nodename, os.uname().release, options, [digest(p) for p in files]]
    identity.append({k: v for k, v in sorted(os.environ.items())
                     if k.startswith(("WGPU_", "VK_", "MESA_", "DRI_", "CUDA_"))})
    for pattern in ("/sys/class/drm/renderD*/device/vendor",
                    "/sys/class/drm/renderD*/device/device", "/usr/share/vulkan/icd.d/*.json"):
        for path in sorted(Path("/").glob(pattern.lstrip("/"))):
            identity.append((str(path), digest(path)))
    return hashlib.sha256(json.dumps(identity).encode()).hexdigest()


def reusable(folder, key):
    try:
        record = json.loads((folder / "complete.json").read_text())
        return record["key"] == key and bool(record["files"]) and all(
            Path(name).name == name and digest(folder / name) == sha
            for name, sha in record["files"].items())
    except (OSError, ValueError, KeyError):
        return False


def survey_options(args):
    if args.replay:
        path = args.replay.resolve()
        # The survey inherits the source's dimensions, world and fixed eyes.
        # Similar successive views are expected during a camera replay.
        options = ["--replay", str(path), "--keep-similar", "--close"]
        sources = (path, path.with_name("run.json"))
    else:
        options = ["--earth", "--seed", str(args.seed if args.seed is not None else 68),
                   "--count", str(args.count or 12), "--per-seed", "3"]
        sources = ()
        if args.width:
            options.extend(["--width", str(args.width)])
    if args.far:
        options.extend(["--far", str(args.far)])
    for field in ("cloud_coverage", "overcast", "weather", "weather_phase", "weather_age"):
        value = getattr(args, field, None)
        if value is not None:
            options.extend(["--" + field.replace("_", "-"), str(value)])
    if getattr(args, "sampling", "native") != "native":
        options.extend(["--sampling", args.sampling])
    if getattr(args, "hits", False):
        options.append("--hits")
    if getattr(args, "horizon", False):
        options.append("--horizon")
    return options, sources


def visual(args):
    options, sources = survey_options(args)
    # A replay manifest can be a list of poses with no reference images.
    # Pair identical ranges by default. An extended native hit capture
    # also supports a labelled 6 km horizon comparison on the same rays.
    reference = None
    horizon_pair = False
    if args.replay:
        parent = args.replay.resolve().parent
        inventory = parent / "complete.json"
        settings = json.loads((parent / "run.json").read_text())
        far = settings.get("far", 6000)
        horizon_pair = (args.horizon and args.far == 6000 and far > 6000
                        and settings.get("native_hit_audit", False)
                        and any(parent.glob("*.ranges.npz")))
        if inventory.is_file() and (args.far is None or args.far == far or horizon_pair):
            record = json.loads(inventory.read_text())
            if not reusable(parent, record["key"]):
                sys.exit("Reference gallery has changed since capture")
            reference = parent
            sources = (*sources, inventory)
    if args.shaders:
        sources = (*sources, *SHADERS)
    key = visual_key(options, sources)
    if not args.fresh:
        for folder in sorted(OUT.glob("visual-*/gallery"), key=lambda p: p.stat().st_mtime, reverse=True):
            if reusable(folder, key):
                print("Reusing", folder / "index.html")
                return
    folder = Path(tempfile.mkdtemp(prefix="visual-", dir=OUT)) / "gallery"
    run(sys.executable, "tools/flyover.py", folder, *options)
    if reference:
        # flyover writes the contact sheet. Only write comparison files
        # in the new gallery, so the saved reference remains reusable.
        from survey_review import frames, pair
        pair(reference, frames(reference), folder, horizon_pair=horizon_pair)
    if args.shaders and visual_key(options, sources) != key:
        sys.exit("Worktree changed while capturing the gallery")
    files = {p.name: digest(p) for p in folder.iterdir() if p.is_file()}
    (folder / "complete.json").write_text(json.dumps(dict(key=key, files=files)))


def flight_settings(report, width=1280, route="Fly"):
    rep = report["representation"]
    if (report["renderer_backend"] != "volumetric-highlands" or rep["levels"] != 1
            or rep["finest_spacing_m"] != 0.0625 or rep["triangles"] != 0
            or report["visual"]["render_scale"] != 1 or report["voxel_filter"]
            or report["native_shading_filter"] or report["vsync"]
            or report["route_clock"] != "frame" or report["route"] != route
            or report["warmup"]["frames"] != 30
            or report["output"] != {"width": width, "height": width * 9 // 16}):
        raise ValueError("Flight did not use the requested native benchmark settings")
    return {key: report[key] for key in ("seed", "camera_start", "projection", "adapter",
            "route_step_seconds", "route_speed_mps", "msaa_samples")}


def timings(report, frames):
    stats = report["frames"]
    values = [stats[name + "_ms"] for name in ("p50", "p95", "p99")]
    if (report["benchmark_failed"] or report["benchmark_interrupted"]
            or report["benchmark_requested_frames"] != frames
            or stats["sample_count"] < frames - 31 or report["projection"]["far_m"] != 6000
            or not all(isinstance(v, (int, float)) and math.isfinite(v) and v > 0 for v in values)):
        raise ValueError("Invalid or incomplete flight report")
    return values


def check_sampling(report, expected):
    native = report.get("native_volume", {})
    if native.get("display_sampling", "native") != expected:
        raise ValueError("Requested display sampler did not run")
    counter = "full_resolution_frames" if expected == "temporal1" else "interleaved_frames"
    if expected != "native" and native.get("reconstruction", {}).get(counter, 0) < 1:
        raise ValueError("No moving frames used reconstruction")


def publication_windows(native, length, samples):
    """Relate publication to intervals without claiming GPU causality.

    The frame interval is recorded at the beginning of a frame. Look
    at the next three intervals after a publication, allowing for queuing.
    Avoid pairing a truncated or multi-sample trace with encode indices.
    """
    changes = (native.get("local_publication") or {}).get("recent")
    if not changes or native.get("encoded_frames") != length:
        return None
    first = length - len(samples)
    affected = set()
    windows = []
    for change in changes:
        index = change["encode_index"]
        if not first <= index + 1 < length:
            continue
        span = range(index + 1 - first, min(index + 4, length) - first)
        affected.update(span)
        windows.append(dict(encode_index=index, following_ms=[samples[j] for j in span]))
    if not windows:
        return None
    return dict(windows=windows, intervals=len(affected),
                max_following_ms=max(samples[i] for i in affected),
                max_other_ms=max((t for i, t in enumerate(samples) if i not in affected),
                                  default=None))


def diagnostics(report):
    """Use the same measured tail as the reported frame intervals.

    Stage timestamps are asynchronous samples. Their medians don't add
    up to a measured frame and their maxima needn't be simultaneous.
    """
    native = report.get("native_volume") or {}
    data = {k: native[k] for k in ("variant", "source_version", "active_buffer_bytes",
                                    "condensate_texture_bytes", "nearby", "reconstruction",
                                    "local_publication") if k in native}
    if "render_appearance_version" in report:
        data["render_appearance_version"] = report["render_appearance_version"]
    stats = report["frames"]
    rows = report.get("frame_observations", {}).get("frames", [])
    count = stats["sample_count"]
    if 0 < count <= len(rows) and count == stats.get("accepted_frames"):
        samples = [row["frame_ms"] for row in rows[-count:]]
        if all(math.isfinite(t) and t >= 0 for t in samples):
            data["max_frame_ms"] = max(samples)
            data["measured_intervals"] = len(samples)
            data["frames_over_16ms"] = sum(t > 1000 / 60 for t in samples)
            data["frames_over_33ms"] = sum(t > 1000 / 30 for t in samples)
            shifts = publication_windows(native, len(rows), samples)
            if shifts:
                data["publication_intervals"] = shifts
    stages = (report.get("native_visibility_gpu") or {}).get("stages", [])
    data["gpu"] = {
        stage: report[f"native_{stage}_gpu"] for stage in stages
        if (report.get(f"native_{stage}_gpu") or {}).get("samples", 0)
    }
    return data


def perf(mode, baseline, tolerance, width=1280, shaders=False, sampling="native", workload="flight",
         horizon=False):
    folder = Path(tempfile.mkdtemp(prefix="perf-", dir=OUT))
    out = folder / "flights"
    print("Results", out)
    frames = {"quick": 120, "short": 240, "long": 3031}[mode]
    routes = ["inlet", "trough", "basalt"] if mode == "long" else ["needles", "valley", "crest"]
    if workload == "motion":
        routes = ["glade", "canopy", "crossing"]
    elif workload == "terrain":
        routes = ["flowers", "woodland", "cliffs"]
    elif workload == "stream":
        frames = 360
        routes = ["sound", "saddle", "dash"]
    meta = dict(mode=mode, width=width, height=width * 9 // 16, candidate=digest(BIN), machine=machine_info(),
                worktree_shaders={str(p): digest(p) for p in SHADERS} if shaders else None,
                sampling=sampling, baseline_sampling="native" if baseline else None, workload=workload,
                display_horizon=horizon,
                baseline=digest(baseline) if baseline else None,
                max_p95_increase_percent=tolerance, routes={})
    if sampling != "native":
        print(f"Experimental {sampling} display reconstruction. Baselines always use native rays.")
    run("tools/verify_ranges.sh", baseline or "-", BIN, out, mode, str(width), sampling, workload,
        str(int(horizon)))
    if shaders and any(digest(p) != meta["worktree_shaders"][str(p)] for p in SHADERS):
        sys.exit("Worktree shader changed during flight")
    failures = []
    for route in routes:
        result = meta["routes"][route] = {}
        for label in (["after", "before"] if baseline else ["after"]):
            report = json.loads((out / f"{route}-{label}.json").read_text())
            check_sampling(report, sampling if label == "after" else "native")
            if report.get("native_volume", {}).get("worktree_shader", False) != (shaders and label == "after"):
                sys.exit("A baseline must be a self-contained build with embedded shaders")
            beyond = report.get("native_volume", {}).get("display_horizon", {})
            if beyond.get("active", False) != (horizon and label == "after"):
                raise ValueError("Unexpected display horizon mode")
            kind = {"glade": "WalkTurnReturn", "canopy": "BankReturn",
                    "saddle": "BankReturn"}.get(route, "Fly")
            settings = flight_settings(report, width, kind)
            if workload == "stream":
                expected = {"sound": 240, "saddle": 220, "dash": 425}
                if (settings["route_speed_mps"] != expected[route]
                        or not math.isclose(settings["route_step_seconds"], 1 / 30, rel_tol=1e-6)):
                    raise ValueError(f"Unexpected speed or step on {route}")
            if settings != result.setdefault("settings", settings):
                raise ValueError(f"Unmatched camera, route or GPU for {route}")
            result[label] = timings(report, frames)
            result[label + "_details"] = diagnostics(report)
        print(route, "p50/p95/p99 ms", *(round(t, 2) for t in result["after"]))
        details = result["after_details"]
        stages = [f"{stage} {sample['p50_ms']:.2f}" for stage, sample in details["gpu"].items()
                  if sample.get("p50_ms") is not None]
        if stages:
            print("  GPU medians in ms", "  ".join(stages))
        if "max_frame_ms" in details:
            print(f"  worst {details['max_frame_ms']:.2f} ms, "
                  f"{details['frames_over_33ms']} intervals over 1/30 s, "
                  f"{details['frames_over_16ms']} over 1/60 s of {details['measured_intervals']}")
        windows = details.get("publication_intervals")
        if windows:
            print(f"  {len(windows['windows'])} measured shifts, "
                  f"worst of {windows['intervals']} following intervals "
                  f"{windows['max_following_ms']:.2f} ms")
        if workload == "stream" and (not windows or len(windows["windows"]) < 2):
            raise ValueError(f"Expected multiple measured terrain shifts on {route}")
        if baseline:
            earlier = result["before_details"].get("source_version")
            later = details.get("source_version")
            if earlier != later:
                print(f"  source versions {earlier or 'unreported'} to {later or 'unreported'}, workload may differ")
            increase = 100 * (result["after"][1] / result["before"][1] - 1)
            print(f"  p95 change {increase:+.1f}%")
            if increase > tolerance:
                failures.append(route)
    (folder / "summary.json").write_text(json.dumps(meta, indent=2))
    if failures:
        sys.exit("Investigate p95 regressions on " + ", ".join(failures))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    q = modes.add_parser("quick", help="select CPU checks by working changes or explicit area")
    q.add_argument("areas", nargs="*", metavar="AREA", help=", ".join(AREAS))
    v = modes.add_parser("visual", help="small Earth survey and contact sheet")
    v.add_argument("--desktop-package", type=Path, help="test a downloaded Linux executable without rebuilding")
    v.add_argument("--desktop", action="store_true", help="verify the packaged menu and Earth spawn modes")
    v.add_argument("--fresh", action="store_true")
    v.add_argument("--count", type=int, help="number of fresh cameras (default 12)")
    v.add_argument("--seed", type=int, help="survey seed (default 68)")
    v.add_argument("--width", type=int, choices=(320, 640, 960, 1280, 1920))
    v.add_argument("--far", type=int, help="Earth survey range in metres")
    v.add_argument("--cloud-coverage", type=float, help="cloud coverage from 0 to 1, inherited on replay")
    v.add_argument("--overcast", type=float, help="overcast from 0 to 1, inherited on replay")
    v.add_argument("--weather", choices=("off", "clear", "dynamic", "rain", "convective"),
                   help="freeze a local Earth solver publication, inherited on replay")
    v.add_argument("--weather-phase", type=float, help="interpolation between snapshots, 0 to 1")
    v.add_argument("--weather-age", type=int,
                   help="seconds of development before the first snapshot, in two-second steps (default 148)")
    v.add_argument("--replay", type=Path, help="repeat every accepted camera in a frames.jsonl")
    shader_help = "read the terrain shader from the checkout to avoid rebuilding Rust for WGSL edits"
    v.add_argument("--shaders", action="store_true", help=shader_help)
    v.add_argument("--hits", action="store_true", help="hash native first-hit records for every view")
    horizon_help = "experimental display horizon beyond the local 6 km Earth range"
    v.add_argument("--horizon", action="store_true", help=horizon_help)
    sampling_help = "experimental moving display sampling, default native (one ray per pixel)"
    v.add_argument("--sampling", choices=(*SAMPLING, "reference4", "reference16"), default="native",
                   help="native, temporal reconstruction or offline 2×2 / 4×4 spatial reference")
    for mode, help_text in [("perf", "three short Earth flights"),
                            ("regression", "engine CPU checks and paired-capable Earth flights"),
                            ("release", "engine checks, Highlands GPU qualification and long Earth flights")]:
        p = modes.add_parser(mode, help=help_text)
        if mode == "perf":
            p.add_argument("--workload", choices=("flight", "motion", "terrain", "stream"),
                           default="flight", help="standard flights, walking and banking, dense "
                           "terrain and cliffs, or sustained 12-second streaming flights")
            p.add_argument("--shaders", action="store_true", help=shader_help)
            p.add_argument("--sampling", choices=SAMPLING, default="native", help=sampling_help)
            p.add_argument("--horizon", action="store_true", help=horizon_help)
            p.add_argument("--width", type=int, choices=(1280, 1920), default=1280,
                           help="native flight output width (default 1280)")
        p.add_argument("--baseline", type=Path, help="saved game executable for paired flights")
        p.add_argument("--max-p95-increase", type=float, default=10, metavar="PERCENT")
    args = parser.parse_args()
    if args.mode == "quick" and set(args.areas) - set(AREAS):
        parser.error("Unknown area. Choose " + ", ".join(AREAS))
    if args.mode == "visual":
        if args.count is not None and args.count <= 0:
            parser.error("Expected a positive view count")
        if args.far is not None and not 6000 <= args.far <= 800000:
            parser.error("Survey range must be between 6000 and 800000 metres")
        if any(x is not None and not 0 <= x <= 1 for x in (args.cloud_coverage, args.overcast)):
            parser.error("Expected cloud coverage and overcast between 0 and 1")
        if args.weather_phase is not None and not 0 <= args.weather_phase <= 1:
            parser.error("Expected a weather phase between 0 and 1")
        if args.weather_age is not None and (args.weather_age < 0 or args.weather_age % 2):
            parser.error("Expected an even, nonnegative weather age in seconds")
        if args.replay:
            if any(x is not None for x in (args.count, args.seed, args.width)):
                parser.error("Replay inherits the count, seed and width")
            if not args.replay.is_file() or not args.replay.with_name("run.json").is_file():
                parser.error("Replay needs a frames.jsonl and its neighbouring run.json")
        if args.sampling != "native":
            if args.hits:
                parser.error("Native hit audits cannot use display reconstruction")
            manifest = json.loads(args.replay.with_name("run.json").read_text()) if args.replay else {}
            if not manifest.get("earth", True) or (args.far or manifest.get("far", 6000)) > 6000:
                parser.error("The selected sampling mode needs the local Earth renderer")
        if args.horizon and args.hits:
            parser.error("Use a separate local native pass for a hit audit")
    baseline = getattr(args, "baseline", None)
    if baseline and (not os.access(baseline, os.X_OK) or not baseline.is_file() or baseline.resolve() == BIN.resolve()):
        parser.error("Save the previous executable at a separate path first")
    tolerance = getattr(args, "max_p95_increase", 10)
    if not math.isfinite(tolerance) or tolerance < 0:
        parser.error("Expected a nonnegative finite tolerance")
    acquire()
    for k in list(os.environ):
        if k.startswith("FRONTIER_"):
            del os.environ[k]
    os.environ.update(RUST_TEST_THREADS="1", FRONTIER_PHYSICS_64="1",
                      CARGO_TARGET_DIR=str(Path("target").resolve()))
    if args.mode == "quick":
        quick(set(args.areas) or select(changed()))
        return
    OUT.mkdir(parents=True, exist_ok=True)
    if args.mode in ("regression", "release"):
        python_tests()
        run("tools/check_66.sh")
    shaders = getattr(args, "shaders", False)
    package = getattr(args, "desktop_package", None)
    if package:
        package = package.resolve(strict=True)
    else:
        build(shaders)
    if args.mode == "visual" and (args.desktop or package):
        folder = Path(tempfile.mkdtemp(prefix="desktop-", dir=OUT)).resolve()
        print("Desktop captures", folder)
        desktop_menu(folder, package)
        run(package or BIN, "--launcher-capture", folder)
        return
    if args.mode == "visual":
        visual(args)
        return
    if args.mode == "release":
        run("tools/verify_highlands.sh", "--built")
    perf({"perf": "quick", "regression": "short", "release": "long"}[args.mode],
         baseline, tolerance, getattr(args, "width", 1280), shaders, getattr(args, "sampling", "native"),
         getattr(args, "workload", "flight"), getattr(args, "horizon", False))


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as exc:
        sys.exit(exc.returncode)
