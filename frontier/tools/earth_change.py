"""Compare matching 32 km regions. Sample the old atlas at identical coordinates."""
import argparse
import hashlib
from pathlib import Path
import numpy as np
from earth_atlas import ZONES, sample, plot


def measures(data):
    zone, h = data["zone"], data["height"]
    above = h > 0
    dist = 32000/(len(h)-1)
    d = np.degrees(np.arctan(np.hypot(*np.gradient(h, dist))))
    def count(a, b):
        return int(np.any(zone == a) and np.any(zone == b))
    # Distances between samples on each axis. Ignore transitions into sea.
    changes = compared = 0
    for axis in (0,1):
        x, land = (a if axis else a.T for a in (zone, above))
        both = land[:,1:] & land[:,:-1]
        changes += np.count_nonzero((x[:,1:]!=x[:,:-1]) & both)
        compared += np.count_nonzero(both)
    return np.array([above.sum(),(above & (d<5)).sum(),(above & (d>30)).sum(),
                     count(2,12),count(2,11),len(np.unique(zone)),changes,compared,
                     *np.bincount(zone.ravel(),minlength=len(ZONES))])


def summarize(rows):
    land, gentle, steep, extremes, humid, diversity, changes, compared, *counts = np.sum(rows,axis=0)
    print(f"{len(rows)} regions, {100*land/sum(counts):.2f}% land, gentle {100*gentle/land:.1f}%, steep {100*steep/land:.1f}%")
    print(f"Hot desert + low tundra {extremes}, + rainforest {humid}, zones per map {diversity/len(rows):.2f}, adjacent transitions {100*changes/compared:.1f}%")
    print(" ".join(f"{k} {100*c/sum(counts):.1f}" for k,c in zip(ZONES,counts)))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out",type=Path)
    p.add_argument("--atlas",type=Path,default=Path("output/random-atlas"))
    p.add_argument("--binary",type=Path,default=Path("target/release/examples/climate_survey"))
    p.add_argument("--stride",type=int,default=2)
    p.add_argument("--regions",type=int,nargs="+",default=list(range(32)))
    p.add_argument("--plot",action="store_true")
    p.add_argument("--paired",type=Path,help="Also draw matched originals with the same colour range")
    args=p.parse_args()
    args.out.mkdir(exist_ok=True,parents=True)
    if args.out.resolve()==args.atlas.resolve() or args.paired and args.paired.resolve() in {
            args.out.resolve(),args.atlas.resolve()}:
        p.error("Choose separate directories for input, updated maps and original plots")
    # A survey takes several minutes. Resume interruptions without mixing
    # two builds when the terrain generator is recompiled between runs.
    stamp=args.out/"survey-build.txt"
    identity=hashlib.sha256(args.binary.read_bytes()).hexdigest()
    if stamp.exists():
        if stamp.read_text().strip()!=identity:
            p.error("Survey build changed. Choose a fresh output directory.")
    elif any(args.out.glob("region-*.npz")):
        p.error("Unknown cached build. Choose a fresh output directory.")
    else:
        stamp.write_text(identity+"\n")
    old, new = [], []
    for i in args.regions:
        src=args.atlas/f"region-{i:03d}.npz"
        with np.load(src) as data:
            stride=args.stride
            if stride<1 or (len(data["height"])-1)%stride:
                p.error("Stride must divide the survey interval count")
            ref={k:data[k][::stride,::stride] for k in ("height","zone")}
            pose=data["pose"]
            ref.update(pose=pose,uv=data["uv"][::stride])
        target=args.out/src.name
        if not target.exists():
            current=sample(args.binary,pose,len(ref["height"])-1)
            tmp=target.with_suffix(".tmp.npz")
            np.savez_compressed(tmp,**current)
            tmp.replace(target)
        with np.load(target) as current:
            if (not np.array_equal(current["pose"],pose)
                    or not np.array_equal(current["uv"],ref["uv"])
                    or current["height"].shape!=ref["height"].shape):
                raise ValueError("Incompatible cached survey")
            old.append(measures(ref))
            new.append(measures(current))
            if args.paired:
                args.paired.mkdir(exist_ok=True,parents=True)
                maximum=max(ref["height"].max(),current["height"].max())
                plot(ref,args.paired/src.with_suffix(".png").name,maximum)
                plot(current,target.with_suffix(".png"),maximum)
            elif args.plot:
                plot(current,target.with_suffix(".png"))
            print(i,round(float(current["height"].max()),1),int(new[-1][5]),flush=True)
    for group in (old,new):
        summarize(group)


if __name__=="__main__":
    main()
