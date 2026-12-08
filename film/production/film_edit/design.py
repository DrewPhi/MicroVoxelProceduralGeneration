from pathlib import Path
from PIL import Image,ImageDraw,ImageFont
import numpy as np
from scipy.ndimage import map_coordinates,gaussian_filter
import struct
P=Path('/workspace/film_edit')
F='/usr/share/fonts/opentype/urw-base35'
B=f'{F}/NimbusSans-Bold.otf'
N=f'{F}/NimbusSans-Regular.otf'
S=f'{F}/P052-Italic.otf'
M='/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf'
W,H=1920,1080
def font(f,size):return ImageFont.truetype(f,size)
def lettering(draw,xy,txt,size,color,spacing=2,f=M):
 x,y=xy;ft=font(f,size)
 for c in txt:
  draw.text((x,y),c,font=ft,fill=color,anchor='la');x+=ft.getlength(c)+spacing
def new():return Image.new('RGBA',(W,H))
def map_art():
 b=open('/workspace/terraindata/glacial.dem','rb').read();n=struct.unpack_from('<I',b,4)[0];a=np.frombuffer(b[32:],dtype=[('h','<f4'),('a','<f4'),('co','u1',4)]).reshape(n,n)['h']
 w,h=3000,1700; out=np.empty((h,w,3),np.uint8)
 for y0 in range(0,h,100):
  yy,xx=np.mgrid[y0:min(y0+100,h),:w];xx=xx/(w-1)-.5; yy=yy/(h-1)-.5
  ix=(.53+xx*.85+yy*.15)*(n-1); iz=(.45+yy*.51-xx*.17)*(n-1)
  he=map_coordinates(a,[iz,ix],order=1,mode='reflect')
  grad=np.hypot(*np.gradient(he))+1e-5
  rel=np.clip((he-a.min())/(a.max()-a.min()),0,1)
  def lines(gap,width):
   dist=abs((he+gap*.5)%gap-gap*.5)/grad
   return np.clip(width+.5-dist,0,1)
  major=lines(160,1.15);minor=lines(32,.6)
  slope=np.clip(((np.gradient(he,axis=1)*-.6+np.gradient(he,axis=0)*-.9)/2),-1,1)
  light=(.5+.50*np.clip(xx+.45,0,1))
  rng=np.random.default_rng(661+y0)
  ink=(rel*.11+(.65+.35*slope)*.19+major*.49+minor*.22)*light
  spec=np.stack([11+85*ink,23+115*ink,25+99*ink],axis=2)
  out[y0:y0+len(yy)]=np.clip(spec+rng.normal(0,.55,he.shape)[:,:,None],0,255).astype('u1')
 Image.fromarray(out).save(P/'map.jpg',quality=96)
def mark(d,x,y,scale,c):
 # Three ascending topographic strokes.
 for n in range(3):
  px=x+n*10*scale;py=y-n*8*scale
  d.line([(px,py+15*scale),(px+17*scale,py),(px+28*scale,py+9*scale)],width=max(1,round(3*scale)),fill=c)
cream='#f5f1df';amber='#f4ae69';ink='#192d2d'
def titles():
 # Separate plates allow the title and folio line to arrive on separate beats.
 for outro in (False,True):
  name='end' if outro else 'open'
  im=new();d=ImageDraw.Draw(im)
  mark(d,122,174,1.45,amber)
  lettering(d,(216,155),'MICROVOXEL PROCEDURAL GENERATION',22,cream,3)
  im.save(P/f'{name}-flag.png')
  im=new();d=ImageDraw.Draw(im)
  lettering(d,(112,345),'FRONTIER',214,cream,0,B)
  d.line((126,665,1700,665),fill=(228,235,216,110),width=1)
  lettering(d,(125,706),('DREWPHI  /  FRONTIER ENGINE' if outro else 'A MICROVOXEL ENGINE'),25,amber,3.4)
  if outro:d.text((123,768),'github.com/DrewPhi/MicroVoxelProceduralGeneration',font=font(N,37),fill=cream)
  else:d.text((123,766),'The Eroded world in 6.25 cm voxels.',font=font(S,52),fill=cream)
  im.save(P/f'{name}-title.png')
def plantplate():
 im=new();d=ImageDraw.Draw(im)
 lettering(d,(105,191),'NATIVE FLORA',23,'#4a5d49',3.2)
 d.text((100,275),'Rowan',font=font(S,160),fill='#263b32')
 d.line((110,491,704,491),fill='#969b87',width=2)
 lettering(d,(109,528),'22,594 VOXELS',25,'#394f43',2)
 d.text((108,600),'Wood, leaf and blossom occupy',font=font(N,34),fill=ink)
 d.text((108,648),'the same 6.25 cm grid.',font=font(N,34),fill=ink)
 im.save(P/'rowan-title.png')
if __name__=='__main__':map_art();titles();plantplate()
