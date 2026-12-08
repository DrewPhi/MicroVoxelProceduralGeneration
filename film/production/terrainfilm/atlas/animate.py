import sys,os,math,subprocess
from pathlib import Path
os.chdir(Path(__file__).resolve().parent)
sys.path.insert(0,'/workspace/terrainfilm')
from egl import *
import numpy as np
from PIL import Image
W,H=1920,1080;setup(W,H)
vs='#version 330\nconst vec2 verts[3]=vec2[3](vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.));void main(){gl_Position=vec4(verts[gl_VertexID],0.,1.);}'
fs='''#version 330
uniform sampler2D map0,map1,map2,ui0,ui1,ui2;
uniform float tm;
out vec4 final;
float trans(float t,float x,float begin,float end){float phase=clamp((t-begin)/(end-begin),0.,1.);phase=phase*phase*(3.-2.*phase);return smoothstep(x-.023,x+.023,phase*1.06-.03);}
void main(){
 // Pbuffer origin y=0 is the first encoded scanline, so this is top-origin art.
 vec2 p=gl_FragCoord.xy;
 vec2 norm=p/vec2(1920.,1080.);
 vec2 q=(p-vec2(601.,90.))/vec2(1240.,889.);
 float progress=tm/15.;
 float s=.961-.115*progress;
 vec2 center=mix(vec2(.489,.458),vec2(.515,.522),progress);
 vec2 uv=center+(q-.5)*s*vec2(1.,889./1240.);
 float u1=smoothstep(3.85,4.28,tm),u2=smoothstep(7.65,8.08,tm);
 vec3 c=mix(mix(texture(ui0,norm).rgb,texture(ui1,norm).rgb,u1),texture(ui2,norm).rgb,u2);
 if(min(q.x,q.y)>=0. && max(q.x,q.y)<1.){
  float a=trans(tm,q.x,3.45,4.75),b=trans(tm,q.x,7.08,8.67);
  c=mix(mix(texture(map0,uv).rgb,texture(map1,uv).rgb,a),texture(map2,uv).rgb,b);
  float shad=min(min(q.x,1.-q.x),min(q.y,1.-q.y));
  c*=.935+.065*smoothstep(0.,.08,shad);
  float highlight=(a*(1.-a)+b*(1.-b))*1.5;
  c=mix(c,vec3(1.,.78,.52),highlight*.65);
 }
 // Draw the distance scale to match the moving map magnification.
 float lx=676.,rx=lx+1240.*20000./(131072.*s);
 if(p.x>lx&&p.x<rx&&abs(p.y-1015.)<1.)c=vec3(.79,.83,.75);
 if((abs(p.x-lx)<1.||abs(p.x-rx)<1.)&&abs(p.y-1015.)<4.)c=vec3(.79,.83,.75);
 final=vec4(c,1.);
}'''
pr=shader(vs,fs);unit=gl('ActiveTexture',None,U);loc=gl('GetUniformLocation',I,U,C.c_char_p)
def tex(idx,name_,path):
 unit(33984+idx);te=name(gl('GenTextures',None,I,P));gl('BindTexture',None,U,U)(3553,te)
 img=np.asarray(Image.open(path).convert('RGBA'))
 gl('TexImage2D',None,U,I,I,I,I,I,U,U,P)(3553,0,32856,img.shape[1],img.shape[0],0,6408,5121,img.ctypes.data)
 param=gl('TexParameteri',None,U,U,I)
 for k,val in [(10241,9729),(10240,9729),(10242,33071),(10243,33071)]:param(3553,k,val)
 gl('Uniform1i',None,I,I)(loc(pr,name_.encode()),idx)
for i,v in enumerate(['warmth','moisture','habitats']):
 tex(i,'map'+str(i),v+'-map.png');tex(3+i,'ui'+str(i),v+'-ui.png')
v=name(gl('GenVertexArrays',None,I,P));gl('BindVertexArray',None,U)(v);gl('Viewport',None,I,I,I,I)(0,0,W,H)
buf=np.empty((H,W,4),'u1');read=gl('ReadPixels',None,I,I,I,I,U,U,P);draw=gl('DrawArrays',None,U,I,I)
def frame(i):
 gl('Uniform1f',None,I,F)(loc(pr,b'tm'),i/60);draw(4,0,3);read(0,0,W,H,6408,5121,buf.ctypes.data)
if len(sys.argv)>1 and sys.argv[1]=='preview':
 for i in [120,350,700]:
  frame(i);Image.fromarray(buf).convert('RGB').resize((1152,648),Image.Resampling.LANCZOS).save('atlas-'+str(i)+'.jpg',quality=94)
else:
 proc=subprocess.Popen(['ffmpeg','-v','error','-y','-f','rawvideo','-pix_fmt','rgba','-s','1920x1080','-r','60','-i','pipe:0','-filter_threads','1','-vf','scale=out_color_matrix=bt709:out_range=tv,format=yuv420p','-c:v','libx264','-threads','2','-preset','ultrafast','-crf','13','-color_primaries','bt709','-colorspace','bt709','-color_trc','bt709','-movflags','+faststart','/workspace/terrainfilm/habitat-atlas.mp4'],stdin=subprocess.PIPE)
 for i in range(900):
  frame(i);proc.stdin.write(buf.data)
  if i%180==0:print(i,flush=True)
 proc.stdin.close();assert not proc.wait()
