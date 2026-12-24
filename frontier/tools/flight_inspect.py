"""Portable local range finder for native, curved Earth survey captures."""
import argparse
import base64
import json
from pathlib import Path
import zlib

import numpy as np


def visit(image, meta, hits):
    """Export the same launch as the browser's farthest-hit button."""
    ex, ey, ez = np.floor(np.array(meta["eye"])*16)/16
    x, y, z = np.moveaxis(hits[:,:,:3], 2, 0)/16
    y += 90
    lateral = (x-ex)**2 + (z-ez)**2
    vertical = np.sqrt((6371000+y)**2-lateral) - (6371000+ey)
    valid = hits[:,:,5] > 0
    if not valid.any():
        return
    distance2 = np.where(valid, lateral + vertical**2, -1)
    i = np.unravel_index(distance2.argmax(), distance2.shape)
    length = np.sqrt(lateral[i])
    dx, dz = ((x[i]-ex)/length, (z[i]-ez)/length) if length > 1 else (1, 0)
    sx, sz = np.floor(np.array([x[i]-225*dx, z[i]-225*dz])+.5).astype(int)
    sy = max(0, int(np.ceil(y[i]))) + 280
    target = ",".join(str(float(v)) for v in (x[i], y[i], z[i]))
    image.with_suffix(".visit.txt").write_text(
        f'./tools/play_earth.sh --seed {int(meta["seed"])} --eye {sx},{sy},{sz} --target {target}\n'
    )


def page(image):
    meta = json.loads(image.with_suffix(".capture.json").read_text())
    w, h = meta["width"], meta["height"]
    if meta["native_voxel_m"] != 1/16:
        raise ValueError("This tool reads native Earth cells at 16 per metre")
    hits = np.fromfile(image.with_suffix(".bin"), "<i4").reshape(h, w, 6)
    visit(image, meta, hits)
    # Keep each hit's exact lattice coordinates. Store differences across
    # each scanline so neighbouring cells compress well. Retain the wet
    # flag separately since (0, 0, 0) is a valid world coordinate.
    xyz = hits[:, :, :3].copy()
    xyz[:,1:] = xyz[:,1:] - xyz[:,:-1]
    payload = xyz.astype("<i4").tobytes() + hits[:,:,5].astype("u1").tobytes()
    encode = lambda src: base64.b64encode(src).decode()
    data = {"w": w, "h": h, "eye": meta["eye"], "seed": meta["seed"],
            "photo": encode(image.read_bytes()), "packed": encode(zlib.compress(payload, 3))}
    image.with_suffix(".html").write_text(TEMPLATE.replace("/*SCENE*/", json.dumps(data)), encoding="utf8")


