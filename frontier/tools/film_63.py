"""Record actual presented frames. Readbacks and PNG writes invalidate performance timings."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from phase0 import ROOT, common, digest, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("scene", choices=("arch", "cliff", "river", "falls", "snow", "walk", "woods", "coast"))
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/frontier")
    parser.add_argument("--fixture", type=Path)
    parser.add_argument("--eye")
    parser.add_argument("--target")
    parser.add_argument("--frames", type=int)
    parser.add_argument("--keep-frames", action="store_true")
    args = parser.parse_args()
    out = args.output.resolve()
    river = args.scene == "river"
    wet = river or args.scene == "falls"
    rock = args.scene in ("cliff", "arch")
    if bool(args.fixture) != (wet or rock):
        parser.error("Only rock and water sessions need a native --fixture")
    if rock and not (args.eye and args.target):
        parser.error("Supply --eye and --target around the logged release coordinates")
    out.mkdir(parents=True, exist_ok=False)
    fps = 60 if river else 30
    count = args.frames or (60 if river else 156)
    scene = "falls" if river or rock else args.scene
    flags = common(scene, 720, benchmark=True)
    route = "static" if wet or rock else {"walk": "walk-stop-resume", "woods": "walk-turn-return",
                                   "coast": "fly", "snow": "turn-return"}[scene]
    if args.scene == "arch":
        flags[flags.index("--seed") + 1] = "5000165341421166568"
    for key, override, default in [("--eye", args.eye, "1851.75,163.18,3634.90"),
                                   ("--target", args.target, "1846.90625,159.98,3639.84375")]:
        if river or override:
            flags[flags.index(key) + 1] = override or default
    flags += ["--benchmark-input-lock", "--uncapped", "--warmup", "0", "--route", route,
              "--route-clock", "frame", "--route-step", str(1/fps), "--frames", str(count),
              "--report", str(out / "run.json")]
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env["FRONTIER_FIXED_REPLAY"] = "1"
    if wet or rock:
        shutil.copyfile(args.fixture, out / "session.bin")
        env["FRONTIER_WORLD_SAVE"] = str(out / "session.bin")
        if wet:
            env["FRONTIER_WATER_ANCHORS"] = "1850.48,151.05,3660.75"
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        frames = out / "frames" if args.keep_frames else Path(tmp)
        frames.mkdir(exist_ok=True)
        env["FRONTIER_RECORD_FRAMES"] = str(frames)
        with (out / "run.log").open("w") as log:
            subprocess.run([args.binary.resolve(), *flags], cwd=ROOT, env=env, check=True,
                           stdout=log, stderr=log)
        report = json.loads((out / "run.json").read_text())
        require(report["fixed_replay"] and not report["benchmark_failed"]
                and not report["benchmark_interrupted"], "incomplete replay")
        pngs = sorted(frames.glob("*.png"))
        require([p.name for p in pngs] == [f"{n:06}.png" for n in range(count)],
                f"expected {count} frames, received {len(pngs)}")
        hashes = [digest(p) for p in pngs]
        summary = dict(binary=digest(args.binary), scene=args.scene, fps=fps,
                       camera=flags[:flags.index("--report")], frames=hashes,
                       unique=len(set(hashes)), mining=report.get("mining"),
                       water=report.get("airborne_water"))
        if wet or rock:
            summary.update(fixture=digest(args.fixture), save=digest(out / "session.bin"))
        (out / "frames.json").write_text(json.dumps(summary, indent=2) + "\n")
        for i in {0, min(count-1, 9), count//2, count-1}:
            shutil.copyfile(pngs[i], out / pngs[i].name)
        cmd = ["ffmpeg", "-v", "error", "-framerate", str(fps), "-i", str(frames / "%06d.png"),
               "-c:v", "libx264", "-crf", "11", "-pix_fmt", "yuv420p", "-movflags", "+faststart"]
        subprocess.run([*cmd, out / f"{args.scene}.mp4"], check=True)
        if river:
            cmd[4] = "8"
            subprocess.run([*cmd, out / "slow.mp4"], check=True)
        print(args.scene, count, "frames,", summary["unique"], "unique", summary["mining"])


if __name__ == "__main__":
    main()
