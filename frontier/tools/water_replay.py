"""Check a real quit with water airborne against an uninterrupted fixed-clock play session."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess

from phase0 import ROOT, common, digest, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/frontier")
    parser.add_argument("--world", action="store_true", help="exercise the combined native play save")
    parser.add_argument("--fixture", type=Path, help="native play checkpoint at the start of the replay")
    args = parser.parse_args()
    if args.fixture and not args.world:
        parser.error("--fixture needs --world")
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    flags = common("falls", 720)
    flags[flags.index("--eye") + 1] = "1868,245,3620"
    flags[flags.index("--target") + 1] = "1855,147.5,3655"
    flags.extend(["--benchmark-input-lock", "--uncapped", "--warmup", "36",
                  "--route", "static", "--route-clock", "frame", "--route-step", "0.016666667"])
    env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(FRONTIER_WATER_ANCHORS="1850.48,151.05,3660.75", FRONTIER_FIXED_REPLAY="1")
    records = {}
    for name, slot, count in [("launch", "split", 330), ("resume", "split", 165),
                              ("continuous", "control", 495)]:
        print(name, flush=True)
        path = out / f"{slot}.bin"
        report = out / f"{name}.json"
        if args.fixture and name != "resume":
            path.write_bytes(args.fixture.read_bytes())
        env["FRONTIER_WORLD_SAVE" if args.world else "FRONTIER_WATER_SAVE"] = str(path)
        cmd = [args.binary.resolve(), *flags, "--frames", str(count), "--report", report,
               "--capture-on-exit", out / f"{name}.png"]
        with (out / f"{name}.log").open("w") as log:
            subprocess.run(cmd, check=True, cwd=ROOT, env=env, stderr=log, stdout=log)
        data = json.loads(report.read_text())
        require(data["fixed_replay"] and not data["benchmark_failed"]
                and not data["benchmark_interrupted"], "play session incomplete")
        spill, air = data["spillway_water"], data["airborne_water"]
        incoming = sum(spill[key] for key in ("inflow", "initial_backwater", "pool_imported"))
        held = sum(spill[key] for key in ("upstream_storage", "film_voxels", "pool_storage"))
        require(incoming == held + spill["exported"] + air["airborne_voxels"], "water imbalance")
        require(air["airborne_voxels"] > 0, "no in-flight water to exercise")
        buf = path.read_bytes()
        offset = 0
        if args.world:
            require(buf.startswith(b"FVPLAY01"), "wrong play checkpoint header")
            offset = buf.rfind(b"FVSPL001")
            require(offset > 0, "missing hydraulic state")
        magic, seed, _, _, tick, sent, returned, sources = struct.unpack_from("<8s7Q", buf, offset)
        require(magic == b"FVSPL001" and seed == 19 and sources == 1, "wrong save header")
        require(sent - returned == air["airborne_voxels"], "airborne save count mismatch")
        if name == "launch":
            (out / "launch.bin").write_bytes(buf)
        records[name] = dict(tick=tick, bytes=len(buf), sha256=hashlib.sha256(buf).hexdigest(),
                             airborne=air, spillway=spill,
                             png=digest(out / f"{name}.png"),
                             linear_rgb=digest(out / f"{name}.linear_rgb.f32"))
        (out / "comparison.json").write_text(json.dumps(records, indent=2) + "\n")
    require(records["resume"]["tick"] > records["launch"]["tick"], "clock failed to advance")
    require(records["resume"] == records["continuous"], "restarted simulation diverged")
    print("Hydraulic checkpoints, mass ledgers and images matched", flush=True)


if __name__ == "__main__":
    main()
