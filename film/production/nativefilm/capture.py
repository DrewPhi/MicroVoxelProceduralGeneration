from pathlib import Path
import sys,subprocess,os,json,time
work=Path(__file__).resolve().parent
S={
'tundra':(1601932663,(-37984,217.88,23824),(-37984,218.04,23864),6000,9.3,.85,38,12),
'desert':(19,(7338,91.81,-53718),(7377.23,91.03,-53725.8),1400,16.6,1.9,80,80),
'boreal':(1601932663,(36949,97.94,39170),(36982.26,94.55,39147.78),720,13.6,1.2,142,0),
'woodland':(1601932663,(37121,106.88,39342),(37154.26,102.76,39319.78),900,15.8,.65,158,12),
'steppe':(2468132771,(-9480,282,4221),(-9440.77,281.5,4213.2),3200,10.7,1.3,90,20),
'plains':(19,(2584,154.25,4034),(2584,155.25,3994),4300,10.8,1.2,160,50),
'river':(83,(-10990.8,103.60,-28155.93),(-11014,102,-28155.93),900,10.5,0.42,117,65)
}
S.update({
'glacierflight':(1601932663,(-40235,1531,-20862),(-40005,1500,-21020),6000,10.6,1.,137,120),
'wetland-lush':(1601932663,(-18816,281.24,-56576),(-18872.29,279.59,-56608.50),3500,13.8,1.,158,45),
'mountain-ridge':(1601932663,(6144,742.8,-35200),(5970,692,-35153),6000,14.0,1.,154,160),
'wetland':(1601932663,(-64256,36.81,-27776),(-64227.72,34.65,-27804.28),6000,14.8,1.,148,60),
'alpinetundra':(1601932663,(11648,804.62,-34688),(11663.31,803.46,-34651.04),6000,14.5,1.,111,45),
'mountains':(1601932663,(6144,708.81,-35200),(6180.96,708.53,-35215.31),6000,8.8,1.,145,60),
})
name=sys.argv[1]; W=int(sys.argv[2]); H=int(sys.argv[3]); frames=int(sys.argv[4]); dest=work/(sys.argv[5] if len(sys.argv)>5 else name)
dest.mkdir(exist_ok=True,parents=True)
seed,eye,tar,far,hour,speed,day,age=S[name]
fmt=lambda p: ','.join(map(str,p))
cmd=['/workspace/film_build/target/release/frontier','--preset','eroded','--module-flora','--seed',str(seed),'--start-xz',fmt((eye[0],eye[2])),'--eye',fmt(eye),'--target',fmt(tar),'--weather','regional','--weather-center',fmt((eye[0],eye[2])),'--weather-hour',str(hour),'--weather-day',str(day),'--weather-age',str(age),'--vegetation','on','--voxel-size','0.0625','--native-shading-filter','off','--msaa','1','--capture-far',str(far),'--route-speed',str(speed),'--fov-y','55','--width',str(W),'--height',str(H),'--capture',str(dest/'preview.png')]
env=dict(os.environ,LP_NUM_THREADS='2')
if frames>0: env.update(FRONTIER_FILM_FRAMES=str(frames),FRONTIER_FILM_DIR=str(dest))
else: env.update(FRONTIER_FILM_DEPTH='1')
if name=='steppe' and dest.name=='moving-steppe-rise':
    import math
    start=150
    dx,dy,dz=[a-b for a,b in zip(tar,eye)]
    sl=math.sqrt(dx*dx+dy*dy+dz*dz);h=math.hypot(dx,dz);a=math.atan2(dx,dz);pit=math.asin(dy/sl)
    lines=[]
    for frame in range(start,start+frames):
        t=frame/60.;u=t-start/60
        e=(eye[0]+t*speed*(.42*dx/sl+.76*dz/h),
           eye[1]+t*speed*.42*dy/sl+2.3*(math.sqrt(1.+u*u)-1.),
           eye[2]+t*speed*(.42*dz/sl-.76*dx/h))
        yaw=a+.009*t
        p=pit-.014*(math.sqrt(1.+u*u)-1.)
        dst=(e[0]+40*math.sin(yaw)*math.cos(p),e[1]+40*math.sin(p),e[2]+40*math.cos(yaw)*math.cos(p))
        lines.append(' '.join(f'{v:.10f}' for v in e+dst))
    track=dest/'poses.txt';track.write_text('\n'.join(lines));env['FRONTIER_NATIVE_CAMERA_PATH']=str(track)
if name=='glacierflight' and frames>0:
    import math
    lines=[]
    for i in range(frames):
        t=i/(frames-1)
        eye=(-40235.-205.*t,1531.+31.*math.sin(t*math.pi)+28.*t,-20862.-326.*t)
        tar=(-40005.-82.*t,1500.-108.*t,-21020.-282.*t)
        lines.append(' '.join(f'{v:.8f}' for v in eye+tar))
    track=dest/'poses.txt';track.write_text('\n'.join(lines))
    env['FRONTIER_NATIVE_CAMERA_PATH']=str(track)

(dest/'settings.json').write_text(json.dumps(cmd,indent=2))
with open(dest/'log','w') as f:
 t=time.time(); p=subprocess.run(cmd,env=env,stdout=f,stderr=f);f.write(f'\nrun time {time.time()-t:.2f}, returned {p.returncode}\n')
sys.exit(p.returncode)
