"""Alternate real 6.3 and 6.4 gameplay trials. Fixed input, separate trajectory and timing gates."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess

from compare_64 import evaluate
from phase0 import ROOT, digest, require

THROWS = ("flat", "round", "steep", "slow", "nospin")
BOATS = ("calm", "storm", "beam", "gale")
ROUTES = THROWS + BOATS + ("pick", "shore", "open", "flight", "islands")


def command(scene, path, height):
    size = ["--width", str(height * 16 // 9), "--height", str(height)]
    if scene == "pick":
        return ["tools/pick_63.sh", "replay", str(path / "pick"), *size], 210, 30
    if scene in THROWS:
        return ["tools/skip_63.sh", scene, *size, "--report", str(path / "run.json")], 270, 90
    wrapper = "rowboat" if scene in BOATS else "ocean"
    route = ["--route", "fly", "--route-speed", "35"] if scene == "islands" else ["--route", "static"]
    return [f"tools/{wrapper}_63.sh", scene, *size, "--benchmark-input-lock", "--uncapped",
            "--warmup", "0", *route, "--route-clock", "frame", "--route-step",
            str(1 / 30), "--frames", "240", "--report", str(path / "run.json")], 240, 30


def summarize(scene, data, log, height, frames, hz):
    f = data["frames"]
    require(data["fixed_replay"] and not data["native_shading_filter"] and
            not data["benchmark_failed"] and not data["benchmark_interrupted"], "incomplete trial")
    require(data["output"] == {"width": height * 16 // 9, "height": height}
            and data["msaa_samples"] == 1 and data["projection"]["far_m"] == 6000
            and data["visual"]["render_scale"] == 1 and data["route_clock"] == "frame"
            and data["route_step_seconds"] == 1 / hz and data["warmup"]["frames"] == 0
            and data["seed"] == (19 if scene == "pick" else 7)
            and "device_type: Cpu" not in data["adapter"]
            and not data["visual"]["settings_may_have_changed"], "changed settings")
    obs = data["frame_observations"]["frames"]
    require(len(obs) == frames and f["sample_count"] == frames - 1, "frame count mismatch")
    motion = [[t["eye"], t["yaw"]] for t in obs]
    trajectory = hashlib.sha256(json.dumps(motion).encode()).hexdigest()
    result = {}
    if scene in THROWS:
        match = re.search(r"Skip trial (\w+): (\d+) skips, ([-.\d]+)m, ([.\d]+)s, (\d+) ticks,"
                          r" rigid ms median ([.\d]+) p95 ([.\d]+) max ([.\d]+)", log)
        require(match and match[1] == scene, "missing stone report")
        result.update(skips=int(match[2]), distance_m=float(match[3]), elapsed=float(match[4]),
                      active_ticks=int(match[5]), rigid_p50=float(match[6]), rigid_p95=float(match[7]),
                      rigid_max=float(match[8]))
    elif scene in BOATS:
        match = re.search(r"Rowboat: ([.\d]+)s, ([-.\d]+)m along starting course, peak roll ([.\d]+)"
                          r" deg, peak pitch ([.\d]+) deg, flooded ([.\d]+)%, capsize (\S+)", log)
        require(match and abs(float(match[1]) - 8.) < 0.02, "missing boat time")
        result.update(distance_m=float(match[2]), roll=float(match[3]), pitch=float(match[4]),
                      flood_pct=float(match[5]), capsize=match[6].rstrip(","))
        work = re.search(r"oar input ([.\d]+) J", log)
        if work:
            result["oar_work_j"] = float(work[1])
    elif scene == "pick":
        result = data["mining"]
        require(result["impacts"] > 0, "missing pick input")
    times = [o["frame_ms"] for o in obs[1:]]
    require(data["gpu_full_render"]["samples"] > 0, "missing GPU samples")
    return dict(identity=[scene, height, data["seed"], data["adapter"], data["route"], hz, frames],
                trajectory=trajectory, result=result, hitches=sum(t > 50 for t in times),
                intervals=frames - 1, warm_seconds=0, seconds=sum(times)/1000,
                peak_rss=data["process_memory"]["peak_rss_bytes"],
                frame_p50=f["p50_ms"], frame_p95=f["p95_ms"], frame_p99=f["p99_ms"],
                gpu_p50=data["gpu_full_render"]["p50_ms"], gpu_p95=data["gpu_full_render"]["p95_ms"],
                missed=f["missed_budget_frames"], worst_ms=max(times))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("output", "baseline", "candidate"):
        parser.add_argument(field, type=Path)
    parser.add_argument("--heights", nargs="+", type=int, choices=(720, 1080), default=[720, 1080])
    parser.add_argument("--scenes", nargs="+", choices=ROUTES, default=ROUTES)
    parser.add_argument("--pairs", type=int, default=3)
    parser.add_argument("--hull", action="store_true", help="Replay the editable trial hull on both 6.4 builds")
    parser.add_argument("--hinges", action="store_true", help="Use the dynamic oars on the candidate side only")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--aa", action="store_true", help="Run two unmodified reference passes")
    modes.add_argument("--both64", action="store_true", help="Compare two 6.4 builds with physics enabled")
    args = parser.parse_args()
    require(args.pairs > 0, "expected at least one pair")
    if args.hull or args.hinges:
        require(args.both64 and set(args.scenes) <= set(BOATS), "Hull trials require --both64 and boat routes")
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    binaries = [args.baseline.resolve(), args.candidate.resolve()]
    hashes = list(map(digest, binaries))
    require(not args.aa or hashes[0] == hashes[1], "A/A needs identical executables")
    report = dict(sha256=hashes, physics64=[args.both64, not args.aa], routes={})
    if args.hull:
        report["hull_trial"] = True
    if args.hinges:
        report["hinges"] = [False, True]
    for h in args.heights:
        for scene in args.scenes:
            key = f"{scene}-{h}"
            pairs = []
            for i in range(args.pairs):
                pair = [None, None]
                for side in ([1, 0] if i % 2 else [0, 1]):
                    require(shutil.disk_usage(root).free > 2 * 1024**3, "disk space below 2 GiB")
                    directory = root / f"{key}-{i}-{side}"
                    directory.mkdir()
                    cmd, frames, hz = command(scene, directory, h)
                    exe = binaries[side]
                    require(digest(exe) == hashes[side], "executable changed")
                    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
                    env.update(PHYSICS_BENCH_BIN=str(exe), OCEAN_BIN=str(exe),
                               FRONTIER_FIXED_REPLAY="1", FRONTIER_PHYSICS_64=str(int(report["physics64"][side])))
                    if args.hull:
                        env["FRONTIER_HULL_TRIAL"] = "1"
                    if args.hinges and side:
                        env["FRONTIER_OAR_HINGES"] = "1"
                    if scene != "pick":
                        env.update(FRONTIER_OCEAN="1", FRONTIER_SURF="1")
                    print(directory.name, flush=True)
                    log = directory / "run.log"
                    with log.open("w") as out:
                        subprocess.run(cmd, check=True, cwd=ROOT, env=env, stdout=out,
                                       stderr=subprocess.STDOUT, timeout=180)
                    raw = directory / ("pick/run.json" if scene == "pick" else "run.json")
                    pair[side] = summarize(scene, json.loads(raw.read_text()), log.read_text(), h, frames, hz)
                    if args.hinges:
                        require(("oar_work_j" in pair[side]["result"]) == bool(side), "wrong oar mode")
                pairs.append(pair)
                matched = all(a["trajectory"] == b["trajectory"] for a, b in pairs)
                report["routes"][key] = dict(pairs=pairs, timing=evaluate(pairs), same_camera=matched)
                (root / "routes.json").write_text(json.dumps(report, indent=2)+"\n")
                if scene not in THROWS + BOATS:
                    require(matched, "camera changed outside dynamic trajectory trial")


if __name__ == "__main__":
    main()
