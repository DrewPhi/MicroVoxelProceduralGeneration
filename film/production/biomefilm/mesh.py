import numpy as np,sys,math
from scipy.ndimage import gaussian_filter,maximum_filter
from pathlib import Path
name=sys.argv[1];g=np.fromfile(name+'.ground','<i2').reshape(-1,7);n=math.isqrt(len(g));g=g.reshape(n,n,7).transpose(1,0,2)
v=np.fromfile(name+'.plants',dtype=[('xyz','<i2',3),('rgb','u1',3),('mat','u1')])
bottom=g[:,:,0].min()-12;floor=bottom
least=bottom-1;highest=max(g[:,:,1].max()+8,v['xyz'][:,1].max()+2 if len(v) else 4)+1
ny=highest-least+1;mat=np.zeros((n+2,ny,n+2),'u1');y=np.arange(ny)[None,:,None]+least
ground=g[:,:,0][:,None,:];cap=g[:,:,4][:,None,:];water=g[:,:,1][:,None,:];grass=g[:,:,5][:,None,:]
a=mat[1:-1,:,1:-1]
a[:]=np.where((y<ground)&(y>=bottom),np.where(y>=ground-np.maximum(cap,1),g[:,:,2][:,None,:],np.where(y>=ground-cap-12,g[:,:,3][:,None,:],3)),np.where(y<water,7,np.where(y<ground+grass,np.where((y==ground+grass-1)&g[:,:,6][:,None,:],6,5),0)))
a[:,0,:]=0
if len(v):
 vx,vy,vz=v['xyz'].T.astype(int);ok=(vy>=least)&(vy+1>g[vx,vz,0]);vx,vy,vz=vx[ok]+1,vy[ok]-least,vz[ok]+1
 mat[vx,vy,vz]=v['mat'][ok]
pal=np.array([[0,0,0],[106,134,60],[135,100,65],[144,146,142],[125,100,76],[99,133,63],[220,224,201],[65,135,155],[204,171,111],[225,235,237],[128,190,203]],np.uint8)
if name=='tundra':pal[1]=[159,126,75];pal[5]=[142,128,72];pal[3]=[153,151,130]
rgb=pal[mat]
if len(v):rgb[vx,vy,vz]=v['rgb'][ok]
# Per-surface key light shadow map in the native integer lattice.
occ=np.nonzero(mat);px,py,pz=occ
lx,lz=-.72,.55
lu=(px-lx*py).round().astype(int);lv=(pz-lz*py).round().astype(int);uo=lu.min()-3;vo=lv.min()-3
sh=np.full((lu.max()-uo+4,lv.max()-vo+4),-999,dtype='f');np.maximum.at(sh,(lu-uo,lv-vo),py)
sh=maximum_filter(sh,3)
toph=(ny-1-np.argmax((mat[:,::-1,:]!=0),1)).astype(float)
toph[[0,-1],:]=0;toph[:,[0,-1]]=0
horizon=gaussian_filter(toph,6); chunks=[]
for ax in range(3):
 for si in [-1,1]:
  if si<0:continue
  if ax==1 and si==-1: # skip base, keep hanging leaves
   visible=(mat!=0)&(np.roll(mat,1,axis=ax)==0)&(y>bottom)
  else:visible=(mat!=0)&(np.roll(mat,-si,axis=ax)==0)
  x,yy,z=np.where(visible)
  if not len(x):continue
  # Key light at 3 samples, plus skylight and ambient cavity shading.
  u=(x-lx*yy).round().astype(int)-uo; vv=(z-lz*yy).round().astype(int)-vo
  shade=np.mean([np.exp(-np.clip(sh[u+du,vv+dv]-yy-1.3,0,12)*.45) for du,dv in [(0,0),(1,0),(0,1),(-1,-1)]],axis=0)
  ao=1-np.clip((horizon[x,z]-yy)/80,0,.38)
  grain=np.sin(x*24.19+z*31.774+yy*3.354)*.035+1
  L=max(0,[lx,1,lz][ax]*si)/1.35
  lit=(.50+.07*(ax==1 and si==1))*ao[:,None]*np.array([.92,1.,1.12])+(.16+.63*L)*shade[:,None]*np.array([1.18,1.09,.89])
  co=np.clip(rgb[x,yy,z]/255*lit*grain[:,None]*1.1,0,1).astype('f')
  if ax==1 and si==1:co=np.clip(co*1.025,0,1)
  q=np.zeros((4,3));q[:,ax]=int(si==1);q[:,[i for i in range(3) if i!=ax]]=[[0,0],[0,1],[1,1],[1,0]]
  xyz=np.stack([x-1-n/2,yy-1,z-1-n/2],axis=1).astype('f')
  V=(xyz[:,None,:]+q[None,:,:]).astype('f')
  data=np.concatenate([V,np.repeat(co[:,None,:],4,axis=1)],axis=2)
  chunks.append(data)
out=np.concatenate(chunks);out.tofile(name+'.geo')
height=(highest-bottom);Path(name+'.params').write_text(f'{n} {height} {int(ground.max()-bottom)} {len(out)}')
print(name,n,height,len(out),flush=True)
