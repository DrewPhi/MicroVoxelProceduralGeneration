#!/usr/bin/env python3
"""Run a rendered, wall-clock seed 19 shared river soak. Leave the window untouched.

    python3 tools/soak_64.py output/river-soak target/release/frontier --seconds 1800

This measures continuous interactive scheduling. The scripted mixed-river and
mining replays exercise different workloads. No captures or fixed input clocks.
"""
import argparse
import csv
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

from phase0 import ROOT, digest, require

# SceneTime publishes VEHICLE (6) master ticks at HZ (720). A fractional
# interval at shutdown is normal. The report truncates clock values to ns.
SCENE_HZ = 120


def rss_bytes(pid):
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) * 1024
    except OSError:
        pass
    return None


def run(cmd, env, folder, timeout):
    samples = []
    with (folder / "run.log").open("x") as log, (folder / "memory.csv").open("x") as file:
        writer = csv.writer(file)
        writer.writerow(["process_seconds", "rss_bytes", "free_disk_bytes"])
        start = time.monotonic()
        # The launcher execs the supplied binary, so its PID stays the same.
        with subprocess.Popen(cmd, cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT) as proc:
            try:
                while proc.poll() is None:
                    elapsed = time.monotonic() - start
                    if elapsed >= timeout:
                        raise subprocess.TimeoutExpired(cmd, timeout)
                    rss = rss_bytes(proc.pid)
                    writer.writerow([round(elapsed, 3), rss, shutil.disk_usage(folder).free])
                    file.flush()
                    if rss is not None and elapsed > 0.5:
                        samples.append((elapsed, rss))
                    try:
                        proc.wait(timeout=min(5, timeout - elapsed))
                    except subprocess.TimeoutExpired:
                        continue
            finally:
                if proc.poll() is None:
                    proc.kill()
            if proc.returncode:
                raise SystemExit(f"Renderer exited with {proc.returncode}. See {folder / 'run.log'}")
    return samples


