"""Local flight album. Link captures in place so videos stay streamable."""
from pathlib import Path
import html
import json
import re
import shutil
import statistics
import subprocess

OUT = Path(__file__).resolve().parents[1]/"output"
F = OUT/"flight-new"


def media(path):
    return html.escape(str(path.relative_to(OUT)), quote=True)


def view(name, title, detail, before=None):
    path = F/(name+".png")
    if not path.exists():
        return ""
    label = html.escape(title)
    item = f'<a href="{media(path)}"><img loading="lazy" src="{media(path)}" alt="{label}"></a>'
    control = ""
    if before is not None and before.exists():
        item += f'<img class="earlier" loading="lazy" src="{media(before)}" alt="Earlier capture">'
        control = """<label>Earlier<input type=range value=15 aria-label="Show earlier capture"
        oninput="this.closest('figure').style.setProperty('--earlier',this.value+'%')">Current</label>"""
    return f'<figure><h3>{label}</h3><div>{item}</div>{control}<p>{detail}</p></figure>'


def video(name, title):
    path = F/(name+".mp4")
    if not path.exists():
        return ""
    poster = F/(name+".poster.jpg")
    if shutil.which("ffmpeg") and (not poster.exists() or poster.stat().st_mtime < path.stat().st_mtime):
        subprocess.run(["ffmpeg","-loglevel","error","-y","-ss","1.0","-i",str(path),"-frames:v","1",
                        "-vf","scale=1280:-2","-q:v","2",str(poster)], check=True)
    preview = f' poster="{media(poster)}"' if poster.exists() else ""
    return f'<h3>{title}</h3><video controls playsinline preload="none"{preview} src="{media(path)}"></video>'


