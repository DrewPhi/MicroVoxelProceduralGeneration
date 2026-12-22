"""Assemble six gameplay excerpts from record_64.py with their simulation rates."""
import argparse
import json
from pathlib import Path
import subprocess

from phase0 import digest, require

CLIPS = [
    ("pick", 0, 4, "Mining"),
    ("flat", 0, 3, "Flat throw"),
    ("hull-calm", 0, 4, "Calm water"),
    ("hull-river", 2, 5, "River crossing"),
    ("hull-beach", 6, 5, "Beaching"),
    ("beam", 0, 5, "Broadside storm"),
]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("recordings", type=Path)
    parser.add_argument("output", type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--review", action="store_true", help="Mining, throw, custom vessel, river and storm")
    modes.add_argument("--hulls", action="store_true", help="Use the two 6.4 playable vessel demonstrations")
    args = parser.parse_args()
    clips = [
        ("hull-boarding", 0, 2, "Hinged oars"),
        ("hull-boarding", 2, 2, "Swim alongside"),
        ("hull-boarding", 4, 5, "Reboard and row"),
        ("hull-punt", 0, 2, "Custom punt   /   add ballast"),
        ("hull-punt", 2, 4, "Breach   /   shift ballast"),
        ("hull-punt", 6, 5, "Patch and bail"),
    ] if args.hulls else CLIPS
    if args.review:
        clips = [
            ("pick", 0, 4, "Mining"),
            ("flat", 0, 3, "Flat throw"),
            ("hull-punt", 0, 2, "Custom punt   /   load"),
            ("hull-punt", 2, 4, "Breach   /   shift cargo"),
            ("hull-punt", 6, 5, "Patch and bail"),
            ("hull-river", 2, 5, "River crossing"),
            ("beam", 0, 6, "Broadside storm"),
        ]
    cmd = ["ffmpeg", "-v", "error", "-n", "-filter_complex_threads", "2"]
    filters = []
    builds = set()
    for i, (scene, start, duration, label) in enumerate(clips):
        directory = args.recordings / ("64-" + scene)
        video = directory / "play.mp4"
        meta = json.loads((directory / "manifest.json").read_text())
        require(meta["physics64"] and meta["scene"] == scene and meta["movie"] == digest(video),
                "recording does not match its manifest")
        builds.add(meta["binary"])
        require(len(meta["frames"]) >= (start + duration) * meta["fps"], "missing clip frames")
        cmd.extend(["-ss", str(start), "-t", str(duration), "-i", str(video)])
        filters.append(f"[{i}:v]fps=30,setpts=PTS-STARTPTS,"
                       f"drawtext=font=DejaVu Sans Bold:text='6.4   /   {label}':"
                       f"x=36:y=36:fontsize=22:fontcolor=white:box=1:boxborderw=12:"
                       f"boxcolor=black@0.62[v{i}]")
    require(len(builds) == 1, "mixed candidate builds")
    inputs = "".join(f"[v{i}]" for i in range(len(clips)))
    filters.append(f"{inputs}concat=n={len(clips)}:v=1:a=0[out]")
    subprocess.run([*cmd, "-filter_complex", ";".join(filters), "-map", "[out]", "-an",
                    "-c:v", "libx264", "-threads", "4", "-pix_fmt", "yuv420p",
                    "-crf", "25", "-movflags", "+faststart", str(args.output)], check=True)
    probe = subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0",
                                    "-show_entries", "stream=nb_frames", "-of", "csv=p=0",
                                    str(args.output)])
    require(int(probe) == 30 * sum(c[2] for c in clips), "incomplete preview")


if __name__ == "__main__":
    main()
