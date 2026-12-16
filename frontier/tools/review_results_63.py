"""Verify and summarize release evidence without publishing local paths or raw frame dumps."""
import argparse
import json
from pathlib import Path
import statistics

from phase0 import ROOT, digest, require


def read(path):
    return json.loads(path.read_text())


def timed_recording(binary, timing, film, count):
    test = read(timing / "timing.json")
    metrics = read(timing / "run.json")
    require(test["binary"] == film["binary"] == binary and test["fixture"] == film["fixture"],
            "wrong timing fixture")
    require(test["save"] == film["save"] == digest(timing / "session.bin"), "timing and film differ")
    require(test["mining"] == film["mining"], "body counts differ between timing and film")
    require(test["camera"] == film["camera"] and test["fps"] == film["fps"], "different replay inputs")
    times = [frame["frame_ms"] for frame in metrics["frame_observations"]["frames"]]
    require(len(times) == len(film["frames"]) == count and not metrics["benchmark_failed"]
            and not metrics["benchmark_interrupted"], "incomplete timing")
    test.update(worst_ms=max(times), total_interval_ms=sum(times), gpu=metrics["gpu_full_render"],
                peak_rss_bytes=metrics["process_memory"]["peak_rss_bytes"],
                checkpoint_bytes=(timing / "session.bin").stat().st_size)
    return test


def collect(stills, perf, impact, timing, river, continuation=None, ledge=None):
    lock = read(ROOT / "reference/gallery/phase0-760m.json")
    walk = read(ROOT / "reference/gallery/phase0-walk-760m.json")
    shots = read(stills / "results.json")
    binary = shots["sha256"]
    locked = {}
    for name, ref in lock["captures"].items():
        actual = shots["runs"][name + "-0-0"]["buffers"]
        for key in (".hits.bin", ".linear_rgb.f32", "rgba"):
            require(actual[key] == ref[key], f"{name} mismatch in {key}")
        locked[name] = actual
    require(len(locked) == 12, "expected both resolutions for all six scenes")

    pairs = read(perf / "comparison.json")
    for height in ("720", "1080"):
        item = pairs[height]
        item["median"] = {}
        for label, expected in [("candidate", binary), ("baseline", walk["binary_sha256"])]:
            samples = item["runs"][label]
            require(len(samples) >= 3, "need three paired trials per resolution")
            for i, trial in enumerate(samples):
                record = read(perf / f"{height}-{i}-{label}/results.json")
                require(record["sha256"] == expected, f"{label} binary mismatch")
                run = next(iter(record["runs"].values()))
                require([run["route_hash"], run["adapter"]] == item["route"], "walking route mismatch")
                for key in ("p50_ms", "p95_ms", "p99_ms"):
                    require(trial[key] == run["frames"][key], f"{key} mismatch")
            item["median"][label] = {k: statistics.median(row[k] for row in samples)
                                    for k in samples[0]}

    restart = read(impact / "comparison.json")
    control, first, last = [read(impact / name / "frames.json") for name in ("control", "release", "return")]
    require(control["binary"] == first["binary"] == last["binary"] == binary, "mixed cliff builds")
    require(len(control["frames"]) == 150 and control["frames"] == first["frames"] + last["frames"],
            "collapse diverged after restart")
    require(first["save"] == last["fixture"] == restart["checkpoint"], "wrong intermediate file")
    require(control["save"] == last["save"] == restart["final"], "collapse save mismatch")
    require(control["mining"] == last["mining"], "resumed body counts differ")
    test = timed_recording(binary, timing, control, 150)
    extra = {}
    if continuation:
        extended = read(continuation[1] / "frames.json")
        require(extended["fixture"] == control["save"], "wrong continuation checkpoint")
        extra["continuation"] = timed_recording(binary, continuation[0], extended, 120)
    if ledge:
        drop = read(ledge[1] / "frames.json")
        extra["ledge"] = timed_recording(binary, ledge[0], drop, 180)
    water = read(river / "comparison.json")
    require(water["continuous"] == water["resume"], "river diverged on resume")
    require(water["launch"]["tick"] < water["resume"]["tick"], "water clock stopped")
    for name, slot in [("launch", "launch"), ("resume", "split"), ("continuous", "control")]:
        record = water[name]
        for suffix, key in [(".png", "png"), (".linear_rgb.f32", "linear_rgb")]:
            require(record[key] == digest(river / (name + suffix)), f"{name} image mismatch")
        require(record["sha256"] == digest(river / (slot + ".bin")), f"{name} save mismatch")
    return dict(binary=binary, baseline_binary=walk["binary_sha256"], locked=locked, walking=pairs,
                collapse=test, restart=restart, river=water, **extra)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("stills", "perf", "impact", "timing", "river"):
        parser.add_argument(name, type=Path)
    for name in ("continuation", "ledge"):
        parser.add_argument("--" + name, nargs=2, metavar=("TIMING", "FILM"), type=Path)
    print(json.dumps(collect(**vars(parser.parse_args())), indent=2))


if __name__ == "__main__":
    main()
