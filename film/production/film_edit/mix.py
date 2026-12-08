from scipy.io import wavfile
from scipy.signal import butter, sosfilt
from pathlib import Path
import numpy as np
P=Path('/workspace/film_audio');sr,source=wavfile.read(P/'lattice-score.wav')
def as_float(a):return a.astype(np.float32)/(np.iinfo(a.dtype).max+1) if a.dtype.kind=='i' else a.astype('f')
score=as_float(source);del source
assert sr==48000 and len(score)==180*sr
rng=np.random.default_rng(6205)
def add(pos,a,gain=1,fade=.45):
 k=round(pos*sr);n=min(len(a),len(score)-k);a=a[:n].copy()
 t=np.arange(n)/sr;a*=np.minimum(np.clip(t/fade,0,1),np.clip((n/sr-t)/fade,0,1))[:,None]
 score[k:k+n]+=a*gain
def stem(name,sec):
 s,x=wavfile.read(P/(name+'.wav'));assert s==sr;return as_float(x[:round(sec*sr)])
def atmos(sec,kind,seed):
 rand=np.random.default_rng(seed);n=int(sec*sr);t=np.arange(n,dtype='f')/sr;x=rand.normal(size=(n,2)).astype('f')
 if kind=='sea':
  env=(.1+.9*(.5+.5*np.cos(t*1.03+.6*np.cos(.23*t)))**2.2)
  mid=sosfilt(butter(2,[80,1600],fs=sr,btype='bandpass',output='sos'),x,axis=0)
  high=sosfilt(butter(2,[1300,6300],fs=sr,btype='bandpass',output='sos'),x,axis=0)
  return (mid*.055+high*.024*np.maximum(0,np.sin(t*1.03-.52))[:,None])*env[:,None]
 mid=sosfilt(butter(2,[180,3900],btype='bandpass',fs=sr,output='sos'),x,axis=0)
 high=sosfilt(butter(2,[2800,8500],btype='bandpass',fs=sr,output='sos'),x,axis=0)
 bed=(mid*.039+high*.029)*(.88+.10*np.sin(t*.8)+.03*np.sin(t*2.1))[:,None]
 for k in rand.integers(0,n-2000,int(sec*63)):
  dur=rand.integers(120,1250);tt=np.arange(dur)/sr;f=rand.uniform(1200,6800);pan=rand.uniform(.15,.85)
  drop=.016*rand.uniform(.3,1)*np.exp(-tt*rand.uniform(190,470))*np.sin(2*np.pi*f*tt*(1+.025*np.exp(-tt*290)))
  bed[k:k+dur]+=drop[:,None]*[np.sqrt(1-pan),np.sqrt(pan)]
 return bed
for p,d,g in [(7.35,7.8,.59),(22.3,4.0,.72),(56.25,8,.25),(67.4,8,.24),(127.3,11.5,.56),(149.9,4,.72),(160.9,8.2,.84)]:
 add(p,stem('alpine-wind',d),g)
for p,d,g in [(25.9,4.5,.65),(73.7,8.9,.63),(82.0,8.5,.83),(118.5,10,.44)]:
 add(p,stem('meadow',d),g)
for p,d,g,sd in [(44.7,12,.8,19),(168.4,7.4,.95,530)]:
 add(p,atmos(d,'sea',sd),g,.72)
add(103.6,atmos(16.7,'rain',840),.37,1.4)
add(142.20,atmos(8.25,'rain',520),1.0,.48)
# Retain headroom for AAC reconstruction.
peak=np.max(abs(score));score*=min(1,.83/peak);wavfile.write('/workspace/film_edit/mix.wav',sr,score.astype('f'))
print('mix',len(score),sr,float(np.max(abs(score))))