def album():
    page = '''<!doctype html><html lang=en><meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>Earth in flight · Frontier</title>
    <style>
    body{background:#0c1418;color:#edf4f1;font:16px/1.5 system-ui;margin:0 auto;width:min(94%,1120px);padding:5vh 0 10vh}
    table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums}td,th{padding:.6em 0;text-align:right;border-bottom:1px solid #304047}td:first-child,th:first-child{text-align:left}
    code{display:block;overflow-wrap:anywhere;color:#99e4cc;user-select:all;margin:.7em 0}summary{cursor:pointer}
    section{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,420px),1fr));gap:1.2em}
    section img{aspect-ratio:16/9;object-fit:cover;object-position:50% 73%;margin-bottom:.6em}
    section a{text-decoration:none}section small{display:block}
    nav{display:flex;gap:1.2em;flex-wrap:wrap}a{color:#99e4cc;text-underline-offset:.25em}
    h1,h2,h3{font-weight:520;line-height:1.1;letter-spacing:-.035em}h1{font-size:clamp(38px,7vw,80px);margin:1em 0 .2em}
    h2{font-size:clamp(28px,4vw,42px);margin-top:2em}h3{font-size:22px;margin:2em 0 .65em}
    p,small{color:#afc4ca;max-width:74ch}small{font-variant-numeric:tabular-nums}
    img,video{width:100%;display:block}figure{margin:0;--earlier:15%}figure div{position:relative}
    .earlier{position:absolute;inset:0;pointer-events:none;clip-path:inset(0 calc(100% - var(--earlier)) 0 0)}
    label{display:flex;align-items:center;gap:1em;margin-top:.5em}input{flex:1;cursor:ew-resize;accent-color:#99e4cc}
    </style><nav><a href="#orbit">360°</a><a href="#limb">Horizon</a><a href="#flowers">Woodland</a>
    <a href="random-atlas/index.html">32 regional maps</a>
    <a href="random-atlas/flights/index.html">96 flight views</a></nav>
    <h1>Earth in flight</h1><small>Frontier &nbsp; / &nbsp; Native 6.25 cm voxels</small>
    <p>Each flight uses native terrain hits. The videos play back at 30 fps from
    individually rendered frames. Click a still for its original resolution.</p>'''
    if (F/"highlights.mp4").exists():
        size = (F/"highlights.mp4").stat().st_size / 1e6
        page += f'<p><a href="flight-new/highlights.mp4">Watch the 53-second highlights</a> · 720p · {size:.0f} MB</p>'
    if (OUT/"random-atlas/region-027.html").exists():
        page += '<p><a href="random-atlas/region-027.html">Choose any map location and aim your camera</a></p>'
    page += """<details><summary>Explore in the game</summary>
    <p>Run one of these commands from the frontier directory. The plane starts on the runway.
    These interactive views use the flat game world. The curved panoramas below were rendered offline.</p>
    <code>./tools/play_sr71.sh --capture-far 24000 --width 960 --height 540</code>
    <code>./tools/play_earth.sh flowers</code>
    <code>./tools/play_earth.sh understory</code>
    <code>./tools/play_earth.sh treetops</code>
    <code>./tools/play_earth.sh waterfall --seed 44</code>
    </details>"""
    table = []
    for name, distance in [('summit',24),('summit',64),('cockpit',64)]:
        path = F/f'petals-{name}-{distance}000.log'
        if not path.exists():
            continue
        frames = [float(ms) for ms in re.findall(r'visibility frame=\d+ ms=([\d.]+)',path.read_text())]
        if len(frames) > 1:
            table.append(f'<tr><td>{name.title()} · {distance} km</td><td>{frames[0]/1000:.2f} s</td>'
                         f'<td>{statistics.median(frames[1:]):.1f} ms</td><td>{max(frames[1:]):.1f} ms</td></tr>')
    if table:
        page += """<details><summary>Measured performance on the Radeon 760M</summary>
        <p>Moving SR-71 cameras at 960 × 540 with a 2 GiB terrain cache, advancing 24 m per frame.
        The first frame includes loading. The remaining 17 measure terrain visibility, including
        uploads and GPU completion. Physics, aircraft drawing and postprocessing add time.</p>
        <table><tr><th>Flat world</th><th>First</th><th>Median</th><th>Slowest warm</th></tr>"""
        page += ''.join(table)+'</table></details>'
    if (F/'ascend.mp4').exists():
        page += video('ascend','From the flower heads to the valley')
        page += '<p>One uninterrupted 1,450 m climb above the same patch of flowers. The camera backs away and turns through 65° with a fixed 54° vertical field of view.</p>'
    page += video('coastal','Above the coastal ranges')
    if (F/'coastal.mp4').exists():
        page += '<p>One continuous descent from 16.5 to 3.8 km, with an 80 km slant range. Both upper corners of the frame stay within reach of the terrain or sea.</p>'
    page += '<h2 id="orbit">All bearings</h2><p>Drag to turn, scroll to zoom, or jump to the farthest hit.</p><section>'
    for name in ("stratosphere","lookout","wildflowers","woodland"):
        folder = F / name
        if not (folder / 'index.html').exists():
            continue
        config = json.loads((folder/'camera.json').read_text())
        km = config["eye"][1]/1000
        best = max(json.loads((folder/f'{k}.json').read_text())['longest'] for k in range(6))
        title = {"wildflowers":"in the wildflowers", "woodland":"in the woodland"}.get(name,f"at {km:g} km altitude")
        face = 1 if "flat_range" in config else 2
        page += f'<a href="flight-new/{name}/index.html"><img loading="lazy" src="flight-new/{name}/{face}.png" alt="">Explore 360° {title}<small>Farthest hit {best/1000:,.3f} km</small></a>'
    page += '</section>'
    for name,title in [('skyline','The high ranges from 24 km'), ('inlet','Snowfields and inlets from 8.2 km'),
                       ('rainforest','Across the coastal basin from 4.1 km')]:
        if (F/(name+'.html')).exists():
            detail = 'A 2560 × 1080 sightline survey to the curved horizon.'
            if name == 'rainforest':
                detail = 'All 2,200,341 surface hits in this view are beyond the original 6 km range. The farthest mountain is 353.4 km away.'
            page += view(name,title,detail)
            page += f'<nav><a href="flight-new/{name}.html">Measure a sightline</a><a href="flight-new/{name}.range.png">Open the distance map</a></nav>'
    page += video('land-latest' if (F/'land-latest.mp4').exists() else 'land-wide','Across the provinces')
    page += '<h2 id="limb">Beyond the sea horizon</h2>'
    limb = next((n for n in ('limb-final','limb-clear') if (F/(n+'.html')).exists()),'limb')
    if (F/(limb+'.png')).exists():
        meta = json.loads((F/(limb+'.capture.json')).read_text())
        log = (F/(limb+'.log')).read_text()
        match = re.search(r'pages=(\d+) skipped=(\d+) built=(\d+).*elapsed_ms=([\d.]+)',log)
        if match:
            pages, skipped, built, ms = match.groups()
            page += f'<p>The {meta["width"]} × {meta["height"]} horizon frame took {float(ms)/60000:.1f} minutes from cold on the Radeon 760M. It built {int(built):,} pages and skipped {int(skipped):,} of the {int(pages):,} candidates. This is an offline capture.</p>'
    page += view(limb,'SR-71 at 24 km','The earlier cockpit view stops at 6 km. The curved survey follows each sightline up to 800 km through the same native terrain.',OUT/'sr71-survey/before3.png')
    page += view(limb+'.range','Where each ray landed','Slant distance to the centre of the first visible terrain or water voxel before the cockpit is drawn. Dark sky pixels missed the world.')
    if (F/(limb+'.html')).exists():
        page += f'<a href="flight-new/{limb}.html">Find the most distant visible voxel</a>'
    destinations = [("limb-final","Cockpit"),("rainforest","Coastal basin"),("skyline","High ranges"),("inlet","Inlets")]
    if all((F/(n+'-close.png')).exists() for n,_ in destinations):
        page += '<h2>Visit the farthest peaks</h2><p>Each flight starts 280 m above and 225 m back from the most distant hit in one of the curved views. These are fresh local game captures. Select any other point in a range finder to get its launch command.</p><section>'
        for name,title in destinations:
            command = html.escape((F/(name+'.visit.txt')).read_text().strip())
            page += f'<div><a href="flight-new/{name}-close.png"><img loading="lazy" src="flight-new/{name}-close.png" alt="{title}">{title}</a> · <a href="flight-new/{name}.html">Original sightline</a><details><summary>Visit in game</summary><code>{command}</code></details></div>'
        page += '</section>'
    page += view('ridge64','Summit approach at 7.8 km','The same seed and chase camera with 6 km and 64 km reach.',OUT/'sr71-survey/before0.png')
    page += '<a href="sr71-survey/index.html">Compare flat flight ranges</a>'
    page += video('crossing-latest' if (F/'crossing-latest.mp4').exists() else 'crossing','A flight over the folded ranges')
    page += '<h2 id="flowers">At canopy height</h2>'
    page += video('stands','Six matched flights')
    if (F/'stands.mp4').exists():
        page += '<p>Earlier build on the left, current build on the right. The two cameras follow the same path and use the same lens, sunlight and 6 km range.</p>'
    page += video('canopy-new' if (F/'canopy-new.mp4').exists() else 'canopy','Following the treetops')
    page += view('canopy-new','The conifer glen','The same flight at 13 seconds before and after growing irregular, forked conifers.',F/'canopy.png')
    page += view('meadow-final','Colour in the clearings','Every flower head here is a native voxel. The slider compares the earlier ground colour with the new colonies.',OUT/'flora'/'before-aerial.png')
    page += video('spikes' if (F/'spikes.mp4').exists() else 'flowers-latest' if (F/'flowers-latest.mp4').exists() else 'flowers-wide','Meadow and forest floor')
    page += video('splash','The spring at the woodland edge')
    page += view('splash','Water at a forest ledge','Seed 44. The local watershed supplies the moving sheet of water.')
    page += '<p>The high-altitude panoramas and longer mountain flights predate the final meadow pass. The treetops, meadow film and 96 regional views use the latest planting rules.</p>'
    page += '<p><a href="flora/index.html">Compare native vegetation</a> · <a href="flora/stands/index.html">Explore the canopy maps</a></p></html>'
    (OUT/"earth-flight.html").write_text(page, encoding='utf-8')


if __name__ == "__main__":
    album()
