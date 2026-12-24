"""Pair the random relief maps with reproducible in-engine flyovers."""
import argparse
import csv
import html
import json
import math
import os
from pathlib import Path
import subprocess
import numpy as np
from earth_atlas import ROOT, ZONES


def views(file, counts):
    with np.load(file) as data:
        h, zones = data["height"], data["zone"]
        seed, x, z = map(int, data["pose"])
        uv = data["uv"]
    step = max(1, round(500 / (uv[1] - uv[0])))
    # Compare a kilometre-wide neighbourhood at each possible subject.
    # Avoid the map boundary so we can check the camera approach as well.
    offsets = np.arange(3 * step, len(h) - 3 * step, max(1, step // 2))
    if len(offsets) == 0:
        raise ValueError("Use a finer atlas")
    j, i = np.meshgrid(offsets, offsets, indexing="ij")
    def blocks(field):
        return np.stack([field[j+a, i+b] for a in [-step,0,step] for b in [-step,0,step]])
    sample = blocks(h)
    relief = np.ptp(sample, axis=0)
    land = h[j,i] > 0
    if not land.any():
        yield "sea", [seed, x, z, 220, 70, 16, None]
        return
    median = np.median(relief[land])
    masks = blocks(zones)
    candidates = []
    for zone, name in enumerate(ZONES):
        if not zone:
            continue
        eligible = np.where((zones[j,i] == zone) & land, (masks == zone).sum(axis=0), 0)
        if eligible.max() >= 6:
            candidates.append((counts[name], -eligible.max(), name, eligible))
    choices = [("typical relief", np.where(land, -abs(relief-median), -np.inf), 245),
               ("greatest relief", np.where(land, relief, -np.inf), 600)]
    if candidates:
        _, _, name, eligible = min(candidates, key=lambda a: a[:3])
        counts[name] += 1
        choices.append((name, np.where(eligible>0, eligible - relief/3000., -np.inf), 110))
    for label, quality, lift in choices:
        best = np.unravel_index(quality.argmax(), quality.shape)
        row, col = int(j[best]), int(i[best])
        # Approach over the lower shoulder. Keep the optical axis clear
        # across the intervening samples, including water at the datum.
        distance = lift * 2.3
        t = np.linspace(0, 1, 16)
        trials = []
        for yaw in range(0, 360, 30):
            dx = distance * math.sin(math.radians(yaw))
            dz = distance * math.cos(math.radians(yaw))
            u = np.rint(col - dx*t/(uv[1]-uv[0])).astype(int)
            v = np.rint(row - dz*t/(uv[1]-uv[0])).astype(int)
            path = h[v,u].clip(0)
            eye = max(path[0]+lift, path[-1]+90, np.max(path + 75*t))
            penalty = np.max(path - (path[0]+(eye-path[0])*t))
            trials.append((eye + 4*penalty + 0.04*abs(yaw-90), yaw, eye, dx, dz))
        _, yaw, eye, dx, dz = min(trials)
        pitch = math.degrees(math.atan2(eye - h[row,col], distance))
        yield label, [seed, float(x+uv[col]-dx), float(z+uv[row]-dz), lift, yaw,
                      max(5,min(55,pitch-7)), min(3490,float(eye))]


def launch(row):
    eye = np.array(row["eye"])
    target = eye + 100*np.array(row["direction"])
    xyz = lambda p: ",".join(f"{a:.4f}" for a in p)
    return (f'./tools/play_earth.sh --seed {row["seed"]} --eye {xyz(eye)} '
            f'--target {xyz(target)} --sun-azimuth 298 --sun-elevation 24')


def publish(out, rows):
    with (out/"frames.jsonl").open("w") as f:
        for r in rows:
            print(json.dumps(r), file=f)
    content = ['''<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
    <title>Field flights</title><style>body{margin:3vw auto;max-width:1260px;padding:1em;background:#0f171d;color:#edf4fa;
    font:16px/1.5 system-ui}h1,h2{font-weight:500}article{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(470px,100%),1fr));gap:1em}
    img{width:100%;aspect-ratio:16/9;object-fit:contain}a{color:#a0e5d7}pre{white-space:pre-wrap;overflow-wrap:anywhere;font-size:13px}
    .pair{position:relative;aspect-ratio:16/9}.pair img{position:absolute;inset:0}
    .pair img+img{clip-path:inset(0 calc(100% - var(--split)) 0 0)}
    label{display:flex;gap:1em;font-size:13px}input{flex:1;accent-color:#a0e5d7}
    details{margin-bottom:1em}summary{cursor:pointer;color:#adc6cf}</style>
    <h1>Field flights</h1><p>Unselected regions from the <a href="../index.html">climate atlas</a>.
    The first two views target median and maximum local relief on land.
    A third seeks a climate seen less often in preceding regions. Climate names indicate potential habitats.
    Click an image to enlarge it, or expand the command to visit the same view.</p>''']
    baseline = out.parent/"early/frames.jsonl"
    before = {}
    if baseline.exists() and baseline.parent != out:
        for line in baseline.read_text().splitlines():
            frame = json.loads(line)
            before[frame["slot"]] = frame
    previous = None
    for r in rows:
        if r["region"] != previous:
            if previous:
                content.append('</article>')
            previous = r["region"]
            content.append(f'<h2 id="{previous}">{previous} · seed {r["seed"]}</h2><article><a href="../index.html#{previous}"><img loading="lazy" src="../{previous}.png"></a>')
        image = f'{r["slot"]:03d}.png'
        old = before.get(r["slot"])
        compare = ""
        if old and all(old[k] == r[k] for k in ("seed","eye","direction","fov","far")):
            compare = (f'<img loading="lazy" src="../early/{image}" alt="Earlier view"></a></div>'
                       '<label>Earlier<input type="range" value="0" oninput="this.parentElement.parentElement.style'
                       '.setProperty(\'--split\',this.value+\'%\')">Current</label>')
        else:
            compare = '</a></div>'
        content.append(f'<div style="--split:0%"><div class="pair"><a href="{image}">'
                       f'<img loading="lazy" src="{image}" alt="View {r["slot"]}">{compare}'
                       f'<details><summary>{html.escape(r["label"].title())} · {r["eye"][1]:,.0f} m · Play</summary>'
                       f'<pre>{html.escape(launch(r))}</pre></details></div>')
    (out/"index.html").write_text("".join(content) + '</article>',encoding="utf-8")


def refresh(folder, rows):
    from earth_sample import gallery
    publish(folder/"flights", rows)
    with (folder/"summary.csv").open() as f:
        maps = list(csv.DictReader(f))
    with np.load(folder / (maps[0]["region"] + ".npz")) as data:
        gallery(folder, maps, len(data["height"]) - 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("atlas",type=Path)
    parser.add_argument("--width", type=int,default=960)
    parser.add_argument("--publish-only", action="store_true")
    args = parser.parse_args()
    folder=args.atlas.resolve()
    out=folder/"flights"
    if args.publish_only:
        refresh(folder, [json.loads(s) for s in (out/"frames.jsonl").read_text().splitlines()])
        return
    out.mkdir(exist_ok=True)
    (out/"run.json").write_text(json.dumps(dict(earth=True,sun=[298,24])))
    capture=out/"next.png"
    cmd=["tools/play_highlands.sh","high","--eye","0,900,0","--target","0,300,1000",
         "--width",str(args.width),"--height",str(args.width*9//16),"--capture",str(capture),
         "--sun-azimuth","298","--sun-elevation","24"]
    env={k:v for k,v in os.environ.items() if not k.startswith("FRONTIER_")}
    env.update(FRONTIER_EARTH="1", FRONTIER_FLYOVER_PIPE="1", FRONTIER_HIGHLANDS_SAVE="off")
    rows=[]
    counts=dict.fromkeys(ZONES,0)
    with (out/"capture.log").open("w") as log, subprocess.Popen(
            cmd,cwd=ROOT,env=env,text=True,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log) as game:
        try:
            for path in sorted(folder.glob('region-???.npz')):
                for label, point in views(path,counts):
                    for _ in range(2):
                        print(json.dumps(point),file=game.stdin,flush=True)
                        for line in game.stdout:
                            if line.startswith("FLYOVER "):
                                result=json.loads(line[8:])
                                break
                            log.write(line)
                        else:
                            raise RuntimeError("Capture interrupted. See capture.log")
                        if result["seed"]!=point[0] or result["far"]!=6000:
                            raise RuntimeError("Capture protocol mismatch")
                        if result["captured"]:
                            break
                        point[-1]=None
                    if not result["captured"]:
                        raise RuntimeError(f"Obstructed view in {path}")
                    slot=len(rows)+1
                    capture.replace(out/f"{slot:03}.png")
                    rows.append(dict(**result,region=path.stem,status="ok",label=label,slot=slot,request=point))
                publish(out,rows)
                print(path.stem,len(rows),flush=True)
        finally:
            game.stdin.close()
    if game.returncode:
        raise RuntimeError(f"Renderer exited with {game.returncode}")
    refresh(folder, rows)


if __name__=="__main__":
    main()
