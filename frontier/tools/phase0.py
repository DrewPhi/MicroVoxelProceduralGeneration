#!/usr/bin/env python3
"""Reproduce and compare Frontier native images and separate frame-clock runs."""
import argparse
import hashlib
import json
import math
import os
import time
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
# December 1 camera poses. Keep coordinates independent of automatic spawn selection.
SCENES = {
    "walk": (14834147253706129668, (-7, 70.7525, -3040), (-6.0008766651153564, 70.79436326637864, -3040.000000043673), 60, "walk-stop-resume"),
    "woods": (271, (13249.8125, 147.95, -19715.25), (13250.183758497238, 147.92331580147146, -19714.32185393572), 60, "walk-turn-return"),
    "coast": (3173833221548272236, (2315.31, 910.44, 8199.53), (2315.9258445477485, 910.1334061646462, 8200.255765645505), 55, "fly"),
    "snow": (8123120624826028409, (-4084.69, 2225.75, -6904.47), (-4083.701002123356, 2225.6028460860252, -6904.454870814719), 55, "turn-return"),
    "falls": (19, (1848, 151.8, 3659), (1855, 147.5, 3655), 60, "static"),
    "spawn": (2583708734530443935, (-128, 140.1375, 256), (-128.70689928531647, 140.11327736899256, 255.2931006550789), 60, "static"),
}
FIELDS = ("width", "height", "eye", "target", "eye_relative_view_projection_columns",
          "seed", "terrain_recipe", "source_version", "appearance_version", "edit_revision",
          "native_voxel_m", "far", "near", "fov_y_degrees", "voxel_filter",
          "native_shading_filter", "samples", "render_scale", "water_time_s",
          "visual", "adapter", "native_hits", "color_encoding", "scene_color_format",
          "render_appearance_version", "light_tints", "camera_submerged", "beauty",
          "horizontal_scale_m", "amplitude_m", "octaves", "roughness")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def common(scene, height, pan=0, benchmark=False):
    seed, eye, target, fov, _ = SCENES[scene]
    if benchmark and scene == "walk":
        # The historic pose stops against a solid after 2.5 cm. Keep it for
        # still parity, but shift one metre sideways onto a clear 6 m lane.
        eye = (-7., 70.8125, -3039.)
        target = (-6.0008766651153564, 70.85436326637864, -3039.000000043673)
    if pan:
        dx, dy, dz = (b - a for a, b in zip(eye, target))
        angle = pan * 2 * math.tan(math.radians(fov / 2)) / height
        c, s = math.cos(angle), math.sin(angle)
        target = (eye[0] + c * dx + s * dz, eye[1] + dy, eye[2] + c * dz - s * dx)
    return ["--preset", "eroded", "--module-flora", "--seed", str(seed),
            "--eye", ",".join(map(str, eye)), "--target", ",".join(map(str, target)),
            "--fov-y", str(fov), "--width", str(height * 16 // 9), "--height", str(height),
            "--capture-far", "6000", "--msaa", "1", "--naadf", "off", "--weather", "off",
            "--render-scale", "1", "--native-shading-filter", "off", "--walk",
            "on" if SCENES[scene][-1].startswith("walk") else "off"]


def snapshot(prefix):
    meta = json.loads(prefix.with_suffix(".capture.json").read_text())
    require(meta["native_lattice"]["compute"] and meta["native_hits"] == "lattice_encode_hit_v1_le",
            "missing native terrain rays")
    require(meta["native_shading_filter"] is False and meta["native_voxel_m"] == 0.0625
            and meta["samples"] == meta["render_scale"] == 1 and meta["far"] == 6000,
            "unexpected reference quality")
    count = meta["width"] * meta["height"]
    files = {}
    for ext, stride in ((".hits.bin", 8), (".linear_rgb.f32", 12)):
        path = prefix.with_suffix(ext)
        require(path.stat().st_size == count * stride, f"truncated {path}")
        files[ext] = digest(path)
    # Hash decoded pixels so PNG encoder changes alone cannot fail a run.
    from PIL import Image
    with Image.open(prefix.with_suffix(".png")) as im:
        require(im.size == (meta["width"], meta["height"]), "PNG size mismatch")
        files["rgba"] = hashlib.sha256(im.convert("RGBA").tobytes()).hexdigest()
    return {"settings": {k: meta[k] for k in FIELDS}, "buffers": files}


def compare(a, b):
    for section in ("settings", "buffers"):
        keys = a[section].keys() | b[section].keys()
        changed = sorted(k for k in keys if a[section].get(k) != b[section].get(k))
        require(not changed, f"{section} mismatch: {changed}")


def fingerprint(record):
    encoded = json.dumps(record["settings"], sort_keys=True, separators=(",", ":")).encode()
    return {"settings_sha256": hashlib.sha256(encoded).hexdigest(), **record["buffers"]}


def bench_summary(path, height, scene, frames, warmup):
    d = json.loads(path.read_text())
    require(d["fixed_replay"] and not d["native_shading_filter"], "incorrect clock or shading")
    require(not d["benchmark_failed"] and not d["benchmark_interrupted"], "incomplete run")
    require(d["output"] == {"width": height * 16 // 9, "height": height}
            and d["seed"] == SCENES[scene][0] and d["route_clock"] == "frame"
            and d["msaa_samples"] == 1 and d["projection"]["far_m"] == 6000
            and d["visual"]["render_scale"] == 1 and d["rolling_cache"]["native_lattice"]["compute"]
            and d["vegetation"]["mode"] == "shared_native_modules", "benchmark setup changed")
    require("device_type: Cpu" not in d["adapter"], "software renderer cannot establish GPU costs")
    require(d["route_step_seconds"] == 0.016666667 and d["warmup"]["frames"] == warmup
            and d["route"].lower() == SCENES[scene][-1].replace("-", "").replace("static", "stationary")
            and not d["visual"]["settings_may_have_changed"], "route or settings changed")
    obs = d["frame_observations"]["frames"]
    n = d["frames"]["sample_count"]
    require(n == frames - warmup - 1 and len(obs) == frames, f"unexpected frame count {n}, {len(obs)}")
    route = [[f["eye"], f["yaw"]] for f in obs]
    travel = max(math.hypot(f["eye"][0] - obs[0]["eye"][0], f["eye"][2] - obs[0]["eye"][2])
                 for f in obs)
    if SCENES[scene][-1].startswith("walk") and frames >= 121:
        require(travel > 5.5, f"walk blocked after {travel:.3f} m")
    result = {"travel_m": travel, "adapter": d["adapter"], "route": d["route"], "route_hash": hashlib.sha256(
        json.dumps(route).encode()).hexdigest(), "frames": d["frames"],
        "worst_measured_ms": max(f["frame_ms"] for f in obs[-n:]),
        "worst_prepare_ms": max(f["prepare_ms"] for f in obs[-n:]),
        "peak_rss": d["process_memory"]["peak_rss_bytes"],
        "stream_upload_bytes": d["streaming"]["upload_bytes"],
        "rolling_gpu_bytes": d["rolling_cache"]["gpu_bytes"],
        "vegetation_gpu_bytes": d["vegetation"]["gpu_bytes"]}
    for key in ("gpu_full_render", "native_trace_gpu", "native_placement_gpu",
                "native_placement_tiles_gpu", "native_placement_sites_gpu",
                "native_placement_depth_gpu", "native_repair_gpu"):
        require(d[key]["samples"] > 0, f"no samples for {key}")
        result[key] = d[key]
    return result


def run(args):
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    exe = args.binary.resolve()
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    if getattr(args, "physics64", False):
        env["FRONTIER_PHYSICS_64"] = "1"
    capture = args.mode == "capture"
    if capture:
        env["FRONTIER_CAPTURE_HITS"] = "1"
    else:
        env["FRONTIER_FIXED_REPLAY"] = "1"
    summary = {"executable": str(exe), "sha256": digest(exe), "runs": {}}
    summary["physics64"] = env.get("FRONTIER_PHYSICS_64", "0")
    for key, command in (("checkout", ["rev-parse", "HEAD"]), ("status", ["status", "--short"])):
        summary[key] = subprocess.check_output(["git", *command], cwd=ROOT, text=True).strip()
    summary["driver_cache"] = ("new Mesa cache then reused per pair" if args.paired
                               else "host default, not flushed")
    reference = json.loads((args.reference / "results.json").read_text()) if args.reference else None
    lock = json.loads(args.lock.read_text()) if args.lock else None
    first = {}
    for height in args.heights:
        for scene in args.scenes:
            for index in range(args.repeats * (2 if args.paired else 1)):
                if args.paired:
                    env["MESA_SHADER_CACHE_DIR"] = str(out / f"mesa-{scene}-{height}-{index // 2}")
                for step, pan in enumerate([0, .25, .5, .5, .25, 0] if args.pan else [0]):
                    name = f"{scene}-{height}-{index}-{step}"
                    prefix = out / name
                    cmd = [str(exe), *common(scene, height, pan, benchmark=not capture)]
                    if capture:
                        cmd.extend(["--capture", str(prefix.with_suffix(".png"))])
                    else:
                        cmd.extend(["--benchmark-input-lock", "--uncapped", "--route-clock",
                                    "frame", "--route-step", "0.016666667", "--route", SCENES[scene][-1],
                                    "--frames", str(args.frames), "--warmup", str(args.warmup),
                                    "--report", str(prefix.with_suffix(".json"))])
                    print(name, flush=True)
                    start = time.monotonic()
                    with prefix.with_suffix(".log").open("w") as log:
                        print(cmd, file=log, flush=True)
                        subprocess.run(cmd, env=env, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT,
                                       check=True, timeout=240)
                    seconds = time.monotonic() - start
                    result = snapshot(prefix) if capture else bench_summary(
                        prefix.with_suffix(".json"), height, scene, args.frames, args.warmup)
                    result["command"] = cmd[1:-1]
                    result["process_seconds"] = seconds
                    if args.paired:
                        cache = Path(env["MESA_SHADER_CACHE_DIR"])
                        require(any(f.is_file() for f in cache.rglob("*")), "Mesa did not populate the cache")
                        result["cache"] = "warm" if index % 2 else "cold"
                    summary["runs"][name] = result
                    (out / "results.json").write_text(json.dumps(summary, indent=2) + "\n")
                    if capture:
                        compare(first.setdefault((scene, height, pan), result), result)
                        if lock is not None:
                            expected = lock["captures"][f"{scene}-{height}"]
                            actual = fingerprint(result)
                            changed = [k for k in actual if actual[k] != expected[k]]
                            require(not changed, f"{name} differs from locked reference in {changed}")
                        if reference:
                            compare(reference["runs"][name], result)
                    else:
                        print(result["frames"], flush=True)
                        key = (result["adapter"], result["route"], result["route_hash"])
                        require(first.setdefault((scene, height), key) == key, "route or device mismatch")
    if reference:
        require(reference["runs"].keys() == summary["runs"].keys(), "reference run set mismatch")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("mode", choices=["capture", "bench"])
    p.add_argument("output", type=Path)
    p.add_argument("--binary", type=Path, default=ROOT / "target/release/frontier")
    p.add_argument("--scenes", choices=list(SCENES), nargs="+", default=list(SCENES))
    p.add_argument("--heights", type=int, choices=[720, 1080], nargs="+", default=[720, 1080])
    p.add_argument("--repeats", type=int, default=3)
    p.add_argument("--reference", type=Path)
    p.add_argument("--lock", type=Path, help="compare stills against a committed GPU fingerprint file")
    p.add_argument("--paired", action="store_true", help="cold and warm Mesa shader caches per repeat")
    p.add_argument("--pan", action="store_true")
    p.add_argument("--physics64", action="store_true", help="Enable experimental physics on this executable")
    p.add_argument("--frames", type=int, default=160)
    p.add_argument("--warmup", type=int, default=36)
    args = p.parse_args()
    if args.lock and (args.mode != "capture" or args.pan):
        p.error("locked stills require capture without --pan")
    if args.paired and args.mode != "bench":
        p.error("paired caches are for benchmarks")
    if args.mode == "bench" and (args.pan or args.reference):
        p.error("pan and reference are for captures")
    if args.repeats < 1 or not 0 <= args.warmup < args.frames - 1 <= 3599:
        p.error("invalid repeats or measurement interval")
    if len(set(args.scenes)) != len(args.scenes) or len(set(args.heights)) != len(args.heights):
        p.error("duplicate scenes or heights")
    run(args)
