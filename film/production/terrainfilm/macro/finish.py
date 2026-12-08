from pathlib import Path
import time,sys,subprocess,math,json
import numpy as np
from PIL import Image,ImageFilter,ImageEnhance,ImageFile
base=Path(__file__).resolve().parent;folder=base/'floral';frames=225;w,h=1024,576
def grade(i,path):
 im=Image.open(path).convert('RGB')
 depth=np.fromfile(path.with_suffix('.depth.f32'),'f4').reshape(h,w)
 inv=(1-depth)/.025+depth/160.
 t=i/(frames-1);r=np.clip((t-.04)/.65,0,1);r=r*r*(3-2*r)
 # Shift focus from the near violet tips to the taller light petals as the camera orbits.
 focus=(1-r)*.96+r*(1.68-.18*t)
 circle=np.abs(inv-1/focus)*10.7
 # Recombine blur scales by depth. Reduce blur immediately around the plane of focus.
 circle=np.clip((circle-.37)*1.15,0.,8.)
 out=im
 for prev,radius in [(0.,1.35),(1.35,3.6),(3.6,7.8)]:
  weight=np.uint8(255*np.clip((circle-prev)/(radius-prev),0,1))
  out=Image.composite(im.filter(ImageFilter.GaussianBlur(radius)),out,Image.fromarray(weight))
 return out
if len(sys.argv)>1:
 grade(int(sys.argv[1]),folder/(sys.argv[1].zfill(5)+'.png')).save(base/'floral-preview.jpg',quality=96)
else:
 dest=base.parent/'native-flower.mp4';out=dest.with_suffix('.partial.mp4')
 proc=subprocess.Popen(['ffmpeg','-y','-v','error','-f','rawvideo','-pix_fmt','rgb24','-s',f'{w}x{h}','-r','60','-i','pipe:0','-filter_threads','1','-vf','scale=1920:1080:flags=lanczos:out_color_matrix=bt709,format=yuv420p','-c:v','libx264','-threads','2','-preset','veryfast','-crf','15','-g','120','-video_track_timescale','60000','-colorspace','bt709','-color_trc','bt709','-color_primaries','bt709','-movflags','+faststart',str(out)],stdin=subprocess.PIPE)
 for i in range(frames):
  file=folder/f'{i:05d}.png'
  while True:
   if file.exists():
    try:frame=grade(i,file);break
    except OSError:pass
   time.sleep(.35)
  proc.stdin.write(frame.tobytes())
  if i%30==0:print(i,flush=True)
 proc.stdin.close();assert not proc.wait();out.replace(dest)
