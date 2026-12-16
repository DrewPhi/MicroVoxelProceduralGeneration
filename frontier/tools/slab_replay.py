"""Run the two native slab paths in separate processes and retain the exact images."""
import argparse
from collections import Counter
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
            # The fixture has one constant material and no post processing.
            # Infer the unoccluded flat color of each CPU face from the
            # dominant RGB across both images. The mask is independent of
            # both GPU packing paths. Retain edge discrepancies separately.
            faces = paths[0].with_suffix(".faces").read_bytes()
            require(faces == paths[1].with_suffix(".faces").read_bytes()
                    and len(faces) == 1280 * 720, "mismatched reference poses")
            raster = [im.convert("RGB").tobytes() for im in (a, b)]
            palette = {face: Counter() for face in set(faces) if face}
            for i, face in enumerate(faces):
                if face:
                    for pixels in raster:
                        palette[face][pixels[3*i:3*i+3]] += 1
            colors = {face: counts.most_common(1)[0][0] for face, counts in palette.items()}
            require(len(set(colors.values())) >= 2, "slab faces do not have distinct illumination")
            mismatches = {}
            for name, pixels in zip(("bricks", "interval"), raster):
                inside = outside = 0
                for i, face in enumerate(faces):
                    rgb = pixels[3*i:3*i+3]
                    if face:
                        inside += rgb != colors[face]
                    else:
                        other = raster[0 if name == "interval" else 1]
                        outside += rgb in colors.values() and rgb != other[3*i:3*i+3]
                mismatches[name] = dict(unexpected_face_color=inside, differing_outside=outside)
            records["frames"][key].update(cpu_visible=len(faces)-faces.count(0),
                                           face_check=mismatches)
            print(key, sum(changes[1:]), "pixels differ", mismatches, flush=True)
    (out / "comparison.json").write_text(json.dumps(records, indent=2) + "\n")


if __name__ == "__main__":
    main()
