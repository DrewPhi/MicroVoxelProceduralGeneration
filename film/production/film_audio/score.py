from pathlib import Path
import ctypes as C
import math
import numpy as np
from scipy import signal
from scipy.io import wavfile

# Original score. Each block of eight bars occupies exactly fifteen seconds.
out = Path(__file__).resolve().parent
sr = 48000
beat = 60 / 128
bar = beat * 4
n = 180*sr
tau = np.pi*2
rng = np.random.default_rng(27015)
bed = np.zeros((n,2),np.float32)
drums = np.zeros_like(bed)
space = np.zeros_like(bed)
kicktimes = []
piano_events = []

def time(length):
    return np.arange(round(length*sr),dtype=np.float64)/sr

def ramp(t,a,b):
    return np.clip((t-a)/(b-a),0,1)

def env(t,at,off,rel):
    return ramp(t,0,at)**0.8 * np.exp(-3.7*np.maximum(0,t-off)/rel) * (1-ramp(t,off+0.8*rel,off+rel))

def hz(m):
    return 440*2**((m-69)/12)

def add(start,y,amp,pan=0,wet=0,bus=bed):
    i=round(start*sr)
    if i>=n: return
    y=y[:min(len(y),n-i)]
    if y.ndim==1:
        y=np.column_stack((y*math.sqrt((1-pan)*0.5), y*math.sqrt((1+pan)*0.5)))
    y=np.float32(y*amp)
    bus[i:i+len(y)] += y
    if wet: space[i:i+len(y)] += wet*y

def pad(start,m,hold,amp,pan,bright):
    rel=1.35
    t=time(hold+rel); f=hz(m)
    # Slightly independent motion in three ribbon oscillators.
    pre=tau*f*t
    swarm=np.zeros((len(t),2))
    for k,(spread,position) in enumerate([(-.0021,-.82),(.0003,.08),(.0015,.79)]):
        ph=(1+spread)*pre+(.065+f*.000085)*np.sin(tau*(.28+ .13*k)*t + .7*k)+rng.uniform(0,tau)
        s=(np.sin(ph)+.33*np.sin(2*ph+.2)+(.13+bright*.11)*np.sin(3*ph)
            +.09*bright*np.sin(5*ph-.2)+.045*bright*np.sin(7*ph))
        swarm[:,0]+=s*math.sqrt((1-position)*.5)
        swarm[:,1]+=s*math.sqrt((1+position)*.5)
    e=env(t,.73 if start>0 else 2.2,hold,rel)
    e*=.87+.13*np.sin(tau*.14*t+math.pi*pan)
    add(start,swarm*e[:,None],amp/2.3,pan,.18)

def bell(start,m,strength,p):
    t=time(2.35)
    ph=tau*hz(m)*t
    carrier=np.sin(ph+1.4*np.exp(-7*t)*np.sin(2.007*ph))
    glass=.27*np.sin(2.986*ph+.38*np.sin(ph))*np.exp(-3.7*t)
    v=(carrier+glass)*np.exp(-2.4*t)*env(t,.012,1.4,.95)
    add(start,v,strength,p,.29)

def pluck(start,m,strength,p,opened):
    t=time(.91); ph=tau*hz(m)*t
    y=np.sin(ph)+.45*np.sin(ph*2+.22)*np.exp(-7*t)+.24*opened*np.sin(ph*3)*np.exp(-8*t)
    y+=.16*opened*np.sin(5*ph+.2)*np.exp(-13*t)
    e=(1-np.exp(-210*t))*np.exp(-8.1*t)*(1-ramp(t,.7,.91))
    add(start,y*e,strength,p,.22)

def bass(start,m,hold,strength,op):
    t=time(hold+.14); ph=tau*hz(m)*t
    # Rounded tone below, animated opening harmonics above.
    v=np.sin(ph)+.32*np.sin(2*ph)+(.13+.27*op*np.exp(-4*t))*np.sin(3*ph)
    v+=op*(.11*np.sin(4*ph)+.12*np.sin(5*ph)+.08*np.sin(7*ph))*np.exp(-5*t)
    add(start,v*env(t,.015,hold,.14)*(.76+.24*np.exp(-6*t)),strength)

