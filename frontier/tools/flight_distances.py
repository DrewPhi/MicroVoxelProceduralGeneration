"""Measure pre-composite native hits in a flight capture and draw a range map."""
import argparse
import json
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont


def analyze(base, curved):
    meta = json.loads(base.with_suffix(".capture.json").read_text())
    w, h = meta["width"], meta["height"]
    hits = np.fromfile(base.with_suffix(".bin"), "<i4").reshape(h, w, 6)
    valid = hits[:,:,5] > 0
    scale = meta["native_voxel_m"]
    eye = np.floor(np.array(meta["eye"])*16)*scale
    x, y, z = np.moveaxis(hits[:,:,:3], 2, 0)*scale
    y += 90
    x -= eye[0]
    z -= eye[2]
    lateral = x*x + z*z
    radius = 6371000
    rho = radius + eye[1]
    vertical = np.sqrt((radius+y)**2-lateral) - rho if curved else y-eye[1]
    metres = np.sqrt(lateral+vertical**2)
    horizon = np.sqrt(rho**2-radius**2)
    # At a rising hit, the dot product of radius and sightline is positive.
    rising = (lateral+(rho+vertical)*vertical > 0) & valid
    print(f"{base}   {valid.sum():,} hits   {(hits[:,:,5]==2).sum():,} wet")
    if not np.any(valid):
        return
    longest = metres[valid].max()
    row,col = np.unravel_index(np.argmax(np.where(valid,metres,0)),valid.shape)
    print(f"Sea tangent {horizon/1000:.3f} km   Longest hit centre {longest/1000:.3f} km at ({col}, {row}), {y[row,col]:.1f} m elevation")
    if curved:
        print(f"{(valid & (metres>horizon)).sum():,} beyond sea tangent   {rising.sum():,} on rising branch")
    for limit in [6,24,64,128,256,400,500,600,700]:
        print(f">{limit} km   {(valid & (metres>limit*1000)).sum():,}")
    palette = np.array([[30,55,88],[29,131,152],[116,208,168],[251,226,137],[241,128,78],[197,71,130],[250,224,251]])
    stops = [0,50,100,200,350,500,700]
    def color(r):
        return np.stack([np.interp(r,stops,c) for c in palette.T],-1).astype('uint8')
    rgb = color(metres/1000)
    rgb[~valid] = (9,17,30)
    out = Image.new('RGB',(w,h+130),(9,17,30))
    out.paste(Image.fromarray(rgb),(0,0))
    out.paste(Image.fromarray(color(np.tile(np.linspace(0,700,w-80),(12,1)))),(40,h+55))
    d = ImageDraw.Draw(out)
    font = ImageFont.truetype('DejaVuSans.ttf',16)
    title = "Curved Earth" if curved else "Flat chart"
    d.text((40,h+16),f"{title}    /    {eye[1]/1000:.1f} km altitude    /    Farthest hit {longest/1000:.1f} km",font=font)
    for tick in range(0,701,100):
        d.text((40+(w-80)*tick/700,h+78),f"{tick} km",anchor='mt',font=font)
    d.text((40,h+104),"Native terrain and ocean hits before cockpit compositing",font=font,fill=(164,189,201))
    out.save(base.with_suffix('.range.png'))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('capture',type=Path)
    p.add_argument('--curved',action='store_true')
    args = p.parse_args()
    analyze(args.capture,args.curved)
