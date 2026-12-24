"""Six native Earth captures from a single eye, with a portable local viewer."""
import argparse
import base64
import json
import os
from pathlib import Path
import subprocess
import tempfile

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
# Camera forward and camera right. At the poles, atan2(+0,+0) gives yaw 0.
AXES = [
    ((1,0,0), (0,0,1)), ((0,0,1), (-1,0,0)),
    ((-1,0,0), (0,0,-1)), ((0,0,-1), (1,0,0)),
    ((0,1,0), (-1,0,0)), ((0,-1,0), (-1,0,0))
]


def measure(data, image, file, index):
    meta = json.loads(image.with_suffix('.capture.json').read_text())
    n = meta['width']
    assert (meta['height'], meta['native_voxel_m'],meta['samples']) == (n,.0625,1)
    assert meta['eye']==list(data['eye']) and meta['seed']==data['seed']
    assert meta['fov_y_degrees']==90 and meta['far']==data.get('flat_range',800000)
    f, r = map(np.array, AXES[index])
    t = np.array(meta['target'])-meta['eye']
    if np.dot(t/np.linalg.norm(t),f) < .999999:
        raise ValueError("Camera orientation mismatch")
    u = np.cross(r,f)
    a,b,c = np.floor(np.array(meta['eye'])*16)/16
    hits = np.memmap(file, mode='r', dtype='<i4', shape=(n,n,6))
    packed = np.zeros((n,n,3), np.uint8)
    best = 0
    pixel = None
    # Save the range in sixteenths of a metre in a 24-bit PNG.
    # Split rows to keep the memory cost independent of a full float image.
    for k in range(0,n,128):
        slab = hits[k:k+128]
        x,y,z = np.moveaxis(slab[:,:,:3],2,0)/16
        horizontal = (x-a)**2 + (z-c)**2
        dy = (y+90-b if 'flat_range' in data else
              np.sqrt((6371090+y)**2-horizontal) - (6371000+b))
        dist = np.where(slab[:,:,5]>0, np.sqrt(horizontal+dy**2), 0.)
        if dist.max() > best:
            best = float(dist.max())
            j,i = np.unravel_index(dist.argmax(),dist.shape)
            pixel = f + ((2*i+1)/n-1)*r - ((2*(j+k)+1)/n-1)*u
        q = np.rint(16*dist).astype(np.uint32)
        if q.max() >= 1<<24:
            raise ValueError("Range overflow")
        packed[k:k+128] = q[:,:,None] >> np.array([0,8,16],np.uint32)
    Image.fromarray(packed).save(image.with_suffix('.range.png'))
    return {'longest':best,'direction':pixel.tolist() if pixel is not None else None}


def capture(args):
    folder = args.output.resolve()
    folder.mkdir(parents=True,exist_ok=True)
    config = dict(eye=args.eye,seed=args.seed,size=args.size,sun=args.sun)
    if args.flat_range:
        config['flat_range'] = args.flat_range
    info = folder/'camera.json'
    if info.exists() and json.loads(info.read_text()) != config:
        raise ValueError('Choose another directory for a different panorama')
    info.write_text(json.dumps(config))
    env = {k:v for k,v in os.environ.items() if not k.startswith('FRONTIER_')}
    env.update(FRONTIER_EARTH='1',FRONTIER_HIGHLANDS='1',FRONTIER_PHYSICS_64='1',
               FRONTIER_WATER_PHYSICAL='1',FRONTIER_OCEAN='1',FRONTIER_HIGHLANDS_SAVE='off',
               FRONTIER_RANGE_PROFILE='1')
    if not args.flat_range:
        env['FRONTIER_CURVED_FLIGHT'] = '1'
    faces = []
    for index,(f,_) in enumerate(AXES):
        base = folder/str(index)
        done = base.with_suffix('.json')
        if not done.exists():
            target = np.array(args.eye) + np.array(f)*100
            # Give the pole a defined yaw of zero. This offset is smaller
            # than both a Q22 direction unit and a float32 pitch ulp.
            if f[1]:
                target = target.astype(float)
                target[2] += 1e-6
            vec = lambda v: ','.join(map(str,v))
            with tempfile.TemporaryDirectory(dir=folder) as tmp:
                tmp = Path(tmp)
                hit = tmp/'face.bin'
                image = tmp/'face.png'
                env['FRONTIER_RANGE_HITS'] = str(hit)
                cmd = ['target/release/frontier','--preset','eroded','--native-detail','--vegetation','off',
                       '--voxel-size','0.0625','--width',str(args.size),'--height',str(args.size),
                       '--fov-y','90','--render-scale','1','--msaa','1','--naadf','off',
                       '--voxel-filter','off','--native-shading-filter','off','--weather','clear',
                       '--sun-azimuth',str(args.sun[0]),'--sun-elevation',str(args.sun[1]),
                       '--seed',str(args.seed),'--eye',vec(args.eye),'--target',vec(target),
                       '--capture-far',str(args.flat_range or 800000),'--capture',str(image)]
                with base.with_suffix('.log').open('w') as log:
                    subprocess.run(cmd, env=env, cwd=ROOT,stdout=log,stderr=subprocess.STDOUT,check=True)
                stats = measure(config,image,hit,index)
                for ext in ['.png','.capture.json','.range.png']:
                    image.with_suffix(ext).replace(base.with_suffix(ext))
                done.write_text(json.dumps(stats))
        faces.append(json.loads(done.read_text()))
        print(index,faces[-1],flush=True)
    best = max(faces,key=lambda v:v['longest'])
    config.update(best)
    def encode(name):
        return base64.b64encode((folder/name).read_bytes()).decode('ascii')
    config['faces'] = [[encode(f'{j}.png'),encode(f'{j}.range.png')] for j in range(6)]
    template = Path(__file__).with_suffix('.html').read_text()
    (folder/'index.html').write_text(template.replace('/*DATA*/',json.dumps(config)))


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output',type=Path)
    parser.add_argument('--seed',type=int,default=1002776939)
    parser.add_argument('--eye',type=float,nargs=3,default=[56412,8200,-28468])
    parser.add_argument('--sun',type=float,nargs=2,default=[298,24])
    parser.add_argument('--size',type=int,default=1792)
    parser.add_argument('--flat-range',type=int,help='Use the flat playable world at this range in metres')
    capture(parser.parse_args())
