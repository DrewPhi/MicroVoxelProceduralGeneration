from PIL import Image,ImageDraw,ImageFont
import numpy as np
P='/usr/share/fonts/opentype/urw-base35/'
regular=P+'NimbusSans-Regular.otf'; bold=P+'NimbusSans-Bold.otf'; it=P+'P052-Italic.otf';roman=P+'P052-Roman.otf';mono='/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf'
paper=(225,231,209); ink=(15,30,32); muted=(155,179,167); ochre=(241,181,114)
im=Image.new('RGB',(1920,1080),ink); d=ImageDraw.Draw(im)
def txt(x,y,s,face,sz,co=paper,anchor='lt'):
 d.text((x,y),s,font=ImageFont.truetype(face,sz),fill=co,anchor=anchor)
def track(x,y,s,sz=17,co=muted,step=1.7):
 f=ImageFont.truetype(mono,sz)
 for c in s:
  d.text((x,y),c,font=f,fill=co,anchor='lt');x+=f.getlength(c)+step
track(60,56,'SURFACE PRECIPITATION',22,paper,2)
txt(1264,57,'WIND AT 10 KM',mono,19,muted,'rt')
d.line((60,95,1260,95),fill=(70,98,92),width=1)
# Map spans 3,072 by 2,304 km. Scale bar length is 195.3125 screen pixels for 500 km.
d.line((60,1034,255,1034),fill=muted,width=2)
for x in [60,255]:d.line((x,1028,x,1035),fill=muted,width=2)
txt(274,1025,'500 km',mono,19,muted)
txt(1260,1025,'ISOBARS  /  2 hPa',mono,18,muted,'rt')
x=1331
track(x,60,'ERODED WORLD',19,ochre,2.6)
txt(x,133,'Regional',roman,93)
txt(x,234,'weather',it,93)
d.line((x,357,1850,357),fill=(105,124,112),width=1)
track(x,393,'DAY 183',20,paper,1.7)
txt(x+517,396,'LOCAL SOLAR TIME',mono,16,muted,'rt')
txt(x,506,'Arctic tundra',regular,33,paper)
txt(x,550,'43° N  /  seed 1601932663',mono,18,muted)
d.line((x,606,1850,606),fill=(81,103,94),width=1)
track(x,634,'RAIN RATE',19,paper,1.4)
txt(1850,636,'mm/h',mono,18,muted,'rt')
xs=x;ys=681
stops=[(34,75,78),(48,149,145),(133,206,146),(230,218,103),(239,124,65),(213,71,69)]
for j in range(520):
 tt=j/519*(len(stops)-1);i=min(4,int(tt));f=tt-i
 c=tuple(int((1-f)*a+f*b) for a,b in zip(stops[i],stops[i+1]));d.line((x+j,ys,x+j,ys+14),fill=c)
for i,label in enumerate(['0.1','0.5','2','5','12','25+']):
 xx=x+i*104;txt(xx,712,label,mono,17,muted,'lt' if i==0 else ('rt' if i==5 else 'mt'))
track(x,785,'CLOUD SECTION',19,paper,1.4)
txt(1850,786,'A — B',mono,18,muted,'rt')
# Section plot [1331,831] to [1787,1001]. Altitude is exaggerated compared with width.
for y,name in [(834,'18'),(913,'9'),(987,'0')]:txt(1805,y,name,mono,15,muted)
txt(1804,1015,'km MSL',mono,13,muted)
for xx,yy,lab in [(1331,1015,'W'),(1788,1015,'E')]:txt(xx,yy,lab,mono,14,muted,'lt' if lab=='W' else 'rt')
np.asarray(im).tofile('base.rgb')
# A transparent label placed once on top of the field.
im=Image.new('RGBA',(1200,900));d=ImageDraw.Draw(im)
txt(21,443,'A',mono,17,paper);txt(1178,443,'B',mono,17,paper,'rt')
for xx in (12,1188):d.ellipse((xx-2,448,xx+2,452),fill=ochre)
d.ellipse((595,445,605,455),outline=ochre,width=2)
d.ellipse((598,448,602,452),fill=paper)
d.line((606,445,621,430,630,430),fill=ochre,width=1)
txt(636,415,'Tundra site',regular,22,paper)
# North arrow.
d.polygon(((1157,35),(1151,60),(1157,55)),fill=paper);d.polygon(((1157,35),(1163,60),(1157,55)),fill=muted)
txt(1157,13,'N',mono,15,paper,'mt')
np.asarray(im).tofile('labels.rgba')
# Fixed-width clock glyph atlas.
im=Image.new('L',(11*59,65)); d=ImageDraw.Draw(im)
for i,c in enumerate('0123456789:'):
 txt(i*59,0,c,mono,66,255)
np.asarray(im).tofile('clock.a')
