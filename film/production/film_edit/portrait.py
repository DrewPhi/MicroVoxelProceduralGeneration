import sys,os,subprocess as sp,json
from pathlib import Path
import numpy as np
from PIL import Image
from scipy.ndimage import median_filter,gaussian_filter
sys.path.insert(0,'/workspace/terrainfilm')
from egl import *
src=Path(sys.argv[1]);target=Path(sys.argv[2]);frames=int(sys.argv[3]);mode=int(sys.argv[4]);W,H=1920,1080
os.environ['MESA_SHADER_CACHE_DIR']='/workspace/film_edit/.mesacache'
meta=json.loads(src.with_suffix('.capture.json').read_text());img=np.array(Image.open(src).convert('RGB'));h,w=img.shape[:2]
dep=src.with_suffix('.depth.f32');validdepth=False
if dep.exists():
 z=np.fromfile(dep,dtype='<f4').reshape(h,w);assert np.isfinite(z).all()
 dp=1/meta['near']*(1-z)+z/meta['far']
 validdepth=np.quantile(dp,.95)>.001 and dp.std()>1e-5
 if validdepth:
  # Suppress single-pixel outliers where a lateral move uncovers the sky.
  dp=gaussian_filter(median_filter(dp,size=3),.72).clip(0,1.8)
 else:dp=np.zeros_like(z)
else:dp=np.zeros((h,w),'f')
print(src.name, 'depth valid',validdepth,'minmax',float(dp.min()),float(dp.max()),flush=True)
setup(W,H)
vs='#version 330\nvoid main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);gl_Position=vec4(p*2.-1.,0,1);}'
fs='''#version 330
uniform sampler2D lettering;uniform float dur;uniform sampler2D clr;uniform sampler2D depthmap; uniform float t,variant;out vec4 col;
void main(){
 vec2 screen=gl_FragCoord.xy/vec2(1920,1080);
 float p=t-.5;
 float flip=variant<0.?-1.:1.;
 float style=abs(variant);
 float k=style==2.?1.-t:t;
 float zoom=1.07+.055*k;
 vec2 ctr=vec2(.50+flip*.047*p,.50-.016*p);
 vec2 uv=(screen-.5)/zoom+ctr;
 vec2 inv=uv;vec2 move=vec2(flip*.097*p,.018*p);
 for(int j=0;j<3;j++){
  float depth=texture(depthmap,inv).r;
  vec2 offset=clamp(move*depth,vec2(-.017),vec2(.017));
  inv=uv+offset;
 }
 vec3 raw=texture(clr,inv).rgb;
 vec4 l=texture(lettering,screen);
 float fade=smoothstep(.12,.48,t*dur)*(1.-smoothstep(min(4.8,dur-.55),min(5.2,dur-.14),t*dur));
 col=vec4(mix(raw,l.rgb,l.a*fade),1.);
}
'''
pr=shader(vs,fs); va=name(gl('GenVertexArrays',None,I,P));gl('BindVertexArray',None,U)(va)
def loc(s):return gl('GetUniformLocation',I,U,C.c_char_p)(pr,s.encode())
def tex(i,data,internal,fmt,typ):
 gl('ActiveTexture',None,U)(33984+i)
 t=name(gl('GenTextures',None,I,P));gl('BindTexture',None,U,U)(3553,t)
 for k,v in [(10241,9729),(10240,9729),(10242,33071),(10243,33071)]:gl('TexParameteri',None,U,U,I)(3553,k,v)
 data=np.ascontiguousarray(data);gl('PixelStorei',None,U,I)(3317,1)
 gl('TexImage2D',None,U,I,I,I,I,I,U,U,P)(3553,0,internal,data.shape[1],data.shape[0],0,fmt,typ,data.ctypes.data)
tex(0,img,32849,6407,5121);tex(1,dp.astype('f'),33326,6403,5126)
label=np.array(Image.open(sys.argv[5]).convert('RGBA')) if len(sys.argv)>5 else np.zeros((1,1,4),'u1')
tex(2,label,32856,6408,5121)
gl('Uniform1f', None,I,F)(loc('dur'),frames/60.)
for i,s in enumerate(('clr','depthmap','lettering')):gl('Uniform1i',None,I,I)(loc(s),i)
gl('Viewport',None,I,I,I,I)(0,0,W,H); tloc=loc('t');gl('Uniform1f', None,I,F)(loc('variant'),mode)
read=gl('ReadPixels',None,I,I,I,I,U,U,P);draw=gl('DrawArrays',None,U,I,I);uni=gl('Uniform1f',None,I,F);pix=np.empty((H,W,4),'u1')
tmp=target.with_suffix('.partial.mp4')
proc=sp.Popen(['ffmpeg','-hide_banner','-v','error','-filter_threads','1','-f','rawvideo','-pix_fmt','rgba','-s','1920x1080','-r','60','-i','-','-an','-vf','scale=out_color_matrix=bt709,format=yuv420p','-c:v','libx264','-threads','2','-preset','veryfast','-crf','17','-profile:v','high','-level','4.2','-g','120','-video_track_timescale','60000','-colorspace','bt709','-color_trc','bt709','-color_primaries','bt709','-y',str(tmp)],stdin=sp.PIPE)
for k in range(frames):
 uni(tloc,k/max(1,frames-1));draw(4,0,3);read(0,0,W,H,6408,5121,pix.ctypes.data);proc.stdin.write(pix.data)
proc.stdin.close();assert proc.wait()==0;tmp.replace(target)
