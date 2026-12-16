"""Replay a subpixel pan, verifying exact native buffers before encoding the review video."""
import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from phase0 import ROOT, common, fingerprint, snapshot


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/frontier")
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--scene", choices=("snow", "coast", "woods", "walk"), default="snow")
    parser.add_argument("--steps", type=int, default=9)
    args = parser.parse_args()
    if args.steps < 2:
        parser.error("At least two camera positions are required")
    folder = args.output.resolve()
    folder.mkdir(parents=True, exist_ok=False)
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env["FRONTIER_CAPTURE_HITS"] = "1"
    records = {}
    cameras = list(range(args.steps))
    for i, step in enumerate(cameras + cameras[::-1]):
        print(i, step, flush=True)
        for name, exe, config in (
            ("baseline", args.baseline, {}),
            ("native", args.binary, {}),
            ("bound", args.binary, {"FRONTIER_FLORA_HIT_BOUND": "1"}),
            ("lighting", args.binary, {"FRONTIER_FILTER_GROUP": "lighting"}),
        ):
            # The baseline doubles as a reference for the return trip.
            if name == "baseline" and step in records:
                continue
            with TemporaryDirectory(dir=folder) as temp:
                path = Path(temp) / "frame.png"
                command = [exe.resolve(), *common(args.scene, 720, step / 4), "--capture", path]
                with (folder / "captures.log").open("a") as log:
                    subprocess.run(command, env={**env, **config}, cwd=ROOT, check=True,
                                   stdout=log, stderr=log)
                record = fingerprint(snapshot(path))
                ref = records.setdefault(step, {}).setdefault(name, record)
                if ref != record:
                    raise ValueError(f"Repeat mismatch in {name} at step {step}")
                base = records[step]["baseline"]
                fields = ("settings_sha256", ".hits.bin") if name == "lighting" else base
                for field in fields:
                    if record[field] != base[field]:
                        raise ValueError(f"{field} changed for {name} at step {step}")
                if name in ("native", "lighting"):
                    path.rename(folder / f"{name}-{i:03}.png")
        (folder / "comparison.json").write_text(json.dumps(records, indent=2) + "\n")
    # Video is a viewing aid. Equality is checked on the original captures.
    subprocess.run(["ffmpeg", "-v", "error", "-framerate", "8", "-i", "native-%03d.png",
                    "-framerate", "8", "-i", "lighting-%03d.png", "-filter_complex", "hstack",
                    "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "10", "-movflags",
                    "+faststart", "native-left-lighting-right.mp4"], cwd=folder, check=True)


if __name__ == "__main__":
    main()
