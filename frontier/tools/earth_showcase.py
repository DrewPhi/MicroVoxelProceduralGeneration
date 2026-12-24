"""Local before/after browser for fixed cameras on two procedural Earth builds."""
import argparse
import html
import json
from pathlib import Path
from compare_flyovers import records, launch
from PIL import Image, ImageDraw, ImageFont

PAGE = """<!doctype html><html lang=en><meta charset=utf-8>
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Earth · Field notes</title>
<style>
:root{color-scheme:dark;font:16px/1.5 system-ui;background:#0e1516;color:#e8eeea}
body{margin:4vh auto 12vh;width:min(94%,1400px)}
h1,h2{font:normal clamp(34px,5vw,72px)/1.08 Georgia,serif;letter-spacing:-.04em;margin:1em 0 .25em}
h2{font-size:clamp(28px,4vw,44px);scroll-margin-top:4rem}p{max-width:76ch;color:#b8c7c6}
a,summary{color:#9cddc7;cursor:pointer;text-underline-offset:.22em}nav,header{display:flex;gap:16px;align-items:center}
nav{flex-wrap:wrap}header{background:#0e1516f7;position:sticky;top:0;z-index:1;padding:14px 0}
button{border:0;background:#253332;color:inherit;padding:.65em .9em;border-radius:4px;cursor:pointer}
input{flex:1;min-width:20px;accent-color:#f1cb87}
main,section{display:grid;gap:1.6em 1.2em;grid-template-columns:repeat(auto-fit,minmax(min(100%,480px),1fr))}
.large main,.large section{grid-template-columns:1fr}
figure{margin:0;min-width:0}.photo{position:relative;cursor:ew-resize;touch-action:pan-y}
img,video{width:100%;display:block}.photo img,.field img{aspect-ratio:16/9}.map img{aspect-ratio:1300/770}
.photo img+img{position:absolute;inset:0;clip-path:inset(0 0 0 var(--split))}
.photo:after{position:absolute;content:"";left:var(--split);top:0;width:1px;height:100%;background:#f4dbaf}
figcaption{margin:.5em 0;color:#b8c7c6}b{font-weight:500;color:#fff}
code{user-select:all;overflow-wrap:anywhere;display:block;margin:.7em 0}
</style><body style="--split:31%"><nav><a href="#selected">Field notes</a>
<a href="#films">Flights</a><a href="#tour">New routes</a><a href="#fixed">Original cameras</a><a href="#maps">Relief and climate</a></nav>
<h1>Earth in relief</h1>
<p>Drag across any scene to compare the same location in the two worlds.
The original is on the left. The revised terrain is on the right.
Each pair shares a seed, camera, lens, sun and range. Both use 6.25 cm voxels.</p>
<header><button data-x="100">Before</button><input type="range" value="31" aria-label="Original share">
<button data-x="0">After</button><button id="layout">Resize</button></header>
<script>
const slider=document.querySelector("input")
function split(v){slider.value=v;document.body.style.setProperty("--split",slider.value+"%")}
slider.oninput=()=>split(slider.value)
for(const button of document.querySelectorAll("[data-x]"))button.onclick=()=>split(button.dataset.x)
document.querySelector("#layout").onclick=()=>document.body.classList.toggle("large")
document.addEventListener("pointerdown",e=>{
 const box=e.target.closest(".photo");if(!box)return
 box.setPointerCapture(e.pointerId)
 const move=ev=>{const b=box.getBoundingClientRect();split(100*(ev.clientX-b.left)/b.width)}
 box.onpointermove=move;box.onlostpointercapture=()=>box.onpointermove=null;move(e)
})
</script>"""


def gather(root, source, before, after):
    plan={r["slot"]:r for r in map(json.loads,(root/source/"frames.jsonl").read_text().splitlines())}
    captures=[records(root/folder) for folder in [before,after]]
    a,b=captures
    if a.keys()!=b.keys() or a.keys()!=plan.keys():
        raise ValueError("Survey slots differ")
    manifests=[json.loads((root/p/"run.json").read_text()) for p in [before,after]]
    if any(manifests[0].get(k)!=manifests[1].get(k) for k in ("sun","width","height","earth","spawn")):
        raise ValueError("Capture settings differ")
    items=[]
    for k in sorted(a):
        if any(a[k][key]!=b[k][key] for key in ("seed","eye","direction","fov","far")):
            raise ValueError(f"Camera mismatch at {k}")
        items.append(dict(title=plan[k]["name"].title(),paths=[f'{before}/{a[k]["file"]}',f'{after}/{b[k]["file"]}'],
                          seed=a[k]["seed"],launch=launch(b[k],manifests[1])))
    return items


