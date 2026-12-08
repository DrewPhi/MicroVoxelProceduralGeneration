from pathlib import Path
from scipy import signal
from scipy.ndimage import gaussian_filter1d
from scipy.io import wavfile
import numpy as np
import subprocess
P=Path(__file__).parent
fs=48000
rng=np.random.default_rng(938105)
tau=2*np.pi

def ts(d):return np.arange(round(d*fs))/fs
def filt(s,a,b):return signal.sosfilt(signal.butter(3,[a,b],fs=fs,btype='bandpass',output='sos'),s)
def unit(s):return s/(1e-12+np.sqrt(np.mean(s*s)))
def band(t,a,b,width=.68):
 c=unit(filt(rng.normal(size=len(t)),a,b))[:,None]
 d=np.stack([unit(filt(rng.normal(size=len(t)),a,b)) for _ in range(2)],axis=1)
 return (1-width)**.5*c+width**.5*d
def rise(t,a,b):x=np.clip((t-a)/(b-a),0,1);return x*x*(3-2*x)
def varied(t,f,seed):
 x=np.arange(-2,round(t[-1]*f)+4);y=np.random.default_rng(seed).uniform(-1,1,len(x))
 pos=t*f; ix=np.floor(pos).astype(int);w=pos-ix;w=w*w*(3-2*w)
 return y[ix+2]*(1-w)+y[ix+3]*w
def pan(p, v):
 return v[:,None]*np.asarray([np.sqrt((1-p)*.5),np.sqrt((1+p)*.5)]).T
def emit(name,x,level,head=.45,tail=.64):
 t=ts(len(x)/fs)
 x*=((rise(t,0,head)*(1-rise(t,t[-1]-tail,t[-1])))[:,None])
 x*=10**(level/20)/np.sqrt(np.mean(x*x))
 x=np.clip(x,-.95,.95)
 out=P/(name+'.wav');wavfile.write(out,fs,np.int16(np.rint(x*32767)))
 print(name,round(len(x)/fs,3),'RMS',round(10*np.log10(np.mean(x*x)),2),'dBFS; peak',round(20*np.log10(abs(x).max()),2),'dBFS',flush=True)
def contact(x,sec,note,amp,position):
 d=.65;t=ts(d);i=round(sec*fs);v=np.zeros(len(t))
 for a,m,k in [(1,1,16),(.57,2.79,30),(.37,4.16,42),(.2,6.72,61)]:
    v+=a*np.sin(tau*note*m*t+.2)*np.exp(-k*t)
 v*=rise(t,0,.002)*(1-rise(t,.51,.65))
 x[i:i+len(t)]+=amp*pan(position,v)
def smallbird(x,at,d,f0,f1,arc,flutter,amp,p):
 t=ts(d);s=t/d
 f=f0+(f1-f0)*s+arc*np.sin(np.pi*s)+flutter*np.sin(tau*(32.9*t-.9*s**2))
 phi=np.cumsum(f)*tau/fs
 wave=(np.sin(phi)+.11*np.sin(2*phi+.26*np.sin(tau*40*t))+.035*np.sin(3*phi))*np.sin(np.pi*s)**.72
 sig=pan(p,amp*wave)
 for echo,lev in [(0,1),(.059,.085),(.126,.047)]:
    i=round((at+echo)*fs)
    x[i:i+len(t)]+=lev*sig

t=ts(15)
# Gusts lift fine air noise and excite two faint, broad resonances.
g=.55+.29*varied(t,.24,18)+.1*varied(t,.88,20)+.06*varied(t,2.4,51)
x=.53*band(t,80,510)*g[:,None]
x+=.67*band(t,330,1710)*g[:,None]**1.5+.19*band(t,1230,5500)*g[:,None]**2
for f,p,rate in [(410,-.27,.38),(598,.38,.22)]:
 freq=f+37*varied(t,rate,55)+6*np.sin(tau*.73*t)
 tone=np.sin(tau/fs*np.cumsum(freq))*.055*(g**2)*(.48+.52*varied(t,.63,74))
 x+=pan(p,tone)
emit('alpine-wind',x,-31.1,.9,.95)

# Continue the production random stream at the start of the meadow stem.
rng.bit_generator.state = {'bit_generator': 'PCG64', 'state': {'state': 325864561583625949532633464418203022212, 'inc': 257314192730247234892646658328686205009}, 'has_uint32': 0, 'uinteger': 0}

t=ts(15)
g=.6+.16*varied(t,.32,37)+.13*varied(t,1.31,73)
x=.23*band(t,240,1190)*g[:,None]+.4*band(t,1410,4700)*g[:,None]**2
# A few independent bird phrases with controlled pitch inflections, interval and distance.
for start,p,v,fact in [(1.08,-.51,.83,1),(5.11,.60,.42,.78),(9.18,-.4,.60,1.03),(12.79,.32,.35,.84)]:
 for off,d,base,end,arc,flutter,l in [(0,.136,2860,2170,390,15,.72),(.255,.152,2110,2570,470,18,.91),(.51,.28,2710,1710,380,43,1),(.91,.078,2330,2080,130,44,.53)]:
    smallbird(x,start+off,d,base*fact,end*fact,arc,flutter,v*l,p)
# Distant cricket trills with diverse rates and slightly drifting carrier frequencies.
for k in range(5):
 p=rng.uniform(-.9,.9);hz=rng.uniform(3400,5700)
 ph=tau/fs*np.cumsum(hz+varied(t,4,190+k)*8)
 rate=rng.uniform(45,58)
 pulse=(.5+.5*np.sin(tau*rate*t))**4
 gate=np.clip((.5+.5*np.sin(tau*(.5+.04*k)*t+k))**3,0,1)*(.58+.42*varied(t,.81,65+k))
 x+=pan(p,.032*np.sin(ph)*pulse*gate)
emit('meadow',x,-31.2,.69,.88)