def memory_trend(samples):
    # Limit startup bias. This includes terrain cache growth and worker memory.
    tail = samples[len(samples) // 2:]
    if len(tail) < 3:
        return None
    mean = sum(t for t, _ in tail) / len(tail)
    slope = sum((t - mean) * b for t, b in tail) / sum((t - mean)**2 for t, _ in tail)
    return dict(samples=len(tail), span_s=tail[-1][0] - tail[0][0], bytes_per_minute=slope * 60)


def summarize(data, seconds, samples):
    require(not data["benchmark_failed"] and not data["benchmark_interrupted"]
            and data["benchmark_requested_seconds"] == seconds
            and data["route_elapsed_seconds"] >= seconds, "Incomplete soak")
    require(not data["fixed_replay"] and data["route_clock"] == "realtime"
            and data["route"] == "Stationary" and data["seed"] == 19
            and data["warmup"]["frames"] == 0, "Unexpected simulation settings")
    require(data["projection"]["far_m"] == 6000 and data["visual"]["render_scale"] == 1
            and not data["native_shading_filter"], "Changed visual settings")
    p = data["interactive_physics"]
    require(p["requested_ns"] >= p["admitted_ns"] > 0
            and p["requested_ns"] - p["admitted_ns"] == p["outstanding_ns"],
            "Invalid scene clock")
    work = data["water_work"]
    stream = data["spillway_water"]
    drops = data["airborne_water"]
    require(work["sources"] and work["ticks"] and work["active_columns"],
            "Missing active waterfall")
    require(drops["supplied_voxels"] == drops["airborne_voxels"] + drops["returned_voxels"],
            "Airborne water imbalance")
    require(stream["inflow"] + stream["initial_backwater"] + stream["pool_imported"]
            == stream["upstream_storage"] + stream["film_voxels"] + stream["pool_storage"]
            + stream["exported"] + drops["airborne_voxels"], "Waterfall volume imbalance")
    wake_error = max(map(abs, data["wake_impulses"]["balance_error_ns"]))
    require(wake_error < 1e-5, "Unbalanced wake impulses")
    frames = data["frames"]
    require(frames["sample_count"] and not frames["rejected_inputs"], "Missing frame timings")
    # Route elapsed includes the final checkpoint. Clock throughput instead
    # compares admitted time with the actual intervals requested by the viewer.
    wall = data["route_elapsed_seconds"]
    simulated = p["admitted_ns"] / 1e9
    observations = data["frame_observations"]["frames"]
    intervals = [o["frame_ms"] for o in observations[-frames["accepted_frames"]:]]
    require(intervals and sum(intervals) > 0, "Missing frame observations")
    debt = p["outstanding_ns"] * SCENE_HZ // 1_000_000_000
    return dict(
        adapter=data["adapter"], output=data["output"], vsync=data["vsync"],
        # Interactive shared play requires the menu. This flag reflects its
        # availability and does not say whether any input actually occurred.
        settings_may_have_changed=data["visual"]["settings_may_have_changed"],
        resources=data["development_resources"],
        route_elapsed_including_save_s=wall,
        accepted_intervals_per_route_second=frames["accepted_frames"] / wall,
        simulated_s=simulated, admitted_per_requested_second=simulated * 1e9 / p["requested_ns"],
        interactive_physics=p, final_overdue_steps=debt, caught_up=debt == 0,
        weather_time=data["weather_time"], water_work=work, spillway_water=stream,
        airborne_water=drops, max_wake_error_ns=wake_error,
        scene_wall_ms_per_simulated_second={
            k: v / simulated for k, v in data["scene_cpu_ms"].items()},
        frame_totals_and_rolling_percentiles=frames,
        observation_tail=dict(intervals=len(intervals), seconds=sum(intervals) / 1000,
                              fps=1000 * len(intervals) / sum(intervals), worst_ms=max(intervals),
                              over_50_ms=sum(t > 50 for t in intervals),
                              over_100_ms=sum(t > 100 for t in intervals)),
        gpu_full_render=data.get("gpu_full_render"),
        process_memory=data["process_memory"], second_half_rss_trend=memory_trend(samples),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("output", type=Path, help="New directory for the isolated save and reports")
    parser.add_argument("binary", type=Path, help="Existing 6.4 renderer executable")
    parser.add_argument("--seconds", type=int, default=1800)
    parser.add_argument("--profile", choices=["development", "constrained"], default="development")
    parser.add_argument("--vsync", action="store_true", help="Use normal presentation pacing")
    args = parser.parse_args()
    require(args.seconds > 0, "Expected positive wall duration")
    binary = args.binary.resolve(strict=True)
    require(binary.is_file() and os.access(binary, os.X_OK), "Expected executable renderer")
    folder = args.output.resolve()
    folder.mkdir(parents=True, exist_ok=False)
    save = folder / "shared-19.bin"
    report = folder / "run.json"
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(PHYSICS_BENCH_BIN=str(binary), FRONTIER_SHARED_SAVE=str(save))
    # Shared play requires live input and a stationary route.
    cmd = ["tools/world_64.sh", "--route", "static", "--route-clock", "realtime",
           "--resource-profile", args.profile, "--warmup", "0", "--seconds", str(args.seconds),
           "--report", str(report)]
    if not args.vsync:
        cmd.append("--uncapped")
    metadata = dict(command=cmd, binary=str(binary), sha256=digest(binary))
    print(f"Running {args.seconds}s shared river soak. Leave the window untouched. Logs in {folder}",
          flush=True)
    samples = run(cmd, env, folder, args.seconds + 600)
    require(save.is_file() and save.stat().st_size, "No shared world checkpoint")
    result = summarize(json.loads(report.read_text()), args.seconds, samples)
    result.update(metadata, save_bytes=save.stat().st_size)
    summary = json.dumps(result, indent=2, allow_nan=False)
    (folder / "summary.json").write_text(summary + "\n")
    print(summary)
    if not result["caught_up"]:
        raise SystemExit("Scene still has overdue steps. See summary.json for debt and timing.")


if __name__ == "__main__":
    main()
