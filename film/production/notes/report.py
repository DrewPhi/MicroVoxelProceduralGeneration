from pathlib import Path
import sys
import io,json,math
import numpy as np
from PIL import Image,ImageDraw
from reportlab.pdfgen import canvas
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.lib.utils import ImageReader
from reportlab.lib.colors import HexColor
from reportlab.platypus import Paragraph
from reportlab.lib.styles import ParagraphStyle
P = Path(__file__).resolve().parent
A = P / 'figures'
D = Path(sys.argv[1]) if len(sys.argv) > 1 else P
D.mkdir(parents=True, exist_ok=True)
S='/usr/share/fonts/truetype/open-sans/'
for k,f in [('Sans','OpenSans-Regular.ttf'),('Bold','OpenSans-Bold.ttf')]:
 pdfmetrics.registerFont(TTFont(k,S+f))
pdfmetrics.registerFont(TTFont('Mono','/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf'))
pdfmetrics.registerFont(TTFont('Serif','/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf'))
W,H=1024,720;M=54;C=(W-2*M-36)/2
c=canvas.Canvas(str(D/'Frontier-Visual-Development-Notes.pdf'),pagesize=(W,H),pageCompression=1)
c.setTitle('Frontier | Visual development notes');c.setSubject('Native Eroded capture review, commit 34b7b94')
ink='#1d332e';secondary='#455c54';cream='#f6f3e9';dark='#142c2c';blue='#28665d';line='#bcc8bc'
ref='https://github.com/DrewPhi/MicroVoxelProceduralGeneration/blob/34b7b94322d99815ceca99c008ebb2548b18190c/frontier/'
def txt(x,y,s,size=12,font='Sans',color=ink):
 c.setFillColor(HexColor(color));c.setFont(font,size);c.drawString(x,H-y,s)
def rule(x0,y,x1,col=line):
 c.setLineWidth(.8);c.setStrokeColor(HexColor(col));c.line(x0,H-y,x1,H-y)
def para(x,y,s,w,size=14,leading=21,color=ink,font='Sans'):
 st=ParagraphStyle('_',fontName=font,fontSize=size,leading=leading,textColor=HexColor(color))
 obj=Paragraph(s,st);_,h=obj.wrap(w,900);obj.drawOn(c,x,H-y-h);return y+h
def link(x,y,title,url):
 txt(x,y,title,10,'Mono',blue);ww=pdfmetrics.stringWidth(title,'Mono',10);c.linkURL(url,(x,H-y-3,x+ww,H-y+11),relative=0)
def picture(path,x,y,w,h,crop=None):
 names = {'pond': 0, 'storm-alpine': 1, 'crags': 2, 'coast-depth': 3}
 if crop:
  number = 4 + (2 if crop[0] == 1470 else 0) + (1 if path.stem == 'glacier-supersampled-1080' else 0)
 else:
  number = names[path.stem]
 asset = A / f'figure-{number:03}.jpg'
 c.drawImage(str(asset),x,H-y-h,width=w,height=h)
def header(n,title,dek):
 c.setFillColor(HexColor(cream));c.rect(0,0,W,H,stroke=0,fill=1);txt(M,37,'FRONTIER    /    VISUAL DEVELOPMENT NOTES',11,'Mono',blue)
 txt(W-149,37,f'{n:02}   /   03',10,'Mono',blue);rule(M,51,W-M)
 txt(M,112,title,36,'Serif');para(M,131,dek,W-2*M,14,19,secondary)
def footer():
 rule(M,669,W-M);txt(M,691,'ERODED WORLD     /     6.25 CM NATIVE CELLS',9.5,'Mono',secondary)
 link(628,691,'frontier-voxel-engine  /  34b7b94','https://github.com/DrewPhi/MicroVoxelProceduralGeneration/commit/34b7b94322d99815ceca99c008ebb2548b18190c')
 c.showPage()
def section(x,im,fig,title,one,two,test,source,url):
 picture(im,x,174,C,205)
 txt(x,397,fig,9.2,'Mono',blue);txt(x,436,title,21,'Bold')
 y=para(x,450,one,C,12.8,17.7)+10
 y=para(x,y,two,C,12.8,17.7)+10
 y=para(x,y,'<b>Test.</b> '+test,C,12,16.6,secondary)
 link(x,651,source,ref+url)
