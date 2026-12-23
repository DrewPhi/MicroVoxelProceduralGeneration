#!/usr/bin/env python3
"""Compare the two standalone landscapes on matched horizontal tracks.

Build both release binaries first. Run with a new output directory.
This measures wall time in each viewer. They render different worlds.
"""

import json
import math
from pathlib import Path
import re
import subprocess
import sys


def xyz(point):
    return ",".join(map(str, point))


def compare(folder, name, eye, aim):
    # The polynomial viewer advances horizontally at 30 Hz even when
    # looking down. Give both viewers the same measured camera poses,
    # accounting for eight warmup frames in one and two in the other.
    dx, dz = aim[0] - eye[0], aim[2] - eye[2]
    step = 10 / (30 * math.hypot(dx, dz))

    def at(p, index):
        return xyz((p[0] + index * dx * step, p[1], p[2] + index * dz * step))

    flat = folder / (name + "-2d")
    with flat.with_suffix(".log").open("w") as log:
        subprocess.run([
            "target/release/polynomial_ground", "--width", "1280", "--height", "720",
            "--frames", "98", "--speed", "10", "--turn", "0", "--seed", "19",
            "--eye", xyz(eye), "--target", xyz(aim), "--output", flat,
        ], stdout=log, stderr=subprocess.STDOUT, check=True)
    report = json.loads((flat / "report.json").read_text())
    if report["total_failed"] or report["audit_coverage_errors"]:
        raise RuntimeError(f"Check coverage in {flat}")
    volume = folder / (name + "-3d")
    with volume.with_suffix(".log").open("w") as log:
        subprocess.run([
            "target/release/volume_fbm", "--size", "1280x720", "--frames", "92",
            "--fps", "30", "--seed", "19", "--highlands", "--trees",
            "--wind", "12,15", "--beam", "4", "--temporal", "--split", "auto",
            "--eye", at(eye, 6), "--aim", at(aim, 6),
            "--end-eye", at(eye, 97), "--end-aim", at(aim, 97),
            "--out", volume.with_suffix(".png"),
        ], stdout=log, stderr=subprocess.STDOUT, check=True)
    text = volume.with_suffix(".log").read_text()
    times = re.search(r"^n=90 .*?p50_ms=([\d.]+) p95_ms=([\d.]+)", text, re.M)
    if not times or "unresolved=0" not in text or report["measured_frames"] != 90:
        raise RuntimeError(f"Check timing and final image in {volume}.log")
    a, b = report["wall_ms_p50_p95_p99"][:2]
    c, d = map(float, times.groups())
    print(f"{name:6}  2D {a:6.2f} {b:6.2f}    3D {c:6.2f} {d:6.2f}    {(c/a-1)*100:+.1f}%")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Run from frontier with a fresh output path")
    out = Path(sys.argv[1])
    out.mkdir(parents=True)
    print("90 moving frames each at 720p. Wall ms p50, p95 and change in p50")
    compare(out, "level", (-780, 720, -840), (-780, 720, 100))
    compare(out, "high", (-780, 1200, -840), (0, 520, 100))