def lead(start,m,hold,amp,p):
    t=time(hold+.65); f=hz(m)
    carrier=tau*f*t+(.23*ramp(t,.05,.6))*np.sin(tau*4.5*t)+.12*np.exp(-55*t)
    sub=tau*f*.9985*t+.2+.13*np.sin(tau*3.9*t)
    y=.62*np.sin(carrier)+.22*np.sin(2*carrier)+.08*np.sin(carrier*3)+.31*np.sin(sub)+.1*np.sin(2*sub)
    e=env(t,.084,hold,.65)*(.8+.2*ramp(t,.1,.7))
    add(start,y*e,amp,p,.38)

def noise(t,lo,hi):
    s=rng.normal(0,1,len(t))
    sos=signal.butter(2,[lo,hi],fs=sr,btype='bandpass',output='sos')
    return signal.sosfilt(sos,s)

def kick(start,amp):
    t=time(.5); phase=tau*(47*t+4.9*(1-np.exp(-28*t))+.38*(1-np.exp(-160*t)))
    s=np.sin(phase)*np.exp(-9*t)+.04*noise(t,800,4200)*np.exp(-120*t)
    add(start,s*env(t,.002,.4,.1),amp,0,.028,drums)
    kicktimes.append(start)

def snare(start,amp):
    t=time(.42)
    # Three staggered handclap transients, noise tail and resonant shell.
    e=np.exp(-12*t)*.72
    for o in [0,.012,.025]:
        e+=np.exp(-105*np.maximum(0,t-o))*(t>=o)*.56
    y=noise(t,810,7600)*e+.26*np.sin(tau*(174*t+.6*(1-np.exp(-52*t))))*np.exp(-18*t)
    add(start,y*env(t,.002,.27,.15),amp,.025,.23,drums)

def hat(start,amp,length,pan):
    t=time(length*5); s=noise(t,6250,15600)
    y=s*np.exp(-t/length)*env(t,.002,length*4,length)
    add(start,y,amp,pan,.08,drums)

def tom(start,note,amp,p):
    t=time(.71); ph=tau*(hz(note)*t+1.3*(1-np.exp(-33*t)))
    y=np.sin(ph)*np.exp(-6.4*t)+.17*np.sin(1.53*ph)*np.exp(-10*t)+.14*noise(t,240,2600)*np.exp(-49*t)
    add(start,y*env(t,.002,.55,.16),amp,p,.24,drums)

def whoosh(end,length,amp):
    t=time(length)
    left=noise(t,1000,11500); right=.65*left+.65*noise(t,1100,13000)
    y=np.column_stack([left,right])
    y*=((t/length)**2.7*(1-ramp(t,length-.045,length)))[:,None]
    add(end-length,y,amp,0,.32,drums)

def cym(start,amp):
    t=time(3.1)
    left=noise(t,3900,14500); right=.4*left+.75*noise(t,3700,15500)
    y=np.column_stack([left,right])*(np.exp(-1.75*t)*env(t,.024,2.5,.6))[:,None]
    add(start,y,amp,0,.18,drums)

# Root and upper voicings. Open fifths plus suspended seconds link the keys.
D=(38,(53,57,60,64,69)); B=(34,(53,57,60,62,65)); F=(41,(53,57,60,64,67))
C9=(36,(52,55,60,62,67)); G=(31,(53,55,58,62,69)); A=(33,(52,55,57,62,64))
Bb=(34,(50,53,57,60,65)); F_A=(33,(53,57,60,65,67)); Cs=(36,(53,55,60,62,67))
parts=[
 [D,D,B,C9],[D,B,F,C9],[G,B,D,C9],[D,B,F,C9], [G,B,F,A],[B,C9,D,A],
 [G,Bb,F_A,Cs],[D,B,G,A],[B,C9,D,A],[D,B,F,C9],[G,B,D,A],
 [B,C9,D,D]]
motifs=[
 [(0,69,1.45),(2,72,.88),(3,74,2.85),(6.45,72,.8)],
 [(.5,69,1.35),(2,65,2.8),(5,67,.85),(6,69,1.55)],
 [(0,72,1.55),(2,77,1.5),(4,76,.84),(5,72,2.2)],
 [(0,67,2.55),(3,69,.75),(4,67,1.55),(6,64,1.3)]]