header(1,'Give water and rain a surface response','Start with the pond. The original frame shows both an abrupt change in the shallows and a broad stretch of nearly uniform open water.')
section(M,A/'pond.png','01:19   /   GENERATED POND, SEED 83','Resolve the shallow-water boundary',
'The pale patch at lower right ends abruptly. The dark bed terraces remain legible beside it, then disappear into a smooth blue middle distance.',
'Inspect the first water hit, bed material, transmitted path length and reflection weight across that edge. Use the regional wind and shelter to vary the existing ripple and glint response on open water.',
'Walk laterally along this bank and turn until the opposite shore leaves the screen. Look for continuous bed attenuation and highlights that track the wind.','Native water shader','renderer/src/native_water.wgsl#L543')
section(M+C+36,A/'storm-alpine.png','02:23   /   ROCKY ALPINE, SEED 9','Let rainfall change the materials',
'The storm starts at 17.6 mm/h at the camera. Rain streaks and low cloud sell the downpour. The green turf and exposed rock give fewer clues about how wet the ground is.',
'Accumulate wetness from local surface rain and exposure. Darken saturated soil, tighten highlights on wet rock and let sheltered ground dry sooner.',
'Record one locked view through rain onset and clearing. Compare surfaces under an overhang with the adjacent slope at the same exposure.','Local precipitation sampler','runtime/src/weather.rs#L390')
footer()
header(2,'Build depth into cliffs and woodland','At native resolution, terrain and plants already have a strong stepped silhouette. The next gains come from how pigment, light and habitat vary across those faces.')
section(M,A/'crags.png','ADDITIONAL NATIVE CAPTURE   /   ROCKY ALPINE','Break up vertical rock streaks',
'Long gray and green bands descend the near cliff. Across the gorge, horizontal beds make the rock structure easier to read.',
'Check first-hit depth and unlit albedo on the wall. If the streaks are in the pigment, sample it in three dimensions. Favor grass on ledges and tune sky fill where shaded faces merge.',
'Orbit the same wall in both directions and expose a fresh face with an edit. Check that strata connect across voxel corners and that the edited face picks correctly.','Native material and lighting shader','renderer/src/native_lattice.wgsl#L1699')
section(M+C+36,A/'coast-depth.png','00:49   /   COASTAL GROVE','Give the canopy an age structure',
'Several neighboring crowns reach a similar height and form rounded silhouettes. In the interior, there is a wide gap between the canopy and the low ground cover.',
'Use the existing habitat and clearing fields to group saplings at lit edges, deepen shade and litter beneath mature crowns, and vary the asymmetry of older trees. Bake each variant into the same editable grid.',
'Walk from open sand into shade at three woodland seeds. Look for distinct foreground, understory and canopy layers, then check vegetation traversal time and edit persistence.','Native habitat and canopy selection','world/src/module_flora.rs#L132')
footer()

base=A/'glacier-depth.png';other=A/'glacier-supersampled-1080.png'
header(3,'Where supersampling helps','Matched native captures at 1080p and 4K use the same camera, seed, regional weather and 6.25 cm geometry. Each group of four 4K pixels was averaged in linear light to make the comparison.')
txt(352,190,'1080P   /   ONE SAMPLE',10,'Mono',blue)
txt(685,190,'4K   /   AVERAGED TO 1080P',10,'Mono',blue)
for y,box in [(206,(220,322,640,642)),(433,(1470,615,1890,935))]:
 for x,im in [(354,base),(684,other)]:
  picture(im,x,y,246.75,188,box)
txt(M,238,'Distant crags',21,'Bold')
para(M,255,'The rock loses speckle while broad beds stay visible. Mean contrast between adjacent pixels in this crop falls from 9.46 to 6.13 on a 0–255 luma scale.',270,13,18.4)
para(M,339,'Try footprint-aware sampling on distant, high-contrast faces. Replay the camera path and check ridge edges during motion.',272,12.2,17.6,secondary)
rule(M,413,W-M)
txt(M,463,'Near snow steps',21,'Bold')
para(M,482,'The same measure moves from 6.57 to 6.56. The larger diagonal treads are resolved geometry. Extra samples smooth their pixel edges.',270,13,18.4)
para(M,563,'To soften the bright bands, test ice roughness and grazing-angle lighting while the near voxel faces remain legible.',270,12.2,17.6,secondary)
txt(M,646,'Both images use the native shading filter off. A separate filter-on capture crashed on llvmpipe. Its visual effect is unverified.',10,'Sans',secondary)
footer();c.save()
