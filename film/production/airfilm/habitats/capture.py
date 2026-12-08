import os,sys,subprocess as sp,pathlib,json
root=pathlib.Path(__file__).parent
name,seed,eye,target,hour,day,age=sys.argv[1:8]
if name in ('wetland','alpine-tundra','mountains','plains'): sys.exit(0)
w,h=(int(sys.argv[8]),int(sys.argv[9])) if len(sys.argv)>8 else (1920,1080)
xz=','.join([eye.split(',')[0],eye.split(',')[2]])
filename=name+('.scout' if w<1920 else '')
args=['/workspace/film_build/target/release/frontier','--preset','eroded','--module-flora','--seed',seed,'--start-xz',xz,'--weather-center',xz,'--eye',eye,'--target',target,'--weather','regional','--weather-day',day,'--weather-hour',hour,'--weather-age',age,'--msaa','1','--voxel-filter','off','--native-shading-filter','off','--fov-y','57','--width',str(w),'--height',str(h),'--capture',str(root/(filename+'.png'))]
env=dict(os.environ, XDG_CACHE_HOME='/workspace/film_build/cache', LP_NUM_THREADS='2',FRONTIER_FILM_DEPTH='1')
(root/(filename+'.command')).write_text(' '.join(args))
with open(root/(filename+'.log'),'w') as log:sp.run(args,env=env,stdout=log,stderr=sp.STDOUT,check=True)
