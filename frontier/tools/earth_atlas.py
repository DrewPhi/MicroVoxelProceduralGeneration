"""Audit a 32 x 32 km region with the game's column and climate sampler."""
from pathlib import Path
import argparse
import os
import re
import subprocess
import csv
import io

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.colors import ListedColormap, LightSource
from matplotlib.patches import Patch
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
ZONES = {
    "marine": "#336e99", "wetland": "#42b5a0", "hot desert": "#f6d385",
    "cold desert": "#d2b697", "savanna": "#c3ad40", "grassland": "#b8cc6c",
    "cold steppe": "#998c65", "open woodland": "#73a458", "boreal": "#3c7670",
    "seasonal forest": "#478643", "temperate forest": "#275832",
    "rainforest": "#103d2c", "tundra": "#c35d3a", "alpine": "#d4d9df",
}


def preset(name):
    for line in (ROOT / "tools/play_earth.sh").read_text().splitlines():
        if line.strip().startswith(name + ")"):
            seed, x, z = re.search(r"--seed (\d+) --eye ([-.\d]+),[^,]+,([-.\d]+)", line).groups()
            return int(seed), round(float(x)), round(float(z))
    raise ValueError(name)


def sample(binary, pose, intervals):
    seed, x, z = pose
    uv = np.linspace(-16000, 16000, intervals + 1)
    points = "".join(f"{seed} {x+i} {z+j}\n" for j in uv for i in uv)
    raw = subprocess.check_output([binary], input=points, text=True,
                                  env=dict(os.environ, FRONTIER_EARTH="1"))
    data = list(csv.DictReader(io.StringIO(raw)))
    shape = (len(uv), len(uv))

    def extract(key):
        return np.array([float(v[key]) for v in data]).reshape(shape)

    index = {k: i for i, k in enumerate(ZONES)}
    return dict(pose=pose, uv=uv, height=extract("height_m"),
                temperature=extract("thermal_index"), moisture=extract("moisture"),
                zone=np.array([index[v["potential_zone"]] for v in data], dtype=np.uint8).reshape(shape))


def plot(data, path, elevation_scale=None):
    seed, x, z = data["pose"]
    h, zone = data["height"], data["zone"]
    fig, axes = plt.subplots(1, 2, figsize=(13, 7.7), facecolor="#131b23")
    plt.rcParams.update({"text.color": "white", "font.size": 10})
    fig.subplots_adjust(left=.05, right=.98, top=.83, bottom=.17, wspace=.08)
    fig.text(.05,.94, f"{path.stem.title()}   /   1,024 km²", color="white", fontsize=20)
    fig.text(.05,.897, f"Seed {seed}   ·   Centre ({x:,}, {z:,}) m   ·   {32000/(len(h)-1):g} m samples   ·   +Z down",
             color="#b1c4cf", fontsize=11)
    color = plt.get_cmap("terrain")(.24+.76*np.clip(h/max(1,h.max() if elevation_scale is None else elevation_scale), 0, 1))[...,:3]
    spacing=32000/(len(h)-1)
    shade = LightSource(azdeg=310,altdeg=38).hillshade(h,vert_exag=1.65,dx=spacing,dy=spacing)
    rgb = color * (.46+.66*shade[...,None])
    rgb[h<=0] = np.array([.06,.21,.33]) + np.exp(h[h<=0,None]/75.)*np.array([.09,.27,.26])
    for ax,title in zip(axes,["Ground elevation", "Potential vegetation zones"]):
        ax.set_title(title, color="white", loc="left", pad=10)
        ax.tick_params(colors="#a1b7c6", labelsize=8)
        ax.set_xticks(np.arange(-16,17,8))
        ax.set_yticks(np.arange(-16,17,8))
    extent=(-16,16,16,-16)
    axes[0].imshow(rgb.clip(0,1),extent=extent)
    axes[1].imshow(zone,cmap=ListedColormap(list(ZONES.values())),vmin=0,vmax=len(ZONES)-1,
                   interpolation="nearest",extent=extent)
    fig.text(.05,.104,f"Elevation {h.min():,.0f} to {h.max():,.0f} m   ·   Land {100*(h>0).mean():.1f}%   ·   Axes in km from centre",color="#b1c4cf")
    counts = np.bincount(zone.ravel(), minlength=len(ZONES))
    keys = [list(ZONES)[i] for i in np.argsort(-counts) if counts[i]]
    fig.legend(handles=[Patch(color=ZONES[k],label=k.title()) for k in keys],
               loc="lower left",bbox_to_anchor=(.042,.003),frameon=False,ncol=7,labelcolor="white")
    fig.savefig(path,dpi=140)
    plt.close(fig)
    print(path, h.min(),h.max(),{k:round(100*counts[list(ZONES).index(k)]/zone.size,2) for k in keys},flush=True)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("regions",nargs="+")
    p.add_argument("--out",type=Path,default=ROOT/"output/atlas")
    p.add_argument("--intervals",type=int,default=320)
    p.add_argument("--binary",type=Path,default=ROOT/"target/release/examples/climate_survey")
    p.add_argument("--reuse",action="store_true")
    a=p.parse_args()
    a.out.mkdir(exist_ok=True, parents=True)
    for region in a.regions:
        file=a.out/f"{region}.npz"
        data=np.load(file) if a.reuse else sample(a.binary,preset(region),a.intervals)
        if not a.reuse:
            np.savez_compressed(file,**data)
        plot(data,file.with_suffix(".png"))
