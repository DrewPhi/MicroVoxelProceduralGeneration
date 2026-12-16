"""Build a local, lossless inspection page for the native footprint recordings."""
import argparse
import json
from pathlib import Path

from phase0 import digest
from phase0_review import HTML, picture

TERMS = {
    "geology": "Mineral seams and wet rock",
    "lighting": "Lighting",
    "normals": "Normals",
    "pigment": "Pigment",
    "residual": "Remove existing pigment fade",
    "floor": "Forest floor",
    "foliage": "Foliage",
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("study", type=Path)
    parser.add_argument("--live", type=Path, help="Matching live seed 19 waterfall PNG")
    parser.add_argument("--launch", type=Path, help="Waterfall at launch")
    args = parser.parse_args()
    results = json.loads((args.study / "results.json").read_text())
    pairs, photos = [], {}

    def store(path):
        key = path.name
        if key not in photos:
            photos[key] = picture(path)
        return key

    for key, title in TERMS.items():
        for scene, name in [("snow", "Snow ridges"), ("coast", "Coast"),
                            ("walk", "Forest path"), ("woods", "Woodland")]:
            base = args.study / f"{scene}-reference.png"
            other = args.study / f"{scene}-{key}.png"
            if digest(base.with_suffix(".hits.bin")) != digest(other.with_suffix(".hits.bin")):
                raise ValueError(f"Native terrain changed in {other}")
            stats = results[other.stem]
            pixels = stats["changed_pixels"]
            mean = stats["mean_abs_rgb"]
            if pixels == 0:
                continue
            note = (f"{pixels:,} pixels changed ({pixels / 2073600:.2%}) at 1920 × 1080. "
                    f"Mean absolute channel difference {mean:.4f} / 255. All native terrain hits matched.")
            pairs.append(dict(name=f"{name}  /  {title}", labels=["6.3 reference", title],
                              left=store(base), right=store(other), note=note))
    if args.live and args.launch:
        a, b = (json.loads(p.with_suffix(".capture.json").read_text()) for p in (args.launch, args.live))
        b["seed"] = json.loads(args.live.with_suffix(".json").read_text())["seed"]
        for field in ("eye", "target", "width", "height", "native_voxel_m", "seed", "samples", "render_scale", "eye_relative_view_projection_columns", "visual"):
            if a[field] != b[field]:
                raise ValueError(f"Waterfall comparison changed {field}")
        pairs.insert(0, dict(name="Spillway  /  Seed 19", labels=["Launch", "Flowing"],
                             left=store(args.launch), right=store(args.live),
                             note="Same viewpoint at two times. Follow the water from the lip to the pool."))
    page = HTML.replace("const pairs=PAIRS;", "const pairs=" + json.dumps(pairs) +
                        ";const photos=" + json.dumps(photos) + ";")
    page = page.replace(".src=p.left;", ".src=photos[p.left];").replace(".src=p.right;", ".src=photos[p.right];")
    page = page.replace("Drag the slider", "Use the scene menu to isolate one change. Drag the slider")
    (args.study / "review.html").write_text(page)


if __name__ == "__main__":
    main()
