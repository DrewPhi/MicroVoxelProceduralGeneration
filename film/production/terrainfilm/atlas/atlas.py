import os,sys,struct,json,math,subprocess
os.environ.setdefault('MESA_SHADER_CACHE_DIR','/tmp/frontier-relief-shaders')
sys.path.insert(0,'/workspace/terrainfilm')
import numpy as np
from PIL import Image,ImageFont,ImageDraw,ImageFilter
from scipy import ndimage as nd
from egl import *
from pathlib import Path
Pth=Path('/workspace/terrainfilm/atlas'); os.chdir(Pth)
W,H,M=1920,1080,1750
# Map viewport 1240 by 888, intentionally preserves square world-cell aspect.
X,Y,MW,MH=601,90,1240,889
FON='/usr/share/fonts/opentype/urw-base35/'
mono='/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf'
def font(sz,face='reg'):
 return ImageFont.truetype({'reg':FON+'NimbusSans-Regular.otf','bold':FON+'NimbusSans-Bold.otf','serif':FON+'P052-Italic.otf','mono':mono}[face],sz)
def text(d,x,y,t,sz,c,face='reg'):
 d.text((x,y),t,font=font(sz,face),fill=c,anchor='lt')
def letter(d,x,y,t,sz,c,s=2):
 ft=font(sz,'mono')
 for ch in t:
  d.text((x,y),ch,font=ft,fill=c,anchor='lt'); x+=ft.getlength(ch)+s
def rgb(c):return np.array(tuple(bytes.fromhex(c[1:])),dtype=float)
def gradient(values,pal,domain=None):
 nodes=np.linspace(0,1,len(pal)) if domain is None else np.asarray(domain); cc=np.array([rgb(c) for c in pal])
 return np.stack([np.interp(values,nodes,cc[:,i]) for i in range(3)],axis=-1)
with open('/workspace/terraindata/habitat.bin','rb') as f:
 magic,n,x0,z0,dx=struct.unpack('<4sIddd',f.read(32));assert magic==b'FHAB'
 data=np.fromfile(f,dtype=[('bio','u1'),('moist','u1'),('temp','u1'),('wet','u1'),('alt','<f4')]).reshape(n,n)
names=['Ocean','Coast','Desert','Plains','Tundra','Mountains','Woodland','Wetland','Steppe','Arctic tundra','Boreal fringe','Alpine tundra','Rocky alpine','Glacier','Polar desert']
biopal=['#2c535e','#9aa89c','#cd9a6c','#a8aa78','#908981','#817f7d','#507963','#739b94','#ae9262','#af8884','#647f76','#a2a891','#93918f','#d4e5dc','#c6bcc0']
tempal=['#698eaa','#89aaac','#b7bca3','#ceb587','#bb815c','#a45f4c']
moipal=['#c7a173','#ada475','#819d80','#709b91','#527e85','#356678']
cream='#f2efdc';amber='#f0ae73'; muted='#9aaca5';ink='#182c2c';dim='#52716a'
worldside=n*dx
order=[0,1,7,6,10,3,8,2,9,11,5,12,13,14,4]
counts=np.bincount(data['bio'].flatten(),minlength=15)
active=[i for i in order if counts[i]>0]; labels_meta=[]
def up(arr,mode=Image.Resampling.BILINEAR):return np.asarray(Image.fromarray(np.ascontiguousarray(arr)).resize((M,M),mode))
bio=up(data['bio'],Image.Resampling.NEAREST); heights=up(data['alt'])
water=up((data['wet']>0).astype('f4'));temp=up(data['temp'].astype('f4')/255); moist=up(data['moist'].astype('f4')/255)
dz,ex=np.gradient(heights,worldside/M); normal=(.54-ex*.85-dz*.36)/np.sqrt(1+dz**2+ex**2)
local=(heights-nd.gaussian_filter(heights,7))/100
shade=np.clip(.94+.28*(normal-.48)+np.clip(local,-.12,.12),.72,1.24)
g=np.hypot(*np.gradient(heights));cont=np.clip(.78-np.abs((heights+100)%200-100)/(g+.06),0,1)*.26
labelspots={}
res=256
biolow=data['bio'][::4,::4]
placed=[]
for kind,tx,tz in [(13,.25,.36),(9,.33,.61),(10,.61,.29),(8,.67,.57),(6,.74,.68),(2,.49,.54)]:
 z,x=np.mgrid[:res,:res]/res
 mask=(biolow==kind)&(z>.24)&(z<.78)&(x>.135)&(x<.865)
 # Select a true sample within a coherent region that leaves room for the adjacent lettering.
 dt=nd.distance_transform_edt(mask);score=np.minimum(1,dt/3.)*.85-np.hypot(x-tx,z-tz)
 for px,pz in placed:
  score-=18*(np.hypot((x-px)*1.5,z-pz)<.18)
 score[~mask]=-100
 iz,ix=np.unravel_index(np.argmax(score),score.shape)
 if not mask[iz,ix] or score[iz,ix]<-5:continue
 xx,zz=ix*4,iz*4; assert int(data['bio'][zz,xx])==kind
 wx=x0+xx*dx; wz=z0+zz*dx
 labelspots[kind]=(xx/n*M,zz/n*M)
 labels_meta.append({'name':names[kind],'world_x_m':wx,'world_z_m':wz})
 placed.append((xx/n,zz/n))
