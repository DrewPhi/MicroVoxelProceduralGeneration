"""Pair two 30 fps Earth movies after matching their recorded poses."""
import argparse
import json
from pathlib import Path
import subprocess


def load(movie):
    with movie.with_suffix('.jsonl').open() as stream:
        poses = list(map(json.loads, stream))
    options = ['ffprobe','-v','error','-select_streams','v:0','-show_entries',
               'stream=nb_frames,width,height,r_frame_rate','-of','json',str(movie)]
    info = json.loads(subprocess.check_output(options))['streams'][0]
    if info['r_frame_rate'] != '30/1' or int(info['nb_frames']) != len(poses):
        raise ValueError(f"Inconsistent capture length or frame rate for {movie}")
    return poses,info


def pair(before, after, output):
    old,old_meta = load(before)
    new,new_meta = load(after)
    if old_meta != new_meta:
        raise ValueError("Capture dimensions or duration differ")
    for i,(a,b) in enumerate(zip(old,new,strict=True)):
        if a != b:
            raise ValueError(f"Camera mismatch at frame {i}. Earlier {a}, later {b}")
    print(f"{len(old)} identical camera poses",flush=True)
    # Stack the native frames without stretching either camera.
    layout = ('[0:v]drawtext=text=Earlier:x=20:y=20:fontsize=23:fontcolor=white:'
              'box=1:boxcolor=black@0.5:boxborderw=8[before];'
              '[1:v]drawtext=text=Current:x=20:y=20:fontsize=23:fontcolor=white:'
              'box=1:boxcolor=black@0.5:boxborderw=8[after];'
              '[before][after]hstack')
    subprocess.run(['ffmpeg','-n','-v','error','-i',str(before),'-i',str(after),
                    '-filter_complex',layout,'-threads','4','-crf','19','-preset','veryfast',
                    '-c:v','libx264','-an','-movflags','+faststart',str(output)],check=True)


if __name__=='__main__':
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument('before',type=Path)
    cli.add_argument('after',type=Path)
    cli.add_argument('output',type=Path)
    args=cli.parse_args()
    pair(args.before,args.after,args.output)
