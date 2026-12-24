#!/usr/bin/env python3
"""Geometric workload proxy for Earth flights. No renderer or saved world needed.

One ideal pinhole ray per pixel, no cockpit mask. Count hits on a flat sea
and the 64 m columns containing those endpoints. A separate horizontal
ceiling bounds which rays could enter the procedural terrain. Neither count
predicts actual first hits, page traffic or FPS on a rough landscape.
"""
import argparse
import math
import numpy as np


def rays(width, height, fov, down):
    focal = height / (2 * math.tan(math.radians(fov) / 2))
    x = (np.arange(width) + 0.5 - width / 2) / focal
    y = (np.arange(height)[:, None] + 0.5 - height / 2) / focal
    angle = math.radians(down)
    s, c = math.sin(angle), math.cos(angle)
    norm = np.sqrt(1 + x*x + y*y)
    return x/norm, (s+c*y)/norm, (c-s*y)/norm


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--height-m', type=float, default=24000)
    p.add_argument('--pixels', type=int, nargs=2, default=[1280,720])
    p.add_argument('--vfov', type=float, default=60)
    p.add_argument('--down', type=float, nargs='+', default=[0,math.degrees(0.195),45,90])
    p.add_argument('--km', type=float, nargs='+', default=[6,24,48,64,100,128,160,256,512])
    args = p.parse_args()
    if (args.height_m <= 3674 or min(args.km) <= 0 or min(args.pixels) <= 0
            or not 0 < args.vfov < 180):
        p.error('Use altitude above 3674 m, positive ranges and dimensions, and FOV in (0,180).')
    print('down_deg,km,ceiling_pct,sea_pct,sea_pixels,endpoint_columns,dense_base_MiB,global_crossings_M,thin_crossings_M')
    for down in args.down:
        dx, dy, dz = rays(*args.pixels, args.vfov, down)
        t = np.divide(args.height_m,dy,out=np.full_like(dy,np.inf),where=dy>0)
        # Count expected 64 m grid-plane crossings under a uniform random
        # grid translation. Both examples end at the first flat-sea hit.
        # The thin layer is an idealized local certificate, not a guarantee.
        l1 = (np.abs(dx) + np.abs(dy) + np.abs(dz)) / 64
        def crossings(radius, roof):
            enter = t * ((args.height_m - roof) / args.height_m)
            return (np.maximum(0, np.minimum(t, radius) - enter) * l1).sum() / 1e6

        # Origin on a column boundary, heading +Z. Density, lookup and light arrays
        # per highlands.rs, ignoring margins, extra tables, bricks and staging.
        for km in args.km:
            radius = 1000*km
            hit = t <= radius
            possible = dy*radius >= args.height_m-3674
            assert np.all(~hit | possible)
            x = np.floor(t[hit]*dx[hit]/64).astype(np.int64)
            z = np.floor(t[hit]*dz[hit]/64).astype(np.int64)
            keys = (x << 32) | (z & 0xffffffff)
            n = 2*math.ceil(radius/64)+1
            print(f'{down:.3f},{km:g},{100*possible.mean():.2f},{100*hit.mean():.2f},'
                  f'{hit.sum()},{np.unique(keys).size},{n*n*(2*81+82)*4/2**20:.1f},'
                  f'{crossings(radius,3674):.3f},{crossings(radius,128):.3f}')


if __name__ == '__main__':
    main()
