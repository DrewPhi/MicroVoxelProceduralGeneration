"""Make a portable slider gallery. Refuse mismatched cameras or dropped views."""
import argparse
import base64
import html
import json
from pathlib import Path


def records(folder):
    rows = [json.loads(line) for line in (folder / "frames.jsonl").read_text().splitlines()]
    ok = {r["slot"]: r for r in rows if r["status"] == "ok"}
    if len(ok) != json.loads((folder / "run.json").read_text())["requested"]:
        raise ValueError(f"Incomplete capture in {folder}")
    return ok


def link(folder, row):
    path = folder / row["file"]
    kind = {"jpg": "jpeg", "png": "png"}[path.suffix[1:]]
    return f"data:image/{kind};base64," + base64.b64encode(path.read_bytes()).decode()


def launch(row, settings):
    if not settings.get("earth") or settings.get("spawn"):
        return ""
    eye = row["eye"]
    target = [x + 100*d for x, d in zip(eye, row["direction"])]
    def coords(values):
        return ",".join(f"{x:.6f}" for x in values)
    cmd = f'./tools/play_earth.sh --seed {int(row["seed"])} --eye {coords(eye)} --target {coords(target)}'
    if row.get("far",6000) != 6000:
        cmd += f' --capture-far {int(row["far"])}'
    if settings.get("sun"):
        az, el = settings["sun"]
        cmd += f" --sun-azimuth {az:g} --sun-elevation {el:g}"
    return ('<details><summary>Fly here</summary>'
            f'<code>{html.escape(cmd)}</code></details>')


def compare(out, title, panels):
    with out.open("w") as page:
        page.write("""<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<style>
*{box-sizing:border-box}body{margin:auto;background:#0b1519;color:#f5f4ed;max-width:1600px;
font:16px system-ui;padding:0 3vw 10vh}header{position:sticky;top:0;background:#0b1519ef;
padding:12px 0;z-index:2;display:flex;gap:.9em;align-items:center}
input{flex:1;min-width:40px;accent-color:#e4c68b}h1{font:clamp(26px,5vw,58px) Georgia,serif;margin-bottom:10px}
h2{margin:2em 0 .8em;font-weight:500}main{display:grid;gap:22px;grid-template-columns:repeat(auto-fit,minmax(min(520px,100%),1fr))}
figure{margin:0}figure>div{position:relative;aspect-ratio:16/9}img{width:100%;display:block}
img+img{position:absolute;inset:0;clip-path:inset(0 var(--clip,0%) 0 0)}
figcaption{padding:.6em 0;color:#abbdc3;font-size:13px}
summary{color:#e4c68b;cursor:pointer;padding:.25em 0}
code{display:block;user-select:all;background:#17272c;overflow-wrap:anywhere;
padding:.8em;margin-top:.4em;line-height:1.7}figure{min-width:0}
button{background:#23373c;border:0;color:inherit;padding:.6em;cursor:pointer;border-radius:5px}
.large main{display:block}.large figure{margin:0 auto 2em;max-width:1280px}
</style>""")
        page.write(f"<title>{html.escape(title)}</title><body><h1>{html.escape(title)}</h1>")
        page.write("""<header><button onclick="set(0)">Before</button>
<input aria-label="Share of new view" type="range" min="0" max="100" value="100" oninput="set(value)">
<button onclick="set(100)">After</button>
<button onclick="document.body.classList.toggle('large')">Resize</button></header>
<script>function set(v){document.querySelector('input').value=v;document.body.style.setProperty('--clip',(100-v)+'%')}</script>""")
        for label, before, after in panels:
            settings = [json.loads((path / "run.json").read_text()) for path in (before, after)]
            if any(settings[0].get(k) != settings[1].get(k) for k in ("sun", "width", "height", "spawn")):
                raise ValueError(f"Unmatched illumination, dimensions or spawn mode in {label}")
            a, b = records(before), records(after)
            if a.keys() != b.keys():
                raise ValueError("Different capture slots")
            page.write(f"<h2>{html.escape(label)}</h2><main>")
            for i in sorted(a):
                old, new = a[i], b[i]
                for key in ("seed", "eye", "direction", "fov", "far"):
                    if old[key] != new[key]:
                        raise ValueError(f"Unmatched {key} in {label} slot {i}")
                page.write("<figure><div>")
                for text, path, row in [("Before", before, old), ("After", after, new)]:
                    page.write(f'<img loading="lazy" alt="{text}" src="{link(path,row)}">')
                x, y, z = new["eye"]
                page.write(f'</div><figcaption>{i+1:02d}　·　Seed {int(new["seed"])}　·　'
                           f'{x:.0f}, {y:.0f}, {z:.0f} m{launch(new, settings[1])}</figcaption></figure>')
            page.write("</main>")
        page.write("</body></html>")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--title", default="Earth · paired flights")
    parser.add_argument("--panel", nargs=3, action="append", required=True,
                        metavar=("LABEL", "BEFORE", "AFTER"))
    args = parser.parse_args()
    compare(args.output, args.title, [(name, Path(a), Path(b)) for name, a, b in args.panel])
