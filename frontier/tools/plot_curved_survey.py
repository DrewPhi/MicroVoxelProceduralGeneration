"""Plot first hits recorded by the curved_earth example in angular coordinates."""
import argparse
from pathlib import Path
import numpy as np
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt


def plot(path):
    h = np.genfromtxt(path, delimiter=",", names=True, dtype=None, encoding="utf8")
    rows = np.unique(h["depression_deg"]).size
    h = h.reshape(rows, -1)
    depth = h["range_m"] / 1000
    active = depth > 0
    rising = h["ascending"]
    horizon = np.degrees(np.arccos(6371 / 6395))
    y, x = np.unravel_index(np.argmax(depth), depth.shape)
    print(h.shape, active.sum(), rising.sum(), h[y, x], flush=True)
    fig, axes = plt.subplots(2, 1, figsize=(14, 6), facecolor="#101c28")
    fig.subplots_adjust(left=.08, right=.88, hspace=.68, bottom=.18, top=.78)
    fig.text(.08,.918, "Beyond the sea horizon", color="white", fontsize=22)
    fig.text(.08,.85, f"Eye 24 km   /   Seed 1704218804   /   {h.size:,} rays   /   "
             f"Farthest hit {depth.max():.1f} km   /   {rising.sum():,} first hits on ascending rays",
             color="#c3d9ec", fontsize=12)
    for ax, (data, label, unit, palette, low, high) in zip(axes, [
        (depth, "Slant distance to first contact", "km", "viridis", 300, 740),
        (h["y"] / 16, "Surface elevation", "m", "terrain", -500, 3100)
    ]):
        ax.set_title(label, color="white", loc="left")
        ax.tick_params(colors="#adc5d2")
        ax.set_ylabel("Depression (°)", color="#adc5d2")
        ax.set_facecolor("#b9cee4")
        im=ax.imshow(np.where(active,data,np.nan), extent=(-11,11,5.56,4.26),
                     aspect="auto", cmap=palette, vmin=low, vmax=high, interpolation="nearest")
        ax.axhline(horizon, color="white", linewidth=.85, linestyle="dashed")
        cb=fig.colorbar(im, cax=fig.add_axes([.90,ax.get_position().y0,.009,ax.get_position().height]))
        cb.ax.tick_params(colors="white")
        cb.set_label(unit,color="white")
    axes[1].set_xlabel("Azimuth from east (°)", color="#adc5d2")
    fig.text(.08,.036, "Dashed line shows the geometric sea horizon. Sky is pale blue. "
             "Native rock and opaque sea only. Vertical angles exaggerated for inspection.",
             color="#c3d9ec")
    fig.savefig(path.with_suffix(".png"), dpi=160)
    plt.close(fig)


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file",type=Path)
    plot(parser.parse_args().file)
