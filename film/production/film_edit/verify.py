from pathlib import Path
import subprocess as sp,time,json,io,itertools
from PIL import Image,ImageDraw,ImageFont
import numpy as np
P=Path('/workspace/film_edit');f=Path('/workspace/Deliverables/Frontier-The-Eroded-World-1080p60.mp4')
while not f.exists():time.sleep(4)
# Decode every frame and take a fingerprint of each displayed image at thumbnail scale.
cmd=['ffmpeg','-nostdin','-v','error','-xerror','-threads','3','-filter_threads','2','-i',str(f),'-map','0:v:0','-vf','scale=160:90:flags=area','-pix_fmt','rgb24','-f','framemd5',str(P/'frame-check.md5'),'-map','0:a:0','-f','null','-','-y']
sp.run(cmd,check=True)
records=[l.split(',') for l in (P/'frame-check.md5').read_text().splitlines() if l and not l.startswith('#')]
assert len(records)==10800,len(records)
hashes=[r[-1].strip() for r in records]
longest=max(len(list(g)) for _,g in itertools.groupby(hashes));unique=len(set(hashes))
dts=np.array([int(x[2]) for x in records]);assert np.all(np.diff(dts)==1),np.unique(np.diff(dts))
scenes=json.loads((P/'timeline.json').read_text());w,h=300,169;sheet=Image.new('RGB',(4*w,((len(scenes)+3)//4)*(h+30)),(19,34,33));d=ImageDraw.Draw(sheet)
label=ImageFont.truetype('/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf',13)
for i,(name,st,n) in enumerate(scenes):
 secs=(st+n*.44)/60;img=sp.check_output(['ffmpeg','-v','error','-threads','1','-ss',f'{secs:.6f}','-i',str(f),'-frames:v','1','-vf',f'scale={w}:{h}','-c:v','mjpeg','-threads','1','-f','image2pipe','-']);part=Image.open(io.BytesIO(img))
 x=i%4*w;y=i//4*(h+30);sheet.paste(part,(x,y));d.text((x+6,y+h+5),f'{int(st//3600)}:{int(st//60)%60:02d}   {name}',font=label,fill='#f6f0df')
sheet.save(P/'master-sheet.jpg',quality=90)
print(json.dumps({'frames_completely_decoded':len(records),'unique_thumbnail_hashes':unique,'longest_consecutive_identical_frames':longest,'shots':len(scenes),'size_bytes':f.stat().st_size}),flush=True)
