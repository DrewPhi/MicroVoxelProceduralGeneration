"""Run the two native slab paths in separate processes and retain the exact images."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess

from PIL import Image, ImageChops

from phase0 import ROOT, digest, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("test_binary", type=Path)
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    binary = args.test_binary.resolve()
    records = {"binary": digest(binary), "frames": {}, "runs": {}}
    for name, flag in [("bricks", "0"), ("interval", "1")]:
        print(name, flush=True)
        env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
        env.update(FRONTIER_SOLID_INTERVALS=flag, FRONTIER_SLAB_CAPTURE_DIR=str(out / name))
        path = out / (name + ".log")
        with path.open("w") as log:
            subprocess.run(["/usr/bin/time", "-v", binary, "--ignored", "--nocapture",
                            "--test-threads=1", "native_stone_slabs_after_release"],
                           cwd=ROOT, check=True, env=env, stdout=log, stderr=log)
        text = path.read_text()
        timing = re.search(r"median/p95/max ms ([0-9.]+)/([0-9.]+)/([0-9.]+)", text)
        require(timing and "1 passed" in text, "missing native GPU replay")
        sizes = {}
        for n, mass, ms, words, upload, p50, p95 in re.findall(
                r"cells=(\d+) kg=(\d+) pack_ms=([\d.]+) cpu_words=(\d+) upload_bytes=(\d+) "
                r"fixed_step_p50_p95_ms=([\d.]+)/([\d.]+)", text):
            sizes[n] = dict(kg=int(mass), prepare_ms=float(ms), cpu_words=int(words),
                            upload_bytes=int(upload), step_ms=[float(p50), float(p95)])
        require(len(sizes) == 3, "missing slab size")
        records["runs"][name] = dict(
            sizes=sizes, synchronized_frame_ms=[float(v) for v in timing.groups()],
            peak_rss_kib=int(re.search(r"Maximum resident set size.*: (\d+)", text)[1]))
        print(timing[0], flush=True)
    for key in ["slab-5.png", "slab-65.png"]:
        paths = [out / name / key for name in ("bricks", "interval")]
        with Image.open(paths[0]) as a, Image.open(paths[1]) as b:
            require(a.size == b.size == (1280, 720), "unexpected frame size")
            delta = ImageChops.difference(a.convert("RGB"), b.convert("RGB"))
            r, g, blue = delta.split()
            changes = ImageChops.lighter(ImageChops.lighter(r, g), blue).histogram()
            records["frames"][key] = dict(changed=sum(changes[1:]), hashes=list(map(digest, paths)))
            print(key, sum(changes[1:]), "pixels differ", flush=True)
    (out / "comparison.json").write_text(json.dumps(records, indent=2) + "\n")


if __name__ == "__main__":
    main()
