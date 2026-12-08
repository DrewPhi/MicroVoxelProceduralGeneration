from pathlib import Path
import json,numpy as np
from PIL import Image,ImageDraw,ImageFont
root=Path(__file__).parent
hi=np.memmap(root/'glacier-4k.linear_rgb.f32',dtype='<f4',mode='r',shape=(2160,3840,3))
mean=hi.reshape(1080,2,1920,2,3).mean((1,3),dtype=np.float32)
v=np.where(mean<=.0031308,mean*12.92,1.055*np.maximum(0.,mean)**(1/2.4)-.055)
dst=np.clip(np.round(v*255.),0,255).astype(np.uint8)
Image.fromarray(dst).save(root/'glacier-supersampled-1080.png',compress_level=5)
base=np.asarray(Image.open(root/'glacier-depth.png').convert('RGB'))
weight=np.array([.2126,.7152,.0722],dtype=np.float32)
out=[]
for label,box in [('snow slope',(1470,615,1890,935)),('distant crags',(220,322,640,642))]:
 x,y,r,b=box
 ims=[im[y:b,x:r] for im in (base,dst)]
 ratio=[]
 for im in ims:
  lum=im@weight
  ratio.append(float((np.abs(np.diff(lum,axis=0)).mean()+np.abs(np.diff(lum,axis=1)).mean())/2))
 out.append({'region':label,'rect_xyxy':box,'mean_abs_neighbor_luma_difference_0_255':ratio,'reduction_percent':100*(1-ratio[1]/ratio[0])})
 a=Image.new('RGB',(2*(r-x),b-y+34),(24,27,31))
 dr=ImageDraw.Draw(a); font=ImageFont.truetype('/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf',14)
 dr.text((12,8),'1920 × 1080 original',font=font);dr.text((r-x+12,8),'3840 × 2160 averaged to 1920 × 1080',font=font)
 for i,im in enumerate(ims):a.paste(Image.fromarray(im),(i*(r-x),34))
 a.save(root/('glacier-comparison-'+label.replace(' ','-')+'.png'))
j0,j1=[json.loads((root/(s+'.capture.json')).read_text()) for s in ['glacier-depth','glacier-4k']]
for field in ['eye','target','fov_y_degrees','samples','seed','vegetation','native_voxel_m','native_shading_filter','terrain_recipe','source_version']:
 if j0[field]!=j1[field]:print('CHECK',field)
print(json.dumps(out,indent=2));(root/'comparison-metrics.json').write_text(json.dumps(out,indent=2))