TEMPLATE = r'''<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Earth • Range finder</title>
<style>
*{box-sizing:border-box}body{color:#ecf6ef;background:#0c1418;margin:3vw auto;width:min(94%,1720px);font:16px/1.5 system-ui}
h1{font-size:clamp(26px,4vw,64px);font-weight:450;letter-spacing:-.04em;margin:0}p{color:#b6c8c8;max-width:78ch}
header,nav{display:flex;gap:.7em;flex-wrap:wrap;align-items:center;justify-content:space-between}
a,output{color:#a7efcb}div{position:relative;overflow:hidden;cursor:crosshair;margin:1.25em 0}
output{font-size:clamp(16px,1.8vw,25px);font-variant-numeric:tabular-nums}
img{width:100%;display:block}i{position:absolute;pointer-events:none;border:2px solid #fff;box-shadow:0 0 1px 1px #173232, inset 0 0 1px 1px #173232;width:18px;height:18px;border-radius:50%;transform:translate(-50%,-50%)}
button{font:inherit;border:1px solid #375753;background:#132b2b;border-radius:5px;padding:.4em .7em;color:inherit;cursor:pointer}
code{display:block;user-select:all;overflow-wrap:anywhere;color:#a7efcb;margin:1em 0}
footer{color:#a2baba;font-variant-numeric:tabular-nums}
</style><header><h1>Earth from above</h1><a href="../earth-flight.html">Back to flight album</a></header>
<p>Point to the landscape or use the arrow keys to measure distance to a single native voxel.
Click to hold a reading. Distances follow straight sightlines through the curved world.
The measurements precede any cockpit or aircraft overlay.</p>
<nav><output id="status">Reading the survey…</output><button id="jump" disabled>Farthest hit</button></nav>
<div id="view" tabindex="0" aria-label="Native voxel distance viewer"><img id="photo" draggable="false" alt="Curved Earth survey"><i hidden></i></div>
<footer></footer>
<section id="visit" hidden><p>Visit this point in the playable world. Click the image to hold your selection,
then copy this command from the frontier directory. The camera starts above and slightly
back from the hit, looking toward it. The local terrain uses the same seed and flat game coordinates.
A nearby overhang can block the view.</p><code id="launch"></code></section>
<script>
const scene=/*SCENE*/;
const {w,h,eye,seed}=scene, n=w*h, radius=6371000;
const [ex,ey,ez]=eye.map(v=>Math.floor(v*16)/16), rho=radius+ey;
const limb=Math.sqrt(rho*rho-radius*radius);
const view=document.querySelector("#view"), ring=view.querySelector("i"), result=document.querySelector("output"), jump=document.querySelector("#jump");
document.querySelector("#photo").src="data:image/png;base64,"+scene.photo;
document.querySelector("footer").textContent="Seed "+seed+"   ·   "+w+" × "+h+"   ·   Altitude "+ey.toFixed(1)+" m   ·   Sea horizon "+(limb/1000).toFixed(3)+" km";
async function ready(){
 const src=Uint8Array.from(atob(scene.packed),c=>c.charCodeAt(0));
 const data=await new Response(new Blob([src]).stream().pipeThrough(new DecompressionStream("deflate"))).arrayBuffer();
 const xyz=new Int32Array(data,0,n*3), kind=new Uint8Array(data,n*12);
 let index=0, held=false, far=0, longest=-1;
 function measure(i){
   const x=xyz[3*i]/16-ex, z=xyz[3*i+2]/16-ez, y=xyz[3*i+1]/16+90;
   const lateral=x*x+z*z, drop=Math.sqrt((radius+y)**2-lateral)-rho;
   return Math.sqrt(lateral+drop*drop);
 }
 for(let i=0;i<n;i++){
   if(i%w) for(let k=i*3;k<i*3+3;k++)xyz[k]+=xyz[k-3];
   if(kind[i]){const d=measure(i);if(d>longest){far=i;longest=d;}}
 }
 function show(i){
   index=i;
   ring.hidden=false;
   ring.style.left=(100*((i%w)+.5)/w)+"%";
   ring.style.top=(100*(Math.floor(i/w)+.5)/h)+"%";
   const d=measure(i), height=xyz[3*i+1]/16+90;
   const visit=document.querySelector("#visit");
   visit.hidden=!kind[i];
   if(kind[i]){
     const x=xyz[3*i]/16,z=xyz[3*i+2]/16;
     const length=Math.hypot(x-ex,z-ez);
     const dx=length>1?(x-ex)/length:1,dz=length>1?(z-ez)/length:0;
     const start=[Math.round(x-225*dx),Math.max(0,Math.ceil(height))+280,Math.round(z-225*dz)];
     document.querySelector("#launch").textContent="./tools/play_earth.sh --seed "+seed+" --eye "+start+" --target "+[x,height,z];
   }
   result.textContent=(held?"Held · ":"")+(kind[i]?
    (d/1000).toFixed(3)+" km   ·   "+(kind[i]===2?"Water":"Land")+" at "+height.toFixed(1)+" m"+(d>limb?"   ·   Beyond sea horizon":""):"Sky");
 }
 function point(e){
   const b=view.getBoundingClientRect();
   const pixel=(a,size)=>Math.max(0,Math.min(size-1,Math.floor(size*a)));
   show(pixel((e.clientX-b.left)/b.width,w)+w*pixel((e.clientY-b.top)/b.height,h));
 }
 view.onpointermove=e=>{if(!held)point(e)};
 view.onclick=e=>{held=!held;point(e)};
 view.onkeydown=e=>{
    const k=e.key;
    if(!["ArrowLeft","ArrowRight","ArrowDown","ArrowUp"].includes(k))return;
    e.preventDefault(); held=true;
    const x=index%w, y=Math.floor(index/w);
    show(Math.max(0,Math.min(w-1,x+(k==="ArrowRight")-(k==="ArrowLeft")))+w*Math.max(0,Math.min(h-1,y+(k==="ArrowDown")-(k==="ArrowUp"))));
 };
 jump.disabled=false;
 jump.onclick=()=>{held=true;show(far);view.focus()};
 show(far);
}
ready().catch(()=>{result.textContent="Use a browser with support for DecompressionStream."});
</script></html>'''


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    page(parser.parse_args().capture)
