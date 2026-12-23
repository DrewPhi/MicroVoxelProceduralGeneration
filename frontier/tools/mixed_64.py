#!/usr/bin/env python3
"""Stress the rendered shared world with 20-second input cycles at 30 Hz.

    python3 tools/mixed_64.py output/mixed-smoke target/release/frontier
    python3 tools/mixed_64.py output/mixed-long target/release/frontier --cycles 90

    python3 tools/mixed_64.py output/mixed-voyage target/release/frontier --continuous

The continuous route uses ordinary free-camera controls to fly both legs
between vehicles. It keeps the same hull and aircraft, checks for vessel
clock resets and reports collected and thrown mass. No sandbox jumps.
One 60-second lap per fresh save.

Each standard lap rows, shifts cargo, breaches and repairs the hull, bails, enters water,
visits the runway, boards the parked DA62 under braking, changes views, walks,
mines and returns to the boat. F8/F10 are sandbox travel. R resets the vessel
only. The world, weather, edits and debris persist. This measures fixed-input
throughput. Use soak_64.py separately to test wall-clock scheduling debt.
"""
import argparse
import json
import os
from pathlib import Path
import re

from phase0 import digest, require
from soak_64 import memory_trend, run

CYCLE_SECONDS = 20
INPUT_HZ = 30


def summarize(data, log, count, samples, continuous=False):
    require(not data["benchmark_failed"] and not data["benchmark_interrupted"]
            and data["route"] == "Stationary" and data["seed"] == 19
            and data["projection"]["far_m"] == 6000 and data["visual"]["render_scale"] == 1
            and not data["native_shading_filter"], "Incomplete or changed shared run")
    seconds = 60 if continuous else count * CYCLE_SECONDS
    voyage = None
    if continuous:
        metrics = [json.loads(line.removeprefix("Mixed continuous ")) for line in log.splitlines()
                   if line.startswith("Mixed continuous ")]
        require(len(metrics) == 1 and count == 1, "Missing continuous route telemetry")
        voyage = metrics[0]
        require(voyage["boat_s"] >= 59.9 and voyage["flight_m"] > 1300,
                "Vessel clock or travel incomplete")
        require(0 < voyage["thrown_kg"] <= voyage["collected_kg"],
                "No successful salvage and throw on the continuous route")
    clock = data["interactive_physics"]
    require(clock["admitted_ns"] == clock["requested_ns"] == seconds * 10**9
            and clock["outstanding_ns"] == 0, "Mixed input clock diverged")
    cycles = [json.loads(line.removeprefix("Mixed cycle ")) for line in log.splitlines()
              if line.startswith("Mixed cycle ")]
    strokes = re.findall(r"^Mixed stroke (\d+) Rowboat: .*?oar input ([\d.]+) J", log, re.MULTILINE)
    require(len(cycles) == len(strokes) == count, "Missing cycle or oar telemetry")
    for index, (cycle, (n, joules)) in enumerate(zip(cycles, strokes), 1):
        require(cycle["cycle"] == index == int(n), "Missing or out-of-order cycle")
        cycle["oar_work_j"] = float(joules)
        require(cycle["oar_work_j"] > 0 and cycle["impacts"] > 0 and cycle["wet_fraction"] > 0
                and cycle["flood_l"] > 0, f"Missing activity in cycle {index}")
    wall = sum(c["wall_s"] for c in cycles)
    frames = data["frames"]
    require(wall > 0 and frames["sample_count"] > 0 and not frames["rejected_inputs"],
            "Missing presentation measurements")
    intervals = [f["frame_ms"] for f in data["frame_observations"]["frames"]
                 [-frames["accepted_frames"]:]]
    require(intervals and sum(intervals) > 0, "Missing observation tail")
    return dict(
        continuous_route=voyage, input_hz=INPUT_HZ, input_ticks=seconds * INPUT_HZ, simulated_s=seconds,
        scope="First input through final scene update per lap, excluding the final present of each lap",
        measured_wall_s=wall, simulated_per_wall_second=seconds / wall, cycles=cycles,
        adapter=data["adapter"], output=data["output"], resources=data["development_resources"],
        frame_totals_and_rolling_percentiles=frames,
        observation_tail=dict(intervals=len(intervals), fps=1000 * len(intervals) / sum(intervals),
                              worst_ms=max(intervals), over_50_ms=sum(t > 50 for t in intervals),
                              over_100_ms=sum(t > 100 for t in intervals)),
        gpu_full_render=data.get("gpu_full_render"), scene_cpu_ms=data["scene_cpu_ms"],
        process_memory=data["process_memory"], second_half_rss_trend=memory_trend(samples),
        input_clock=clock, input_to_present=data.get("input_to_present"),
        weather_time=data["weather_time"], mining=data.get("mining"),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("output", type=Path, help="New directory for logs, checkpoint and report")
    parser.add_argument("binary", type=Path, help="Existing 6.4 renderer executable")
    parser.add_argument("--continuous", action="store_true", help="One minute with no actor resets or travel jumps")
    parser.add_argument("--cycles", type=int, default=1)
    parser.add_argument("--profile", choices=["development", "constrained"], default="development")
    parser.add_argument("--timeout", type=int, help="Wall time limit in seconds including startup")
    args = parser.parse_args()
    require(0 < args.cycles <= 2**32 - 1 and (args.timeout is None or args.timeout > 0),
            "Expected positive cycle count and timeout")
    require(not args.continuous or args.cycles == 1, "Continuous route requires one cycle")
    binary = args.binary.resolve(strict=True)
    require(binary.is_file() and os.access(binary, os.X_OK), "Expected an executable renderer")
    folder = args.output.resolve()
    folder.mkdir(parents=True, exist_ok=False)
    save = folder / "shared-19.bin"
    report = folder / "run.json"
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(PHYSICS_BENCH_BIN=str(binary), FRONTIER_SHARED_SAVE=str(save),
               FRONTIER_MIXED_CYCLES=str(args.cycles))
    if args.continuous:
        env["FRONTIER_MIXED_CONTINUOUS"] = "1"
    cmd = ["tools/world_64.sh", "--route", "static", "--route-clock", "realtime",
           "--resource-profile", args.profile, "--warmup", "0", "--uncapped",
           "--report", str(report)]
    metadata = dict(command=cmd, binary=str(binary), sha256=digest(binary), requested_cycles=args.cycles)
    print(f"Starting {args.cycles} cycles. See {folder / 'run.log'} for progress.", flush=True)
    samples = run(cmd, env, folder, args.timeout or 600 + 20 * CYCLE_SECONDS * args.cycles)
    require(save.is_file() and save.stat().st_size, "No final world checkpoint")
    result = summarize(json.loads(report.read_text()), (folder / "run.log").read_text(),
                       args.cycles, samples, args.continuous)
    result.update(metadata, save_bytes=save.stat().st_size)
    (folder / "summary.json").write_text(json.dumps(result, indent=2, allow_nan=False) + "\n")
    print(f"{result['simulated_s']} simulated s, {result['simulated_per_wall_second']:.3f}x real time,"
          f" {sum(c['impacts'] for c in result['cycles'])} pick impacts. See {folder / 'summary.json'}")


if __name__ == "__main__":
    main()
