from design import *
import numpy as np
def label(name,tag,title,sub='',place='bl',size=69):
 im=new()
 # A feathered scrim holds type against both sky and dark terrain. Only the near corner is affected.
 xx=np.clip(1-np.arange(W)/1290,0,1)**.7
 yy=np.clip((np.arange(H)-570)/455,0,1)**.8
 if place=='tl':yy=yy[::-1].copy()
 a=(158*yy[:,None]*xx[None,:]).astype('u1')
 bg=Image.new('RGBA',(W,H),(8,20,23));bg.putalpha(Image.fromarray(a));im.alpha_composite(bg)
 d=ImageDraw.Draw(im);y=805 if place=='bl' else 89
 d.rectangle((100,y+12,141,y+16),fill=amber)
 lettering(d,(161,y-2),tag.upper(),20,cream,2.5)
 d.text((97,y+44),title,font=font(B,size),fill=cream,stroke_width=0)
 if sub:d.text((101,y+141),sub,font=font(N,31),fill=cream)
 im.save(P/f'{name}.png')
def scale():
 im=new();d=ImageDraw.Draw(im);lettering(d,(106,228),'TERRAIN GRID',24,amber,3.2)
 d.text((99,311),'6.25 cm',font=font(B,125),fill=cream)
 d.line((106,508,728,508),fill=(215,226,209,125),width=2)
 d.text((108,558),'Sixteen cells span one metre.',font=font(N,36),fill=cream)
 d.text((108,618),'4,096 fill a cubic metre.',font=font(N,36),fill=cream)
 im.save(P/'cell-title.png')
scale()
label('glacial-title','Terrain study  /  Eroded','Glacial massif','9.21 km across   /   Seed 1601932663')
label('river-title','Terrain study  /  Drainage','Watershed','25 m contour interval',place='tl')
label('dam-title','Fluid simulation  /  ¼ speed','Dam release','3,895 water voxels',place='tl',size=62)
label('skyhawk-title','Aircraft studio','Skyhawk 172S',size=63)
label('panel-title','Cockpit detail','Flight instruments','Local hardware grid   /   7.8125 mm',place='bl',size=57)
label('da-title','Aircraft studio','Diamond DA62',size=63)
label('bath-title','Terrain study  /  Seed 19','Below sea level','10 m seabed contours')
label('woods-title','Terrain study  /  Native vegetation','River confluence','18,321 placed plants',size=65)
label('bond-title','Material simulation','Bond fracture','Voxel bodies retain their original pigments.',place='tl',size=62)
label('flight-title','In-engine flight','Above the valley',size=61)
label('trail-title','In-engine terrain','Alpine trail',size=62)
def world(name,title,tag='Eroded  /  Native terrain',sub=''):
 label('bio-'+name,tag,title,sub,size=64)
for args in [('tundra','Arctic tundra','Cold habitats','Low heath and exposed rock'),('alpine','Alpine tundra','Highlands'),('glacier','Glacier','Highlands','Perennial ice occupies editable cells above the bedrock.'),('woodland','Woodland','Native vegetation','Branches, crowns and ground cover share the terrain grid.'),('boreal','Boreal fringe','Cold habitats'),('steppe','Steppe','Dry habitats'),('dunes','Desert dunes','Dry habitats'),('coast','Coast','Waterline'),('ocean','Open ocean','Waterline'),('polar','Polar desert','Cold habitats'),('rocky','Rocky alpine','Highlands'),('pond','Pond margin','Inland water'),('wetland','Wetland','Inland water'),('plains','Plains','Open country'),('storm','Weather over woodland','Regional weather'),('rain','Rain band','Regional weather')]: world(*args)
