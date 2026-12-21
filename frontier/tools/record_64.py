"""Record fixed-input native trials for visual inspection only. Never time captures."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from phase0 import ROOT, digest, require
from physics_routes_64 import command, BOATS, THROWS


def record(binary, folder, scene, candidate):
    hull = scene.startswith("hull-")
    aircraft = scene.startswith("da62-")
    trial = "calm" if scene in ("hull-boarding", "hull-punt") else scene.removeprefix("hull-")
    folder.mkdir(exist_ok=False)
    require(shutil.disk_usage(folder).free > 3 * 1024**3, "Insufficient disk for temporary PNGs")
    cmd, count, fps = command("calm" if hull else "flight" if aircraft else trial, folder, 720)
    if aircraft:
        cmd.extend(["--aircraft", "da62", "--flight-view", scene.removeprefix("da62-"),
                    "--benchmark-flight"])
    if hull:
        cmd[:2] = ["tools/hull_64.sh", trial]
        count = 330
        cmd[cmd.index("--frames")+1] = str(count)
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(FRONTIER_PHYSICS_64=str(int(candidate)), FRONTIER_FIXED_REPLAY="1",
               PHYSICS_BENCH_BIN=str(binary), OCEAN_BIN=str(binary))
    if scene == "hull-boarding":
        env.update(FRONTIER_BOARDING="1", FRONTIER_OAR_HINGES="1")
    if scene == "hull-punt":
        env.update(FRONTIER_HULL_FILE="examples/punt.hull", FRONTIER_OAR_HINGES="1")
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        frames = Path(tmp)
        env["FRONTIER_RECORD_FRAMES"] = tmp
        with (folder / "run.log").open("w") as log:
            subprocess.run(cmd, cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT,
                           check=True, timeout=360)
        report = json.loads((folder / ("pick/run.json" if scene == "pick" else "run.json")).read_text())
        require(report["fixed_replay"] and not report["benchmark_interrupted"]
                and report["projection"]["far_m"] == 6000 and report["visual"]["render_scale"] == 1
                and report["output"] == {"width": 1280, "height": 720}
                and not report["native_shading_filter"], "changed capture settings")
        if scene == "hull-boarding":
            log = (folder / "run.log").read_text()
            require(log.count("aboard=false") == 1 and log.count("aboard=true") == 1
                    and "oar input " in log, "missing seat or drive transition")
        if aircraft:
            state = report["aircraft"]
            require(state["occupied"] and state["chase_view"] == (scene == "da62-chase")
                    and state["speed_mps"] > 0, "aircraft did not fly in requested view")
        pngs = sorted(frames.glob("*.png"))
        require([p.name for p in pngs] == [f"{i:06}.png" for i in range(count)], "missing frames")
        hashes = list(map(digest, pngs))
        require(len(set(hashes)) > 1, "static capture")
        for index in sorted({0, count//4, count//2, 3*count//4, count-1}):
            shutil.copyfile(pngs[index], folder / pngs[index].name)
        movie = folder / "play.mp4"
        subprocess.run(["ffmpeg", "-v", "error", "-framerate", str(fps), "-i", frames / "%06d.png",
                        "-c:v", "libx264", "-crf", "14", "-pix_fmt", "yuv420p",
                        "-movflags", "+faststart", movie], check=True)
        metadata = dict(scene=scene, physics64=candidate, binary=digest(binary), movie=digest(movie),
                        fps=fps, frames=hashes, distinct=len(set(hashes)), adapter=report["adapter"],
                        timings_valid=False, seed=report["seed"])
        (folder / "manifest.json").write_text(json.dumps(metadata, indent=2)+"\n")
        print(folder.name, len(pngs), "frames", metadata["distinct"], "distinct", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("output", "baseline", "candidate"):
        parser.add_argument(key, type=Path)
    parser.add_argument("--scenes", nargs="+", choices=BOATS+THROWS+("pick", "da62-pilot", "da62-chase", "hull-boarding", "hull-punt")+tuple(
        "hull-"+s for s in BOATS+("river", "beach")), default=[
        "pick", "beam", "flat", "hull-calm", "hull-river", "hull-beach"])
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    for scene in args.scenes:
        if not scene.startswith("hull-"):
            record(args.baseline.resolve(), root / ("63-"+scene), scene, False)
        record(args.candidate.resolve(), root / ("64-"+scene), scene, True)


if __name__ == "__main__":
    main()
