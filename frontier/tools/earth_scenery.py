"""Find flight cameras from paired Earth surveys. Does not modify the generator."""
import argparse
import json
import math
from pathlib import Path
import numpy as np
from earth_atlas import ZONES


def features(height, zones, step):
    def circle(a, metres):
        r = max(1, round(metres/step))
        return np.stack([np.roll(a, (i*r, j*r), (0,1))
                         for i in (-1,0,1) for j in (-1,0,1) if i or j])
    inner = circle(height, 460)
    outer = circle(height, 1450)
    far = circle(height, 2200)
    sea = height <= 0
    front = outer.min(0)
    relief = outer.max(0) - np.maximum(0,front)
    green = (zones >= 6) & (zones <= 11)
    shoulders = (inner > 0).mean(0)
    bank = (outer > 0).mean(0)
    relief_near = np.ptp(np.maximum(inner, 0), axis=0)
    # Paired water crossings along a line identify a continuous narrow
    # reach. A sheltered basin instead has land on most of its horizon.
    axis=np.maximum.reduce([((outer[i]<0) & (outer[7-i]<0)).astype(float) for i in range(4)])
    inlet=sea * axis * (inner>0).mean(0)
    summit=np.maximum(0,height-inner.mean(0))
    outer_land=np.maximum(outer,0)
    curvature=(outer_land.mean(0)-height).clip(0,900)
    highbank=(outer_land>height+270).mean(0)
    scores = {
        "Alpine horn": (height>1050) * summit * (inner.max(0)<height) * (far>650).mean(0),
        "Hanging valley": (height>400) * highbank * np.maximum(0,height-outer_land.min(0)) * (1.-np.minimum(1,relief_near/620)),
        "Lake rim": sea * (height>-130) * (bank>.80) * shoulders * np.minimum(1,curvature/300),
        "Pass": (height>700) * np.amax([np.minimum(outer[i],outer[7-i])-height for i in range(4)],axis=0) *
                (outer_land<height-135).mean(0),
        "Estuary": inlet * (far<0).mean(0) * (height>-36) * (relief<245),
        "Cliff coast": (height>180) * (inner<=0).mean(0) * np.minimum(height,1250),
        "Floodplain": inlet * (1.-np.minimum(1,relief_near/180)) * (height>-55),

        "Headwall": (height>600) * (height - np.maximum(0,inner.min(0))) *
                    (1 + np.minimum(1,relief/1200)),
        "Divide": (height>1100) * (height - np.maximum(front,0)) *
                  (1 + (far > height*.68).mean(0)),
        "Fjord": sea * (shoulders < .85) * (bank > .25) *
                 np.maximum(0,outer.max(0) + outer.mean(0)),
        "Archipelago": (height>0) * (1 - np.abs(shoulders-.25)) *
                       (far<0).mean(0) * (outer<0).mean(0),
        "Narrows": sea * (1-np.abs(shoulders-.65)) * (height > -55) *
                   (bank>.38) * (1-np.abs(bank-.5)) * (front < -10),
        "Grass valley": ((zones==5)|(zones==7)) * (1-np.abs(shoulders-1)) *
                        np.clip(relief-relief_near,0,950),
        "Timberline": green * (outer.max(0)>830) * relief * (inner>0).mean(0),
        "Basin": (height>0) * np.maximum(0,outer.mean(0)-height) * (inner>height).mean(0),
    }
    for k, label in enumerate(ZONES):
        if k == 0:
            continue
        patch = (inner>0).mean(0) if k==1 else (circle(zones,500)==k).mean(0)
        scores[label.title()] = (zones==k)*(0.22+patch)*(1+np.clip(relief/1100,0,1))
    return scores


def cameras(region, baseline):
    with np.load(region) as data, np.load(baseline/region.name) as ref:
        h, zone, uv = data["height"], data["zone"], data["uv"]
        seed,x,z = map(int,data["pose"])
        assert np.array_equal(data["pose"], ref["pose"])
        step=uv[1]-uv[0]
        ratio=(len(ref["uv"])-1)//(len(uv)-1)
        terrain=np.maximum(h,ref["height"][::ratio,::ratio]).clip(0)
        assert np.allclose(uv,ref["uv"][::ratio])
    border = math.ceil(3000/step)
    for label,score in features(h,zone,step).items():
        field=score[border:-border,border:-border]
        if field.max()<=0:
            continue
        j,i=np.array(np.unravel_index(field.argmax(),field.shape))+border
        top=max(0,float(h[j,i]))
        air = label in ("Narrows","Archipelago","Wetland","Floodplain","Estuary","Lake rim")
        distance = 1080 if top<550 and label!="Fjord" else 1820
        # Traverse both approaches at the same absolute altitude. Avoid
        # blocked foregrounds and favor views that reveal a second range.
        candidates=[]
        for yaw in range(0,360,15):
            dx=distance*math.sin(math.radians(yaw))
            dz=distance*math.cos(math.radians(yaw))
            ts=np.linspace(.15,1,14)
            a=np.rint(j-ts*dz/step).astype(int)
            b=np.rint(i-ts*dx/step).astype(int)
            elevation=max(top+distance*(.59 if air else .29),
                          float(terrain[a[-1],b[-1]]+160),
                          top+np.max((terrain[a,b]+24-top)/ts))
            angle=math.degrees(math.atan2(elevation-top,distance))
            if elevation>3480 or angle>50:
                continue
            back=np.linspace(.5,1.48,5)
            beyond=h[np.rint(j+back*dz/step).astype(int),np.rint(i+back*dx/step).astype(int)]
            value=top-elevation+.32*min(1200,beyond.max())+65*(h[a[-1],b[-1]]<0)
            candidates.append((value,yaw,elevation,angle,dx,dz))
        if not candidates:
            continue
        _,yaw,elevation,angle,dx,dz=max(candidates)
        xp,zp=x+uv[i]-dx,z+uv[j]-dz
        yield float(field.max()),dict(seed=seed,eye=[xp,elevation,zp],name=label,
              request=[seed,xp,zp,240,yaw,angle,elevation],status="ok",region=region.stem)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("regions",type=Path)
    p.add_argument("output",type=Path)
    p.add_argument("--baseline",type=Path,default=Path("output/random-atlas"))
    p.add_argument("--width",type=int,default=1280)
    p.add_argument("--per-type",type=int,default=3)
    a=p.parse_args()
    result={}
    for path in sorted(a.regions.glob("region-???.npz")):
        for value, row in cameras(path,a.baseline):
            result.setdefault(row["name"],[]).append((value,row))
    rows=[]
    used=set()
    for group in result.values():
        selected=0
        for _, row in sorted(group,key=lambda pair:-pair[0]):
            seed,x,z=row["request"][:3]
            key=(seed,round(x/600),round(z/600))
            if key in used:
                continue
            used.add(key)
            rows.append(dict(row,slot=len(rows)))
            selected+=1
            if selected>=a.per_type:
                break
    a.output.mkdir(exist_ok=False,parents=True)
    (a.output/"frames.jsonl").write_text("".join(json.dumps(r)+"\n" for r in rows))
    (a.output/"run.json").write_text(json.dumps(dict(earth=True,spawn=False,width=a.width,
        format="jpg",master_seed=240668,per_seed=1,requested=len(rows),sun=[298,24])))
    print(len(rows),"cameras",len(result),"subjects")


if __name__=="__main__":
    main()