for i in range(96):
    b=i*bar; block=i//8; k=(i%8)//2
    root,tones=parts[block][k]
    if i>=92: root,tones=38,(50,53,57,62,64,69)
    if i%2==0 and i<93:
        hold=7.1 if i==92 else 2*bar-.17
        gain=[.049,.049,.052,.057,.058,.058,.049,.05,.057,.065,.062,.068][block]
        for j,m in enumerate(tones):
            pad(b+j*.017,m,hold,gain*(.77 if j>=3 else 1),-.6+.24*j,block/12)
        if i in (0,6,48,52,92):
            pad(b,root+12,hold,.063,-.12,.12)
        if i<92:
            melody=motifs[k]
            for j,(off,m,length) in enumerate(melody):
                if block in (0,6):
                    if j not in [0,2]: continue
                    bell(b+off*beat+.036,m+12,.054 if block==0 else .045,.42*(-1)**k)
                if block in (1,2,3,4,5,7,8,9,10,11):
                    if block in (1,7) and j in (1,3): continue
                    if block in (2,5,8) and (j==1 or (k==1 and j==3)): m+=12
                    ts=b+off*beat+.015
                    piano_events.append((ts, m, length*beat, [50,52,60,68,72,72,48,57,68,78,75,64][block]))
                    if block in (3,4,5,9,10,11):
                        lead(ts+.011,m+(0 if block<9 or k%2==0 else 12),length*beat,
                             .078 if block<9 else .095,.08*(-1)**k)
    if i>=92: continue
    if block in (0,6):
        if i%2==0:
            bass(b+.01,root,1.62,.13,.12)
        if i%2==1:
            bell(b+2.5*beat,tones[-2]+12,.037,-.52)
        continue
    groove=[0,.31,.63,.88,.94,1,0,.4,.78,1,.99,.65][block]
    if block in (1,7):
        for o,d in [(0,1.58),(2.5,.85)]:
            bass(b+o*beat,root,d*beat,.147,.3)
    else:
        for j,(o,d,octave) in enumerate([(0,.72,0),(.85,.56,12),(1.5,.4,0),(2,.63,0),(2.75,.55,0),(3.5,.39,12)]):
            if block in (2,8,11) and j in (1,4): continue
            bass(b+o*beat,root+octave,d*beat,.153*([1,.65,.75,.93,.83,.75][j]),groove)
    indexes=[0,2,3,1,4,2,1,3] if i%2==0 else [0,2,4,1,3,1,2,4]
    for step,tone in enumerate(indexes):
        if block in (1,7) and step%2==0: continue
        m=tones[tone]+(12 if step in [2,6] and block>=3 else 0)
        p=math.sin(step*1.36+i*.2)*.49
        pluck(b+step*.5*beat+(step%2)*.011,m,.071*(.58+.42*groove)*(1+.16*math.cos(step*math.pi/2)),p,groove)
    if block in (1,7):
        if i%2==0: kick(b,.37)
        for j in [1,3]:
            hat(b+(j+.5)*beat,.040,.048,.3)
        if i%2: tom(b+2*beat,43,.22,.24)
        continue
    for j in (range(4) if block in [3,4,5,9,10] else [0,2]):
        if i%8==7 and j==3: continue
        kick(b+j*beat,.60 if j%2==0 else .49)
    for j in ([1,3] if block not in (2,11) else [2]):
        snare(b+j*beat+.012, .33*groove)
    for j in range(8):
        if block in (2,11) and j%2==0: continue
        hat(b+j*beat/2+.008*(j%2),(.10 if j%2 else .051)*groove*(.92+.08*rng.random()),
              .060 if (j%4)==3 else .026,.43 if j%2 else -.36)
    if block in (5,9,10) and i%2:
        for j in [6.5,7.5]:
            hat(b+j*beat/2,.056,.018,-.45)
    if i%8==7:
        for step,m in [(2.5,47),(3,43),(3.48,38)]:
            tom(b+step*beat,m,.215,.32*(step-3))
