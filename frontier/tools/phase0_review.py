#!/usr/bin/env python3
"""Assemble a self-contained visual review from paired Phase 0 captures."""
import argparse
import base64
import json
import os
import subprocess
from pathlib import Path

import numpy as np
from PIL import Image

from phase0 import ROOT, common, digest, snapshot


def picture(path):
    return "data:image/png;base64," + base64.b64encode(path.read_bytes()).decode("ascii")


def pair(name, left, right, live=False):
    def meta(path):
        return json.loads(path.with_suffix(".capture.json").read_text())

    a, b = meta(left), meta(right)
    for key in ("eye", "target", "eye_relative_view_projection_columns", "visual", "width", "height",
                "native_voxel_m", "samples", "render_scale", "voxel_filter"):
        if a[key] != b[key]:
            raise ValueError(f"{name} unmatched {key}")
    if live:
        labels = ["At launch", f"{b['water_time_s']:.2f} s on water clock"]
        note = "Same camera. Watch the opening below the lip and the water reaching the pool."
    else:
        if b["native_shading_filter"] is not True:
            raise ValueError("expected filter on")
        off = snapshot(left)
        on = {k: b[k] for k in off["settings"]}
        on["native_shading_filter"] = False
        if off["settings"] != on:
            raise ValueError(f"{name} unmatched filter comparison")
        if digest(left.with_suffix(".hits.bin")) != digest(right.with_suffix(".hits.bin")):
            raise ValueError(f"{name} terrain hits changed")
        with Image.open(left) as before, Image.open(right) as after:
            changed = np.any(np.asarray(before.convert("RGB")) != np.asarray(after.convert("RGB")), axis=2)
        labels = ["Filter off", "Filter on"]
        note = f"{changed.mean():.1%} of pixels changed. All packed terrain hits matched."
    return dict(name=name, left=picture(left), right=picture(right), labels=labels, note=note)


HTML = """<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Frontier 6.3 • Visual review</title>
<style>
body{background:#10161b;color:#eff4f6;font:16px system-ui;margin:2vw auto;width:94vw;max-width:1920px}
header,footer{display:flex;align-items:center;justify-content:space-between;gap:1em;flex-wrap:wrap}
h1{font-size:1.3rem;font-weight:550}button,select{background:#213038;color:white;padding:.55em;border:1px solid #617581;border-radius:5px;font:inherit}
main{position:relative;aspect-ratio:16/9;background:black;margin:.8em 0;--cut:50%}
img{position:absolute;width:100%;height:100%;user-select:none}
#left{clip-path:inset(0 calc(100% - var(--cut)) 0 0)}
#bar{position:absolute;left:var(--cut);height:100%;width:1px;background:white}
input{width:100%;accent-color:#89dabb;margin:0 0 1em}p{color:#bdd1d9}
</style>
<header><h1>Frontier 6.3 &nbsp; / &nbsp; Native voxel review</h1>
<select id="scene" aria-label="Choose scene"></select></header>
<main id="stage"><img id="right" alt="Comparison"><img id="left" alt="Reference"><div id="bar"></div></main>
<input aria-label="Move divider" id="split" type="range" min="0" max="100" value="50">
<footer><button id="a"></button><button id="both">Split view</button><button id="b"></button></footer>
<p id="note"></p><p>Drag the slider to compare. Use the buttons to see either image in full.</p>
<script>
const pairs=PAIRS;
const get=id=>document.getElementById(id);
const choose=get('scene'),slider=get('split');
function move(x){slider.value=x;get('stage').style.setProperty('--cut',x+'%');get('bar').hidden=x==0||x==100}
function show(){
 const p=pairs[choose.selectedIndex];
 get('left').src=p.left;get('right').src=p.right;get('note').textContent=p.note;
 get('a').textContent=p.labels[0];get('b').textContent=p.labels[1];move(50);
}
pairs.forEach(p=>choose.add(new Option(p.name)));
choose.onchange=show;slider.oninput=()=>move(slider.value);
get('a').onclick=()=>move(100);get('b').onclick=()=>move(0);get('both').onclick=()=>move(50);show();
</script></html>"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--capture-filtered", action="store_true")
    parser.add_argument("--stills", default="native", help="subdirectory of unfiltered captures")
    args = parser.parse_args()
    root = args.folder.resolve()
    stills = root / args.stills
    pairs = []
    for key, name in (("snow", "Snow ridges"), ("coast", "Coast"),
                      ("woods", "Woodland"), ("walk", "Forest path")):
        path = root / f"filtered-{key}.png"
        if args.capture_filtered:
            if path.exists():
                raise FileExistsError(path)
            flags = common(key, 1080)
            flags[flags.index("--native-shading-filter") + 1] = "on"
            env = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
            env["FRONTIER_CAPTURE_HITS"] = "1"
            subprocess.run([ROOT / "target/release/frontier", *flags, "--capture", path],
                           env=env, cwd=ROOT, check=True)
        pairs.append(pair(name, stills / f"{key}-1080-0-0.png", path))
    pairs.append(pair("Waterfall", stills / "falls-720-0-0.png", root / "live.png", live=True))
    (root / "review.html").write_text(HTML.replace("PAIRS", json.dumps(pairs)), encoding="utf-8")


if __name__ == "__main__":
    main()
