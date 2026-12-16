"""Render the cut, fall, and settled bed from an exported native river checkpoint."""
import argparse
import base64
import json
import os
from pathlib import Path
import shutil
import subprocess

from PIL import Image, ImageChops

from phase0 import ROOT, common, digest, require


def gallery(out, summary):
    """Write a self-contained, native-resolution inspection page."""
    images = {name: base64.b64encode((out / f"{name}.png").read_bytes()).decode()
              for name in summary["runs"]}
    page = """<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>MicroVoxel 6.3 · Native image review</title>
<style>
body{margin:0 auto;padding:26px;max-width:1280px;background:#101716;color:#e7efeb;
font:16px/1.45 system-ui,sans-serif} h1{font-size:25px;margin:0} p{color:#b5c6bd}
nav{display:flex;flex-wrap:wrap;gap:6px} button{font:inherit;color:inherit;background:#26332e;
padding:7px 12px;border:1px solid #42534a;border-radius:5px;cursor:pointer}
button[aria-pressed=true]{background:#c8eaad;color:#152116}figure{margin:16px 0;overflow:auto}
img{display:block;width:100%;height:auto} img.native{width:1280px} label{align-self:center;margin-left:auto}
</style>
<h1>MicroVoxel 6.3 · Native image review</h1>
<p>Each comparison uses the same camera and simulation time. Hold the picture or the space bar to see the original. The rock sequence shows a small test block at a river inlet.</p>
<nav>
<button data-frame="rock-release">Release</button><button data-frame="rock-drop">Falling</button>
<button data-frame="rock">Settled</button><button data-frame="rock-cut">Fresh rock</button>
<button data-frame="woods-canopy">Canopy light</button><button data-frame="falls-spray">Spray</button>
<label><input type="checkbox" id="zoom"> Native pixels</label>
</nav>
<figure><img id="still" alt="Native game capture" draggable="false"></figure><p id="caption"></p>
<script>
const images=IMAGES, runs=RUNS;
const pic=document.querySelector('#still'), caption=document.querySelector('#caption');
let selection='rock-cut';
function show(original){
  const key=original && runs[selection].option ? selection.split('-')[0] : selection;
  const run=runs[key];
  pic.src='data:image/png;base64,'+images[key];
  caption.textContent=(run.option ? run.option+' · '+run.pixels_changed.toLocaleString()+' pixels changed · '+(run.hits?'terrain hits identical':'saved simulation identical') : 'Default shading')+' · 1280 × 720'+(run.frames?' · frame '+run.frames:'');
  for(const b of document.querySelectorAll('button'))b.setAttribute('aria-pressed',b.dataset.frame===selection);
}
for(const b of document.querySelectorAll('button')) b.onclick=()=>{selection=b.dataset.frame;show(false)};
document.querySelector('#zoom').onchange=e=>pic.classList.toggle('native',e.target.checked);
pic.onpointerdown=e=>{pic.setPointerCapture(e.pointerId);show(true)};
pic.onpointerup=pic.onpointercancel=()=>show(false);
window.onkeydown=e=>{if(e.code==='Space' && !e.repeat){e.preventDefault();show(true)}};
window.onkeyup=e=>{if(e.code==='Space')show(false)};
window.onblur=()=>show(false);
show(false);
</script>"""
    (out / "review.html").write_text(page.replace("RUNS", json.dumps(summary["runs"]))
                                     .replace("IMAGES", json.dumps(images)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/frontier")
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    clean = {k: v for k, v in os.environ.items() if not k.startswith("FRONTIER_")}
    summary = {"binary": digest(args.binary), "fixture": digest(args.fixture), "runs": {}}

    def render(name, scene, frames, option=None):
        print(name, flush=True)
        flags = common(scene, 720)
        path = out / name
        env = dict(clean)
        if option:
            env[option] = "1"
        if frames:
            if name.startswith("rock"):
                flags[flags.index("--eye") + 1] = "1845.36,160.94,3639.07"
                flags[flags.index("--target") + 1] = "1844.53,159.79,3639.84"
            slot = path.with_suffix(".bin")
            shutil.copyfile(args.fixture, slot)
            env.update(FRONTIER_FIXED_REPLAY="1", FRONTIER_WORLD_SAVE=str(slot),
                       FRONTIER_WATER_ANCHORS="1850.48,151.05,3660.75")
            flags.extend(["--benchmark-input-lock", "--uncapped", "--warmup", "0",
                          "--route", "static", "--route-clock", "frame", "--route-step",
                          "0.016666667", "--frames", str(frames), "--report",
                          path.with_suffix(".json"), "--capture-on-exit", path.with_suffix(".png")])
        else:
            env["FRONTIER_CAPTURE_HITS"] = "1"
            flags.extend(["--capture", path.with_suffix(".png")])
        with path.with_suffix(".log").open("w") as log:
            subprocess.run([args.binary.resolve(), *flags], cwd=ROOT, env=env,
                           check=True, stdout=log, stderr=log)
        record = {"frames": frames, "option": option,
                  "png": digest(path.with_suffix(".png")),
                  "linear": digest(path.with_suffix(".linear_rgb.f32"))}
        if frames:
            report = json.loads(path.with_suffix(".json").read_text())
            require(report["fixed_replay"] and not report["benchmark_failed"]
                    and not report["benchmark_interrupted"], "incomplete fixed replay")
            record["simulation"] = digest(slot)
        else:
            record["hits"] = digest(path.with_suffix(".hits.bin"))
        summary["runs"][name] = record
        if option:
            baseline = name.split("-")[0]
            original = summary["runs"][baseline]
            key = "simulation" if frames else "hits"
            require(record[key] == original[key], f"{name} changed {key}")
            with Image.open(out / f"{baseline}.png") as a, Image.open(path.with_suffix(".png")) as b:
                diff = ImageChops.difference(a.convert("RGB"), b.convert("RGB"))
                changed = ImageChops.lighter(diff.getchannel(0), ImageChops.lighter(diff.getchannel(1), diff.getchannel(2)))
                record["pixels_changed"] = changed.width * changed.height - changed.histogram()[0]
                print(record["pixels_changed"], "pixels changed", flush=True)
        (out / "review.json").write_text(json.dumps(summary, indent=2) + "\n")

    render("rock", "falls", 60)
    render("rock-cut", "falls", 60, "FRONTIER_CUT_LIGHT")
    render("rock-release", "falls", 1)
    render("rock-drop", "falls", 6)
    render("woods", "woods", 0)
    render("woods-canopy", "woods", 0, "FRONTIER_CANOPY_LIGHT")
    render("falls", "falls", 330)
    render("falls-spray", "falls", 330, "FRONTIER_BACKLIT_SPRAY")
    gallery(out, summary)


if __name__ == "__main__":
    main()