# Closing chord arrives at bar 92 (172.5 seconds).
for j,m in enumerate((50,57,62,65,69,76)):
    piano_events.append((172.50+.052*j,m,4.7,64-j))
bell(172.82,81,.068,.34)
bass(172.5,38,4.25,.18,.25)
for t0,lev in [(15,.095),(30,.14),(45,.24),(60,.17),(75,.15),(90,.17),(105,.11),(120,.19),(135,.31),(150,.19),(165,.15),(172.5,.20)]:
    whoosh(t0,2.55 if t0 not in [45,135] else 4.3,lev*.73)
    cym(t0,lev*.87)
    if t0 in (45,90,135,172.5): tom(t0,35,.29,0)

# Render piano performance using the installed General MIDI grand piano sample set.
lib=C.CDLL("libfluidsynth.so.3")
def fn(name,args,ret=C.c_int):
    f=getattr(lib,name); f.argtypes=args; f.restype=ret; return f
vp=C.c_void_p; ci=C.c_int; cs=C.c_char_p
settings=fn("new_fluid_settings",[],vp)()
fn("fluid_settings_setnum",[vp,cs,C.c_double])(settings,b"synth.sample-rate",sr)
ss=fn("fluid_settings_setint",[vp,cs,ci])
ss(settings,b"synth.reverb.active",0); ss(settings,b"synth.chorus.active",0)
synth=fn("new_fluid_synth",[vp],vp)(settings)
sf=fn("fluid_synth_sfload",[vp,cs,ci])(synth,b"/usr/share/sounds/sf2/TimGM6mb.sf2",1)
fn("fluid_synth_set_gain",[vp,C.c_float],None)(synth,.62)
on=fn("fluid_synth_noteon",[vp,ci,ci,ci]); off=fn("fluid_synth_noteoff",[vp,ci,ci])
wr=fn("fluid_synth_write_float",[vp,ci,vp,ci,ci,vp,ci,ci])
events=sorted([(round(ts*sr),typ,m,v) for ts,m,d,v in piano_events for ts,typ in [(ts,1),(ts+d,0)]])
piano=np.zeros_like(bed)
prev=0
for ix,typ,m,v in events+[(n,0,0,0)]:
    if ix>prev:
        ptr=piano.ctypes.data+8*prev
        wr(synth,ix-prev,ptr,0,2,ptr,1,2)
    if typ: on(synth,0,m,v)
    else: off(synth,0,m)
    prev=ix
bed+=piano*.71
space+=piano*.21
del piano

# Tempo-synced cross delay, then a decorrelated synthetic room impulse.
for delay,gain in [(beat*.75,.17),(beat*1.5,.10),(beat*2.25,.055)]:
    idx=round(delay*sr)
    bed[idx:]+=space[:-idx,::-1]*gain
for ch in (0,1):
    t=time(2.4)
    ir=noise(t,170,4800)*np.exp(-2.8*t)*ramp(t,0,.04)
    ir/=np.sqrt((ir**2).sum())
    rv=signal.oaconvolve(space[:,ch],np.float32(ir),mode='full')[:n]
    bed[:,ch]+=.69*rv
del space
# Moderate sidechain breathing. Keep note attacks and rhythm distinct.
duck=np.ones(n,np.float32)
t=time(.37)
for k in kicktimes:
    ii=round(k*sr)
    duck[ii:ii+len(t)]-=np.float32(.155*np.exp(-11*t)*(1-np.exp(-210*t)))
bed*=duck[:,None]
bed+=drums
del drums
sos=signal.butter(2,25,fs=sr,btype='highpass',output='sos')
for j in range(2):
    bed[:,j]=signal.sosfilt(sos,bed[:,j])
bed = np.tanh(bed*1.27)/1.05
fade_n=round(3.1*sr)
bed[-fade_n:]*=(.5+.5*np.cos(np.linspace(0,np.pi,fade_n)))[:,None]
bed[:900]*=np.linspace(0,1,900)[:,None]
peak=float(abs(bed).max())
print('pre-final peak',peak,flush=True)
wavfile.write(out/'score-draft.wav',sr,np.float32(bed*.91/peak))
