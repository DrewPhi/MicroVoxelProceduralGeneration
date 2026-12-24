"""Report projected native tree cover and periodic spacing in the field plots."""
import csv
from pathlib import Path
import numpy as np
from PIL import Image

BASE = Path(__file__).resolve().parents[1]/"output/flora"


def survey(folder):
    out = folder/"stands"
    shots = []
    with (folder/"plots.csv").open() as f:
        rows = list(csv.DictReader(f))
    for row in rows:
        name = row["region"]
        path = out/(name+".pgm")
        # The PGM stores occupied native columns per half-metre square.
        with path.open("rb") as f:
            if f.readline() != b"P5\n" or f.readline() != b"2048 2048\n" or f.readline() != b"64\n":
                raise ValueError(path)
            data = np.frombuffer(f.read(), dtype=np.uint8).reshape(2048,2048)
        cover = data/64
        if abs(100*cover.mean()-float(row["cover_pct"])) > .0051:
            raise ValueError("Cover mismatch")
        # The first Fourier amplitude measures concentration at a
        # particular phase of the 8 m site grid, independently by axis.
        phase = cover.reshape(128,16,128,16).mean(axis=(0,2))
        harmonic = np.abs(np.fft.fft2(phase)/256)
        row["grid_x_pp"] = round(200*harmonic[0,1],2)
        row["grid_z_pp"] = round(200*harmonic[1,0],2)
        blocks = cover.reshape(16,128,16,128).mean(axis=(1,3))
        row["max_64m_pct"] = round(100*blocks.max(),2)
        if not int(row["trees"]):
            continue
        print(name, row["cover_pct"], row["max_64m_pct"], row["grid_x_pp"],row["grid_z_pp"])
        ground = np.array([31,38,46])
        crown = np.array([129,216,158])
        image = (ground+(crown-ground)*cover[:,:,None]).astype(np.uint8)
        Image.fromarray(image).save(out/(name+".png"))
        shots.append(f'''<article><h2>{name.title()}</h2>
            <a href="{name}.png"><img loading="lazy" src="{name}.png"></a>
            <p>{int(row['trees']):,} trees · {row["trees_ha"]} per hectare · {row["cover_pct"]}% overall cover<br>
            Densest 64 m square · {row["max_64m_pct"]}% cover</p></article>''')
    with (out/"density.csv").open("w") as f:
        w=csv.DictWriter(f,fieldnames=rows[0])
        w.writeheader()
        w.writerows(rows)
    (out/"index.html").write_text('''<!doctype html><meta charset=utf-8>
    <meta name="viewport" content="width=device-width,initial-scale=1">
    <title>Earth • Crown density</title>
    <style>body{background:#0c1418;color:#e7f1eb;max-width:1100px;margin:4vw auto;padding:1em;font:16px/1.6 system-ui}
    section{display:grid;gap:2em;grid-template-columns:repeat(auto-fit,minmax(min(400px,100%),1fr))}
    img{width:100%;aspect-ratio:1}a{color:#88d8ce}p{color:#c0cec8;max-width:75ch}h1,h2{font-weight:500}</style>
    <h1>How much of the ground do trees cover?</h1>
    <p>Each plot measures 1,024 metres on a side. A green pixel records the fraction of
    64 native columns occupied by leaves or wood. Dark gaps can contain rock, water, grass
    and other plants. The projection counts generated tree shapes before terrain occlusion
    and edits. Click to inspect full resolution.</p>
    <a href="density.csv">All plots, including treeless ones</a> · <a href="../index.html">Vegetation views</a>
    <section>'''+"".join(shots)+"</section>",encoding="utf-8")


if __name__ == "__main__":
    survey(BASE)
