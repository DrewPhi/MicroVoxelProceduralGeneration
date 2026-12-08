import os,json,subprocess,sys,math
from pathlib import Path
from argparse import ArgumentParser
import numpy as np
p=ArgumentParser();p.add_argument('name');p.add_argument('seed',type=int);p.add_argument('eye');p.add_argument('target');p.add_argument('--width',type=int,default=848);p.add_argument('--height',type=int,default=480);p.add_argument('--frames',type=int,default=0);p.add_argument('--hour',type=float,default=13.8);p.add_argument('--fov',type=float,default=51);p.add_argument('--range',type=int,default=160);p.add_argument('--arc',type=float,default=17.5);args=p.parse_args()
d=Path(__file__).resolve().parent/args.name;d.mkdir(exist_ok=True)
eye=np.array(list(map(float,args.eye.split(','))));tar=np.array(list(map(float,args.target.split(','))))
fm=lambda a: ','.join(map(str,a))
cmd=['/workspace/film_build/target/release/frontier','--preset','eroded','--module-flora','--seed',str(args.seed),'--start-xz',fm([eye[0],eye[2]]),'--eye',fm(eye),'--target',fm(tar),'--weather','regional','--weather-center',fm([eye[0],eye[2]]),'--weather-hour',str(args.hour),'--weather-day','150','--weather-age','2','--vegetation','on','--voxel-size','0.0625','--voxel-filter','off','--native-shading-filter','off','--msaa','1','--capture-far',str(args.range),'--fov-y',str(args.fov),'--width',str(args.width),'--height',str(args.height),'--capture',str(d/'view.png')]
env=dict(os.environ,LP_NUM_THREADS='2')
if args.frames:
 env.update(FRONTIER_FILM_DEPTH='1',FRONTIER_FILM_DIR=str(d),FRONTIER_FILM_FRAMES=str(args.frames),FRONTIER_NATIVE_CAMERA_PATH=str(d/'track'))
 offs=eye-tar;radius=np.hypot(offs[0],offs[2]);startang=np.arctan2(offs[0],offs[2]); lines=[]
 for i in range(args.frames):
  t=i/(args.frames-1);u=t*.70+(t*t*(3-2*t))*.30
  offset=radius*(1.04-.105*u);ang=startang+math.radians(args.arc)*(u-.5)
  at=tar+np.array([0,.026*(u-.5),0]);eye1=at+np.array([math.sin(ang)*offset,offs[1]+.06*(u-.5),math.cos(ang)*offset])
  lines.append(' '.join(f'{c:.9f}' for c in [*eye1,*at]))
 (d/'track').write_text('\n'.join(lines))
else:env.update(FRONTIER_FILM_DEPTH='1')
(d/'settings.json').write_text(json.dumps(cmd,indent=2));log=open(d/'log','w')
r=subprocess.run(cmd,env=env,stdout=log,stderr=log);exit(r.returncode)
