"""Sample unselected 32 km regions and report area-weighted climate and relief."""
import argparse
import csv
import json
from pathlib import Path
import random
import numpy as np
from earth_atlas import ROOT, ZONES, sample, plot


def describe(path, data):
    # Left corners count each area once. The extra edge closes slope stencils.
    h = data["height"]
    z = data["zone"][:-1, :-1]
    land = h[:-1, :-1] > 0
    dy, dx = np.gradient(h, 32000 / (len(h)-1))
    slope = np.degrees(np.arctan(np.hypot(dy, dx)))[:-1, :-1]
    counts = np.bincount(z.ravel(), minlength=len(ZONES))
    return dict(region=path.stem, seed=data["pose"][0], x=data["pose"][1], z=data["pose"][2],
                min_m=h.min(), max_m=h.max(), land=land.sum(),
                gentle=((slope < 5) & land).sum(), rugged=((slope > 30) & land).sum(),
                lowland=((h[:-1, :-1] < 200) & land).sum(), **dict(zip(ZONES, counts)))



def gallery(directory, rows, intervals):
    """Publish each finished region immediately, including during resumed surveys."""
    def total(key):
        return sum(int(r[key]) for r in rows)

    area = intervals ** 2
    land = total("land")
    terrestrial = [name for name in ZONES if name != "marine"]
    bands = "".join(
        f'<div><i style="background:{ZONES[name]}"></i>{name} '
        f'<b>{100*total(name)/max(1, land):.1f}%</b></div>'
        for name in sorted(terrestrial, key=total, reverse=True))
    cards = []
    flights = (directory/"flights/index.html").exists()
    for row in rows:
        name = row["region"]
        share = 100*int(row["land"])/area
        gentle = 100*int(row["gentle"])/max(1, int(row["land"]))
        link = f' · <a href="flights/index.html#{name}">Fly here</a>' if flights else ""
        if (directory/f"{name}.html").exists():
            link += f' · <a href="{name}.html">Choose a spawn</a>'
        cards.append(f'''<article id="{name}"><a href="{name}.png"><img alt="{name} relief and vegetation"
            loading="lazy" src="{name}.png"></a>
            <p>{share:.1f}% land · {gentle:.1f}% of land below 5° ·
            highest sample {float(row["max_m"]):,.0f} m · <a href="{name}.npz">Data</a>{link}</p></article>''')
    page = f'''<!doctype html><meta charset=utf-8>
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>Earth survey · Frontier</title>
    <style>body{{background:#0c131a;color:#dfecef;font:16px/1.5 system-ui;margin:4vw auto;width:min(96%,1280px)}}
    h1{{font-weight:500;letter-spacing:-.04em}}p{{max-width:75ch;color:#b4cbd9}}
    section{{display:grid;grid-template-columns:repeat(auto-fit,minmax(215px,1fr));gap:.6em 2em;margin:2em 0}}
    i{{display:inline-block;width:.8em;height:.8em;margin-right:.6em}}b{{float:right}}
    article:target{{outline:2px solid #88d8ce}}article{{background:#131b23;margin:2em 0;padding-bottom:1em}}article p{{margin:auto;text-align:center}}
    a{{color:#88d8ce}}img{{width:100%;height:auto;aspect-ratio:1300/770}}</style>
    <h1>{1024*len(rows):,} km² across {len(rows)} random regions</h1>
    <p>Each map spans 32 km in both directions. Spacing is {32000/intervals:g} m.
    Land covers {100*land/(area*len(rows)):.1f}% of this sample.
    Of that land, {100*total("gentle")/max(1,land):.1f}% slopes less than 5° and
    {100*total("rugged")/max(1,land):.1f}% exceeds 30°. Slopes use the survey grid.
    Relief colours scale to each map’s local maximum.</p>
    <p>Potential climate zones as a share of land. Actual plants also depend on
    slope, soil and local competition. Click any map for full size.</p>
    <section>{bands}</section><a href="summary.csv">Counts</a> ·
    <a href="survey.json">Sampling positions</a>{''.join(cards)}'''
    tmp = directory/"index.tmp"
    tmp.write_text(page, encoding="utf-8")
    tmp.replace(directory/"index.html")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--seed", type=int, default=240668)
    p.add_argument("--count", type=int, default=32)
    p.add_argument("--intervals", type=int, default=320)
    p.add_argument("--out", type=Path, default=ROOT/"output/random-atlas")
    p.add_argument("--binary", type=Path, default=ROOT/"target/release/examples/climate_survey")
    args=p.parse_args()
    if min(args.count, args.intervals)<1:
        p.error("positive count and interval count required")
    randomizer=random.Random(args.seed)
    args.out.mkdir(exist_ok=True, parents=True)
    points=[[randomizer.getrandbits(32),randomizer.randint(-80000,80000),
             randomizer.randint(-80000,80000)] for _ in range(args.count)]
    spec=dict(points=points, intervals=args.intervals, binary=str(args.binary.resolve()))
    manifest=args.out/"survey.json"
    if manifest.exists() and json.loads(manifest.read_text())!=spec:
        p.error("use a separate output directory for a different sample")
    manifest.write_text(json.dumps(spec,indent=2))
    rows=[]
    for index, point in enumerate(points):
        file=args.out/f"region-{index:03d}.npz"
        if not file.exists():
            data=sample(args.binary,point,args.intervals)
            temp=file.with_suffix(".partial.npz")
            np.savez_compressed(temp,**data)
            temp.replace(file)
        with np.load(file) as data:
            if not file.with_suffix(".png").exists():
                plot(data,file.with_suffix(".png"))
            rows.append(describe(file,data))
        with (args.out/"summary.csv").open("w") as f:
            w=csv.DictWriter(f, fieldnames=rows[0].keys())
            w.writeheader()
            w.writerows(rows)
        gallery(args.out, rows, args.intervals)
    total=len(rows)*args.intervals**2
    print("Total km²",1024*len(rows))
    for key in ["land","gentle","rugged","lowland",*ZONES]:
        print(key,round(100*sum(int(r[key]) for r in rows)/total,3),"% of sample")


if __name__=="__main__":
    main()