def mapimg(i):
 if i==0:color=gradient(temp,tempal)
 elif i==1:color=gradient(moist,moipal)
 else:color=np.asarray([rgb(c) for c in biopal])[bio]
 color*=shade[...,None]
 color+=cont[...,None]*np.array([45,41,31])
 # The ocean retains topography and a fixed cool tint on the two continuous climate layers.
 if i<2:color=color*(1-.28*water[...,None])+np.array([50,88,96])*.28*water[...,None]
 img=Image.fromarray(np.uint8(np.clip(color,0,255))).convert('RGBA');ol=Image.new('RGBA',img.size);d=ImageDraw.Draw(ol)
 for km in range(-60,70,10):
  p=round((km*1000-x0)*M/worldside);mx=(km%20==0)
  d.line((p,0,p,M),fill=(225,231,207,59 if mx else 24),width=2 if mx else 1)
  d.line((0,p,M,p),fill=(225,231,207,59 if mx else 24),width=2 if mx else 1)
  if mx:
   # Fine registration crosses at geographic grid intersections.
   for kmz in range(-40,50,20):
    v=round((kmz*1000-z0)*M/worldside)
    for ax,ay in [(6,0),(0,6)]:d.line((p-ax,v-ay,p+ax,v+ay),fill=(242,244,217,132),width=2)
 img=Image.alpha_composite(img,ol)
 if i==2:
  d=ImageDraw.Draw(img)
  for k,(xx,zz) in labelspots.items():
   side=-1 if xx>M*.69 else 1
   name=names[k]
   ft=font(29,'bold');ww=ft.getlength(name);xx2=xx+side*27;zz2=zz-27
   d.line((xx,zz,xx2,zz2,xx2+side*12,zz2),fill=(25,40,39),width=5)
   d.line((xx,zz,xx2,zz2,xx2+side*12,zz2),fill=(242,239,213),width=2)
   d.ellipse((xx-5,zz-5,xx+5,zz+5),fill=(245,210,155),outline=(40,50,43),width=2)
   q=xx2+side*17-(ww if side<0 else 0)
   d.text((q,zz2),name,font=ft,anchor='lm',fill=(246,244,224),stroke_width=3,stroke_fill=(45,57,49))
 return img.convert('RGB')

def ui(i):
 bg=Image.new('RGB',(W,H),ink);d=ImageDraw.Draw(bg)
 # Outer folio aligns with chapter typography used in the rest of the film.
 letter(d,80,64,'FRONTIER   /   ERODED WORLD',19,amber,1.55)
 text(d,75,142,'Habitat',107,cream,'bold');text(d,75,240,'atlas',107,cream,'bold')
 d.line((83,368,544,368),fill=dim,width=1)
 ttl=['Temperature','Moisture','Biome classes'][i]
 text(d,82,402,ttl,53,cream,'serif')
 if i<2:
  datafield=data['temp' if i==0 else 'moist']/255
  pal=[tempal,moipal][i];hist,edges=np.histogram(datafield,bins=48,range=(0,1));v=hist/hist.max()
  left,top,width,hh=85,564,445,197
  for tick in [0,.25,.5,.75,1]:
   yy=top+hh-round(tick*hh);d.line((left,yy,left+width,yy),fill='#28403d',width=1)
  for j in range(48):
   x1=left+j*width/48;yy=top+hh-v[j]*hh
   col=tuple(gradient(np.float32(j/47),pal).astype('u1'))
   d.rectangle((round(x1),yy,round(x1+width/48-1),top+hh),fill=col)
  for j in range(width):
   col=tuple(gradient(np.float32(j/(width-1)),pal).astype('u1'));d.line((left+j,top+hh+10,left+j,top+hh+20),fill=col,width=1)
  text(d,left,top+hh+40,'Cold' if i==0 else 'Dry',25,cream)
  right='Warm' if i==0 else 'Wet';w=font(25).getlength(right);text(d,left+width-w,top+hh+40,right,25,cream)
  letter(d,85,515,'SAMPLE DISTRIBUTION',16,muted,1.4)
 else:
  displayed=[*active];rows=(len(displayed)+1)//2
  for j,k in enumerate(displayed):
   col=j//rows;row=j%rows;xx=85+col*228;yy=503+row*40
   d.rectangle((xx,yy+5,xx+15,yy+20),fill=biopal[k]);text(d,xx+28,yy,names[k],24,cream)
 d.line((83,869,544,869),fill=dim,width=1)
 letter(d,84,904,'SEED',16,muted,1.6);letter(d,182,903,'1601932663',19,cream,1.)
 letter(d,84,948,'GRID',16,muted,1.6);letter(d,182,947,'128 M',19,cream,1.)
 # Field index above the map, framing and geographic scale below it.
 letter(d,X,55,['SURFACE TEMPERATURE','REGIONAL MOISTURE','SAMPLED HABITATS'][i],17,cream,1.6)
 rt='WORLD X / Z';text(d,X+MW-font(17,'mono').getlength(rt),55,rt,17,muted,'mono')
 d.rectangle((X-1,Y-1,X+MW,Y+MH),outline=dim,width=1)
 letter(d,X,1006,'20 KM',17,cream,1.1)
 letter(d,X+355,1007,'GRID INTERVAL   10 KM',15,muted,.8)
 rt='SAMPLE DOMAIN   131.1 × 131.1 KM';tw=font(16,'mono').getlength(rt);text(d,X+MW-tw,1008,rt,16,muted,'mono')
 return bg
for i,nm in enumerate(['warmth','moisture','habitats']):
 im=mapimg(i);im.save(nm+'-map.png');ui(i).save(nm+'-ui.png')
info={'seed':1601932663,'world':'Eroded','source':'FbmTerrain::sample_fields','world_x0_m':x0,'world_z0_m':z0,'spacing_m':dx,'samples_per_side':n,'biomes':{names[k]:int(counts[k]) for k in active},'map_labels':labels_meta}
open('atlas-metadata.json','w').write(json.dumps(info,indent=2))
print(json.dumps(info),flush=True)
