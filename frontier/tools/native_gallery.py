"""Bundle paired launcher captures into portable, self-contained HTML."""
import argparse
import base64
import html
from pathlib import Path
import re

ROOT=Path(__file__).resolve().parents[1]
OUTPUT=ROOT/"output"


def uri(path):
    return "data:image/png;base64," + base64.b64encode(path.read_bytes()).decode()


def gallery(path, title, caption, pairs):
    head="""<!doctype html><html lang="en"><meta charset=utf-8>
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <style>body{margin:4vw auto;width:min(95%,1120px);background:#0e151b;color:#f5f5ef;font:16px/1.6 system-ui}
    h1,h2{font-weight:500;letter-spacing:-.03em}p{max-width:76ch;color:#b4c8cf}
    figure{position:relative;margin:0;aspect-ratio:16/9}
    img{display:block;position:absolute;width:100%;inset:0}
    img+img{clip-path:inset(0 calc(100% - var(--cut)) 0 0)}
    input{width:100%;accent-color:#97d2c9;cursor:ew-resize}
    figure:after{content:'';position:absolute;left:var(--cut);height:100%;width:1px;background:white}
    section{margin:3em 0}figcaption{display:flex;justify-content:space-between;color:#b4c8cf}
    a{color:#9edfd1}</style>"""
    with path.open("w",encoding="utf-8") as out:
        print(head,f'<title>{title}</title><h1>{title}</h1><p>{caption}</p>',file=out)
        for name, description, old, new, label in pairs:
            print(f'''<section style="--cut:27%"><h2>{html.escape(name)}</h2>
            <p>{html.escape(description)}</p>
            <figure><img loading="lazy" src="{uri(new)}" alt="{name} after">
            <img loading="lazy" src="{uri(old)}" alt="{name} before"></figure>
            <input type="range" value="27" aria-label="Show more of the original {name}"
            oninput="this.parentElement.style.setProperty('--cut',this.value+'%')">
            <figcaption><span>Before</span><span>{label}</span></figcaption></section>''',file=out)
        print('</html>',file=out)


def plants(folder):
    base=OUTPUT/"flora"
    data=(base/(folder+".log")).read_text().splitlines()
    names="meadow bloom poppy lupine swath aerial forest autumn river".split()
    for name in names:
        i=next(i for i,x in enumerate(data) if x.endswith("/"+name))
        n,m=map(int,re.search(r'shoots=(\d+) flowers=(\d+)',data[i+1]).groups())
        yield (name.title(),f'{n:,} rays hit shoots, including {m:,} on petals.',
               base/f"before-{name}.png",base/folder/f"{name}.png","With native shoots")


def flight(folder):
    base=OUTPUT/"sr71-survey"
    for i,(name,pose,range_m) in enumerate([
        ("Summit approach","7.8 km · Chase",64000),
        ("Mountain coast","9 km · Cockpit",64000),
        ("High-altitude descent","24 km · Chase",128000),
        ("Level flight","24 km · Cockpit · Earlier canopy build",554000)]):
        key = ("summit", "cockpit", "cruise", "level554")[i]
        capture = folder/f"petals-{key}-{range_m}.png"
        if not capture.exists():
            capture = folder/f"{key}.png"
        yield name,pose,base/f'before{i}.png',capture,f'{range_m//1000} km range'



if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--plants")
    p.add_argument("--flights",type=Path)
    args=p.parse_args()
    if args.plants:
        gallery(OUTPUT/"flora/index.html","Earth · Native vegetation",
                'Drag the slider below each frame to compare the same 6 km camera. '
                'Counts are screen pixels in a 960 × 540 image. Trees use a separate atlas. '
                '<a href="../random-atlas/flights/index.html">Visit the random survey</a>.',
                plants(args.plants))
    if args.flights:
        gallery(OUTPUT/"sr71-survey/index.html","Earth · SR-71",
                'The original 6 km range is on the left. The right side uses native paged terrain. '
                'These views use the flat game world. The longest is an offline capture. '
                '<a href="../earth-flight.html#limb">View the separate curvature study</a>.',
                flight(args.flights))
