"""Turn a completed Earth atlas into offline, clickable launch maps."""
import argparse
import base64
import io
import json
from pathlib import Path

import numpy as np
from PIL import Image

from earth_atlas import ZONES


def publish(directory):
    template = Path(__file__).with_suffix(".html").read_text()
    regions = sorted(directory.glob("region-???.npz"))
    names = [p.stem for p in regions]
    for path in regions:
        with np.load(path) as data:
            seed, x, z = map(int, data["pose"])
            heights = data["height"]
            zones = data["zone"]
        # Inline the grid to allow pixel reads from a file:// browser tab.
        # RG stores signed decimetres relative to a per-map integer base.
        base = int(np.floor(heights.min()))
        offset = np.rint((heights - base) * 10)
        if offset.max() > 65535:
            raise ValueError(f"Too much vertical relief in {path}")
        offset = offset.astype(np.uint16)
        image = np.stack((offset >> 8, offset & 255, zones), axis=-1).astype(np.uint8)
        buf = io.BytesIO()
        Image.fromarray(image).save(buf, format="PNG")
        config = dict(seed=seed, x=x, z=z, base=base, regions=names, region=path.stem, zones=ZONES,
                      png=base64.b64encode(buf.getvalue()).decode("ascii"))
        path.with_suffix(".html").write_text(template.replace("/*CONFIG*/", json.dumps(config)), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("atlas", type=Path)
    publish(parser.parse_args().atlas)
