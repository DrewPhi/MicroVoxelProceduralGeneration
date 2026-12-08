from edit import *
from time import sleep,monotonic
import glob
P=Path('/workspace/film_edit');N=Path('/workspace/nativefilm')
jobs=[
 (dict(name='opening-flight',src=N/'moving-glacierflight.mp4',count=450,over=cap('summit')),None),
 (dict(name='sunset',src='/workspace/film_build/lapse/sunset.mp4',count=375,ss=75,fade_to=12),None),
 (dict(name='rocky-rain',count=450,over=cap('storm-ridge')),['/workspace/airfilm/habitats/storm*.mp4','/workspace/airfilm/*storm*.mp4']),
 (dict(name='flower-hero',count=225,ss=0,fade_from=10),['/workspace/terrainfilm/native-flower.mp4']),
 ]
deadline=monotonic()+4800
while jobs and monotonic()<deadline:
 did=False
 for item in list(jobs):
  kw,pat=item;src=kw.get('src')
  if pat:
   src=next((v for g in pat for v in sorted(glob.glob(g)) if '.partial' not in v and 'scout' not in v and Path(v).stat().st_size>200000),None)
  if src is None or not Path(src).exists():continue
  try:pr=probe(src)
  except (sp.CalledProcessError,ValueError,IndexError):continue
  if int(pr['nb_frames'])<kw['count']+kw.get('ss',0):continue
  kw=dict(kw,src=src);segment(**kw);jobs.remove(item);did=True
 if not did:sleep(4)
if jobs:raise SystemExit(str(jobs))
