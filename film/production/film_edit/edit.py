import json,subprocess as sp,sys,os,math
from pathlib import Path
P=Path('/workspace/film_edit');OUT=P/'segments'
def run(cmd): sp.run(cmd,check=True)
def probe(path):
 return json.loads(sp.check_output(['ffprobe','-v','error','-select_streams','v:0','-show_entries','stream=width,height,nb_frames,r_frame_rate,color_space','-of','json',str(path)]))['streams'][0]
def segment(name,src,count,ss=0,over=(),filters=(),fade_from=0,fade_to=0):
 '''over items provide PNG, fade-in start, fade-in length, fade-out start, fade-out length, slide(px)'''
 src=Path(src);pps=probe(src);target=OUT/(name+'.mp4');tmp=OUT/(name+'.partial.mp4')
 if target.exists() and probe(target)['nb_frames']==str(count):return
 print('Rendering',name,src,count,flush=True)
 cmd=['ffmpeg','-hide_banner','-loglevel','error','-filter_complex_threads','2','-threads','2','-i',str(src)]
 for a in over:cmd+=['-threads','1','-i',str(P/(a[0]+'.png'))]
 # Frame-index trims avoid accumulated rounding across cut points.
 w=f"trim=start_frame={ss}:end_frame={ss+count},setpts=PTS-STARTPTS,settb=1/60,setsar=1"
 if (pps['width'],pps['height'])!=(1920,1080):
  w+=",scale=1920:1080:flags=lanczos"
 if not pps.get('color_space') or pps.get('color_space')=='unknown':
  w+=",colorspace=iall=bt601-6-625:all=bt709:fast=1"
 if filters:w+=','+','.join(filters)
 parts=['[0:v]'+w+'[b0]']
 for i,(png,t0,tin,t1,tout,slide) in enumerate(over):
  # Build a single-frame still overlay before transitioning its alpha.
  lay=f"[{i+1}:v]format=rgba,loop=loop=-1:size=1:start=0,settb=1/60,setpts=N"
  if tin:lay+=f",fade=t=in:st={t0}:d={tin}:alpha=1"
  if tout:lay+=f",fade=t=out:st={t1}:d={tout}:alpha=1"
  parts.append(lay+f'[l{i}]')
  expr='0' if not slide else f"if(lt(t,{t0}),{slide},{slide}*pow(max(0,1-(t-{t0})/{tin}),3))"
  parts.append(f"[b{i}][l{i}]overlay=x=0:y='{expr}':shortest=1[b{i+1}]")
 last=f'[b{len(over)}]'
 fin=[]
 if fade_from:fin.append(f'fade=t=in:s=0:n={fade_from}')
 if fade_to:fin.append(f'fade=t=out:s={count-fade_to}:n={fade_to}')
 parts.append(last+','.join(fin+['format=yuv420p'])+'[v]')
 cmd+=['-filter_complex',';'.join(parts),'-map','[v]','-an','-frames:v',str(count),'-c:v','libx264','-threads','2','-preset','veryfast','-crf','17','-profile:v','high','-level','4.2','-g','120','-r','60','-video_track_timescale','60000','-color_range','tv','-color_primaries','bt709','-color_trc','bt709','-colorspace','bt709','-y',str(tmp)]
 run(cmd)
 info=probe(tmp);assert info['nb_frames']==str(count),(name,info,count);tmp.replace(target)
def cap(tag,stop=4.7):return [(tag,.12,.35,stop,.35,10)]
if __name__=='__main__':
 import importlib.util
 spec=importlib.util.spec_from_file_location("cut",sys.argv[1]);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
 for kw in m.cuts:segment(**kw)