def card(title,paths,extra="",kind=""):
    labels=("Before","After")
    images="".join(f'<img loading="lazy" draggable="false" src="{path}" alt="{label}">' for path,label in zip(paths,labels))
    full=" · ".join(f'<a href="{path}">{label}</a>' for path,label in zip(paths,labels))
    return f'<figure><div class="photo {kind}">{images}</div><figcaption><b>{html.escape(title)}</b> · {full}</figcaption>{extra}</figure>'


def pair(row):
    return card(row["title"]+" · "+str(row["seed"]),row["paths"],row["launch"])


def contact(root, rows):
    w,h=960,540
    out=Image.new("RGB",(w*2+8,(h+12)*len(rows)+65),"#0e1516")
    draw=ImageDraw.Draw(out)
    font=ImageFont.truetype("DejaVuSans.ttf",28)
    for col,title in enumerate(["BEFORE","AFTER"]):
        draw.text((col*(w+8)+10,14),title,font=font,fill="#e8eeea")
        for j,row in enumerate(rows):
            with Image.open(root/row["paths"][col]) as im:
                out.paste(im.resize((w,h),Image.Resampling.LANCZOS),(col*(w+8),65+j*(h+12)))
    out.save(root/"comparison.jpg",quality=94,subsampling=0)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root",type=Path)
    parser.add_argument("--fixed",nargs=3,required=True)
    parser.add_argument("--tour",nargs=3,required=True)
    parser.add_argument("--wide",nargs=3)
    parser.add_argument("--choices",nargs="+",type=int,help="Indices in fixed then tour")
    parser.add_argument("--maps",nargs=2)
    a=parser.parse_args()
    root=a.root
    fixed,tour=gather(root,*a.fixed),gather(root,*a.tour)
    featured=[(fixed+tour)[i] for i in a.choices or [0,1,2,3]]
    wide=gather(root,*a.wide) if a.wide else []
    contact(root,featured[:4])
    parts=[PAGE,'<h2 id="selected">Field notes</h2>',
           f'<p>{len(fixed)+len(tour)+len(wide)} matched views · <a href="comparison.jpg">Open the contact sheet</a></p>',
           '<main>',*map(pair,featured[:4]),'</main>','<h2 id="films">Flights</h2>',
           '<p>Recorded frame by frame in the game. Playback speed is independent of live frame rate.</p>']
    for name,caption in [("paired","Matched flights · Before on the left, after on the right"),
                         ("journey","A flight through the revised terrain"),
                         ("summits","Mountain passes and coastal cliffs · 24 km")]:
        if (root/(name+".mp4")).exists():
            poster=f' poster="{name}.jpg"' if (root/(name+".jpg")).exists() else ""
            parts.append(f'<p>{caption} · <a href="{name}.mp4">Open film</a></p><video{poster} preload="metadata" controls playsinline src="{name}.mp4"></video>')
    if (root/"field").is_dir():
        parts.append('<h2>On the ground</h2><p>Current build only. Select a scene to open it at full size. Launch commands run from the frontier directory.</p><section>')
        for picture in sorted((root/"field").glob("*.jpg")):
            name=html.escape(picture.stem)
            path='field/'+html.escape(picture.name)
            parts.append(f'<figure class="field"><a href="{path}"><img loading="lazy" alt="{name}" src="{path}"></a>'
                         f'<figcaption><code>./tools/play_earth.sh {name}</code></figcaption></figure>')
        parts.append('</section>')
    if wide:
        parts.extend(['<h2>Across the high ranges · 24 km</h2><main>',*map(pair,wide),'</main>'])
    if len(featured)>4:
        parts.extend(['<h2>Field comparisons · 6 km</h2><main>',*map(pair,featured[4:]),'</main>'])
    parts.extend(['<h2 id="tour">New routes</h2><p>Cameras scouted on the revised relief and replayed in both builds. Habitat names describe survey targets.</p><main>',*map(pair,tour),'</main>',
                  '<h2 id="fixed">Original cameras</h2><p>All original survey sites, including those now underwater or transformed into a different habitat. The labels identify the old routes.</p><main>',*map(pair,fixed),'</main>'])
    if a.maps:
        maps=[sorted(p.name for p in (root/folder).glob("region-???.png")) for folder in a.maps]
        if not maps[0] or maps[0]!=maps[1]:
            raise ValueError("Supply matching maps")
        parts.append('<h2 id="maps">Relief and climate</h2><p>32 km squares at the same spacing and location. Height colours use a shared elevation scale for each pair. Climate colours indicate potential habitat.</p><section>')
        for p in sorted((root/a.maps[0]).glob("region-???.png")):
            paths=[f'{folder}/{p.name}' for folder in a.maps]
            parts.append(card(p.stem.title(),paths,kind="map"))
        parts.append('</section>')
    (root/"index.html").write_text("".join(parts)+"</body></html>")


if __name__=="__main__":
    main()
