"""Measure single footprint terms and the optional rock palette at fixed native hits."""
import argparse
import json
import os
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image

from phase0 import ROOT, common, fingerprint, snapshot

GROUPS = ("reference", "normals", "lighting", "pigment", "floor", "foliage", "residual", "geology")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/frontier")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    lock = json.loads((ROOT / "reference/gallery/phase0-760m.json").read_text())
    results = {}
    for scene in ["snow", "woods", "coast", "walk"]:
        for group in GROUPS:
            name = f"{scene}-{group}"
            print(name, flush=True)
            path = out / f"{name}.png"
            env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
            env["FRONTIER_CAPTURE_HITS"] = "1"
            if group == "geology":
                env["FRONTIER_GEOLOGY"] = "1"
            elif group != "reference":
                env["FRONTIER_FILTER_GROUP"] = group
            with path.with_suffix(".log").open("w") as log:
                subprocess.run([args.binary.resolve(), *common(scene, 1080), "--capture", path],
                               cwd=ROOT, env=env, stderr=log, stdout=log, check=True)
            record = fingerprint(snapshot(path))
            base = lock["captures"][scene + "-1080"]
            for key in base if group == "reference" else ("settings_sha256", ".hits.bin"):
                if base[key] != record[key]:
                    raise ValueError(f"{name} changed {key}")
            with Image.open(path) as image:
                rgb = np.asarray(image.convert("RGB"), dtype=np.int16)
            if group == "reference":
                ref = rgb
            error = np.abs(rgb - ref)
            results[name] = dict(changed_pixels=int(np.any(error, axis=2).sum()),
                                 mean_abs_rgb=float(error.mean()), maximum=int(error.max()))
            (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
