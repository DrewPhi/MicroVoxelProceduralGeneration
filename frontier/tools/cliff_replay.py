"""Compare the entire recorded collapse with a restart amid moving debris."""
import argparse
import json
from pathlib import Path
import subprocess
import sys

from phase0 import ROOT, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/frontier")
    parser.add_argument("--reference", type=Path, help="existing 150-frame recording")
    parser.add_argument("--recoil", action="store_true")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)

    def play(name, fixture, count):
        dst = out / name
        print(name, flush=True)
        subprocess.run([sys.executable, "-B", ROOT / "tools/film_63.py", dst, "cliff",
                        "--binary", args.binary.resolve(), "--fixture", fixture.resolve(),
                        "--eye=1936,1220,-147", "--target=1875,1185,-250",
                        "--frames", str(count), "--joint", "--cut-light",
                        *(["--recoil"] if args.recoil else [])], cwd=ROOT, check=True)
        return dst

    def record(folder):
        return json.loads((folder / "frames.json").read_text())

    control = record(args.reference or play("control", args.fixture, 150))
    first = record(play("release", args.fixture, 90))
    require(control["fixture"] == first["fixture"] and control["frames"][:90] == first["frames"],
            "diverged before the checkpoint")
    require(first["mining"]["rigid_bodies"] > 2, "no secondary impacts in this run")
    second = record(play("return", out / "release/session.bin", 60))
    require(first["save"] == second["fixture"], "wrong input on resume")
    diffs = [i for i, (a, b) in enumerate(zip(control["frames"], first["frames"] + second["frames"],
                                             strict=True)) if a != b]
    result = dict(reference_binary=control["binary"], binary=first["binary"], fixture=first["fixture"],
                  checkpoint=first["save"], final=second["save"], reference_save=control["save"],
                  before=first["mining"], after=second["mining"], continuous=control["mining"],
                  compared=len(control["frames"]), changed_frames=diffs)
    (out / "comparison.json").write_text(json.dumps(result, indent=2) + "\n")
    require(not diffs, f"frame mismatch after restart at {diffs[:4]}")
    require(control["mining"] == second["mining"], "body counts differ after restart")
    if control["binary"] == second["binary"]:
        require(control["save"] == second["save"], "final save mismatch")
    print("All 150 original frame hashes and body counts agree")


if __name__ == "__main__":
    main()
