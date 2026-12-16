"""Bundle the actual game recordings, stills and comparison page for offline inspection."""
import argparse
import json
from pathlib import Path
import shutil
import zipfile

from phase0 import digest, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--clip", nargs=3, action="append", metavar=("FILE", "LABEL", "NOTE"),
                        required=True, help="path relative to the input folder, title, viewing note")
    parser.add_argument("--gallery", required=True)
    parser.add_argument("--stills", required=True)
    args = parser.parse_args()
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    shots = []
    for i, (file, label, note) in enumerate(args.clip):
        src = args.folder / file
        info = json.loads((src.parent / "frames.json").read_text())
        fps = 8 if src.name == "slow.mp4" else info["fps"]
        name = f"{i+1:02}-{src.stem}.mp4"
        shutil.copyfile(src, out / name)
        shutil.copyfile(src.parent / "frames.json", out / f"{i+1:02}-frames.json")
        shots.append(dict(file=name, title=label, note=note, fps=fps, frames=len(info["frames"]),
                          original=info["fps"], options=info.get("switches", []), sha256=digest(src)))
    shutil.copyfile(args.folder / args.gallery / "review.html", out / "lighting.html")
    for scene in ("snow", "coast", "woods", "walk", "spawn", "falls"):
        shutil.copyfile(args.folder / args.stills / f"{scene}-1080-0-0.png", out / f"{scene}.png")
    (out / "films.json").write_text(json.dumps(shots, indent=2) + "\n")
    page = """<!doctype html>
<html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>MicroVoxel 6.3 · Field recordings</title>
<style>
*{box-sizing:border-box}body{margin:0 auto;padding:clamp(12px,3vw,40px);max-width:1420px;
font:16px/1.45 system-ui,sans-serif;background:#111915;color:#eef2ee}
small,a{color:#bde4ba}header,nav,footer,section{display:flex;align-items:center;gap:9px;flex-wrap:wrap}
header{justify-content:space-between}h1{font-size:clamp(24px,4vw,35px);margin:0}
p{color:#c9d1cb}button{font:inherit;border:1px solid #42574b;background:#24342a;color:inherit;
padding:7px 12px;border-radius:5px;cursor:pointer}button[aria-pressed=true]{background:#daefb7;color:#153020}
video{display:block;background:#080c0a;width:100%;margin:16px 0;max-height:74vh}
section span{margin-left:auto;color:#bbd2bd;font-variant-numeric:tabular-nums}
footer{border-top:1px solid #32463a;padding-top:16px;margin-top:26px}footer a{padding:5px}
</style>
<header><h1>MicroVoxel 6.3</h1><a href="lighting.html">Compare lighting at native resolution ↗</a></header>
<p>Recorded at 1280 × 720 with a 6 km view and 6.25 cm voxels. Playback follows the simulation clock.
Frame capture slows the game, so playback speed is independent of measured GPU performance.</p>
<nav aria-label="Choose a recording"></nav>
<video controls muted loop playsinline></video>
<section><button id="prev" aria-label="Previous frame">←</button><button id="next" aria-label="Next frame">→</button>
<small>Pause and step through the impact</small><span></span></section>
<p id="note"></p><small id="options"></small>
<footer>1080p reference stills &nbsp;
<a href="snow.png">Ridges</a><a href="coast.png">Coast</a><a href="woods.png">Woods</a>
<a href="walk.png">Walking</a><a href="spawn.png">Spawn</a><a href="falls.png">River</a></footer>
<script>
const shots=SHOTS;
const el=q=>document.querySelector(q), movie=el('video');
let current=0;
function display(i){
  current=i;
  const s=shots[i];
  movie.src=s.file;
  el('#note').textContent=s.note;
  el('#options').textContent=s.options.length?s.options.join(' · '):'Default shading and physics';
  [...el('nav').children].forEach((b,k)=>b.setAttribute('aria-pressed',k===i));
  movie.play().catch(()=>{});
}
for(const [i,s] of shots.entries()){
  const b=document.createElement('button');b.textContent=s.title;b.onclick=()=>display(i);el('nav').append(b);
}
function step(n){
  movie.pause();
  const s=shots[current],k=Math.floor(movie.currentTime*s.fps+0.0001);
  movie.currentTime=(Math.max(0,Math.min(s.frames-1,k+n))+.01)/s.fps;
}
function clock(){
  const s=shots[current],k=Math.min(s.frames-1,Math.floor(movie.currentTime*s.fps+.0001));
  el('section span').textContent='Frame '+(k+1)+' / '+s.frames+' · '+(k/s.original).toFixed(3)+' s simulated';
  requestAnimationFrame(clock);
}
el('#prev').onclick=()=>step(-1);el('#next').onclick=()=>step(1);
window.onkeydown=e=>{if(e.key==='ArrowLeft'||e.key==='ArrowRight'){e.preventDefault();step(e.key==='ArrowLeft'?-1:1)}};
display(0);clock();
</script></html>
"""
    (out / "index.html").write_text(page.replace("SHOTS", json.dumps(shots).replace("<", r"\u003c")))
    with zipfile.ZipFile(out.with_name(out.name + ".zip"), "x", compression=zipfile.ZIP_DEFLATED,
                         compresslevel=2) as bundle:
        for p in sorted(out.iterdir()):
            bundle.write(p, arcname=p.name)
    with zipfile.ZipFile(out.with_name(out.name + ".zip")) as bundle:
        require(bundle.testzip() is None, "archive validation failed")
    print(out / "index.html")


if __name__ == "__main__":
    main()
