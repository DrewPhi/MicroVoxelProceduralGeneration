import subprocess as sp,json,time,sys,os
from pathlib import Path
P=Path('/workspace/film_edit');S=P/'segments';D=Path('/workspace/Deliverables');out=D/'Frontier-The-Eroded-World-1080p60.mp4';partial=D/'Frontier-The-Eroded-World.partial.mp4'
timeline=[
 ('flower-hero',225),('open-short',225),('opening-flight',450),('scale',450),('tundra',225),('woodland',225),
 ('habitat-atlas',900),('world-ocean',225),('world-coast',450),('desert',450),('steppe',450),('plains',450),('pond',225),('world-boreal',450),
 ('weather-map',900),('clouds',900),('world-wetland-lush',450),('world-polar',225),('world-alpine',450),('world-mountains',225),
 ('rocky-rain',450),('glacier-short',225),('ice-section',450),('world-snow',450),('sunset',375),('outro-rev',300),
]
assert sum(n for _,n in timeline)==10800
def missing():return [a for a,n in timeline if not (S/(a+'.mp4')).exists()]
if '--status' in sys.argv:
 print('Missing:',missing());sys.exit(0)
while missing():time.sleep(5)
lst=[];offset=0;manifest=[]
for title,n in timeline:
 f=S/(title+'.mp4');meta=json.loads(sp.check_output(['ffprobe','-v','error','-select_streams','v:0','-show_entries','stream=width,height,r_frame_rate,nb_frames,time_base','-of','json',str(f)]))['streams'][0]
 assert [meta['width'],meta['height'],meta['r_frame_rate'],meta['nb_frames'],meta['time_base']]==[1920,1080,'60/1',str(n),'1/60000'],(title,meta)
 lst.append("file '"+str(f)+"'")
 # The concat demuxer accepts microseconds. These scenes are multiples of quarter seconds.
 lst.append('duration '+f'{n/60:.6f}');manifest.append((title,offset,n));offset+=n
(P/'timeline.ffconcat').write_text('ffconcat version 1.0\n'+'\n'.join(lst)+'\n')
(P/'timeline.json').write_text(json.dumps(manifest,indent=2))
m=''';FFMETADATA1
title=Frontier — The Eroded World
artist=DrewPhi / Frontier
comment=Engine showcase rendered from DrewPhi/MicroVoxelProceduralGeneration, default branch frontier-voxel-engine, commit 34b7b94322d99815ceca99c008ebb2548b18190c. Eroded native terrain and vegetation, 6.25 cm cells, regional weather. Includes native motion, depth-animated engine captures, timed weather simulations, and world-data studies. Original music: Lattice.
'''
chapters=[(0,'Frontier'),(450,'The native voxel grid'),(1800,'Habitat atlas'),(2700,'Coast to boreal fringe'),(5400,'Regional weather'),(7200,'Wetlands and tundra'),(8550,'The alpine storm'),(9225,'Glacial ice'),(10125,'Estuary at sunset')]
for (start,title),end in zip(chapters,[i[0] for i in chapters[1:]]+[10800]):
 m+=f'[CHAPTER]\nTIMEBASE=1/60\nSTART={start}\nEND={end}\ntitle={title}\n'
(P/'chapters.ffmeta').write_text(m)
sp.run(['ffmpeg','-nostdin','-hide_banner','-v','warning','-f','concat','-safe','0','-i',str(P/'timeline.ffconcat'),'-i',str(P/'mix.wav'),'-f','ffmetadata','-i',str(P/'chapters.ffmeta'),'-map','0:v:0','-map','1:a:0','-map_metadata','2','-map_chapters','2','-c:v','copy','-c:a','aac','-b:a','320k','-ar','48000','-video_track_timescale','60000','-metadata:s:a:0','title=Lattice / original score and environmental sound','-movflags','+faststart','-y',str(partial)],check=True)
info=json.loads(sp.check_output(['ffprobe','-v','error','-show_format','-show_streams','-show_chapters','-of','json',str(partial)]))
v=next(k for k in info['streams'] if k['codec_type']=='video');a=next(k for k in info['streams'] if k['codec_type']=='audio')
assert (v['nb_frames'],v['r_frame_rate'],v['avg_frame_rate'],v['width'],v['height'],float(v['duration']))==('10800','60/1','60/1',1920,1080,180.)
assert a['sample_rate']=='48000' and a['channels']==2 and abs(float(a['duration'])-180)<.001
assert float(info['format']['duration'])==180 and len(info['chapters'])==len(chapters)
partial.replace(out)
(P/'final-probe.json').write_text(json.dumps(info,indent=2))
print('verified mux',out, out.stat().st_size,flush=True)
