"""Compare the same neutral-input DA62 descent in both cameras and releases."""
import argparse
import json
from pathlib import Path
import subprocess

from phase0 import digest, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("recordings", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    cmd = ["ffmpeg", "-v", "error", "-n", "-filter_complex_threads", "2"]
    filters, runs, builds = [], {}, {}
    for i, mode in enumerate(("pilot", "chase")):
        for j, version in enumerate(("63", "64")):
            name = f"{version}-da62-{mode}"
            folder = args.recordings / name
            meta = json.loads((folder / "manifest.json").read_text())
            report = json.loads((folder / "run.json").read_text())
            video = folder / "play.mp4"
            require(meta["movie"] == digest(video) and meta["scene"] == f"da62-{mode}"
                    and meta["physics64"] == bool(j) and len(meta["frames"]) == 240
                    and meta["fps"] == 30 and meta["seed"] == 7, "wrong flight recording")
            require(builds.setdefault(version, meta["binary"]) == meta["binary"], "mixed builds")
            runs[name] = {k: report["aircraft"][k] for k in (
                "position_m", "speed_mps", "pitch_degrees", "roll_degrees", "chase_view")}
            cmd.extend(["-i", str(video)])
            n = i * 2 + j
            label = f"6.{version[1]}   /   DA62   /   {mode.capitalize()}"
            filters.append(f"[{n}]scale=800:450:flags=lanczos,setpts=PTS-STARTPTS,"
                           f"drawtext=font=DejaVu Sans Bold:text='{label}':"
                           f"x=22:y=20:fontsize=16:fontcolor=white:box=1:boxborderw=8:"
                           f"boxcolor=black@0.65[v{n}]")
        filters.append(f"[v{2*i}][v{2*i+1}]hstack[row{i}]")
    filters.append("[row0][row1]concat=n=2:v=1:a=0[out]")
    subprocess.run([*cmd, "-filter_complex", ";".join(filters), "-map", "[out]", "-an",
                    "-c:v", "libx264", "-threads", "3", "-pix_fmt", "yuv420p",
                    "-crf", "22", "-movflags", "+faststart", str(args.output)], check=True)
    frames = subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0",
                                     "-show_entries", "stream=nb_frames", "-of", "csv=p=0",
                                     str(args.output)])
    require(int(frames) == 480, "incomplete comparison")
    args.output.with_suffix(".json").write_text(json.dumps(dict(
        builds=builds, end_states=runs, sha256=digest(args.output)), indent=2)+"\n")


if __name__ == "__main__":
    main()
