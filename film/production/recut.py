"""Make a Final Cut Pro XML timeline with one editable clip per finished shot."""
import argparse
import json
import subprocess
from pathlib import Path
from xml.etree import ElementTree as ET

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("master", type=Path)
parser.add_argument("xml", type=Path)
args = parser.parse_args()
movie = args.master.resolve(strict=True)
stream = json.loads(subprocess.check_output([
    "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
    "stream=width,height,r_frame_rate,nb_frames", "-of", "json", str(movie),
]))["streams"][0]
if (stream["width"], stream["height"], stream["r_frame_rate"], stream["nb_frames"]) != (1920, 1080, "60/1", "10800"):
    parser.error("expected the 10,800-frame Frontier 1080p60 master")
shots = json.loads((Path(__file__).parent / "film_edit/timeline.json").read_text())
root = ET.Element("fcpxml", version="1.8")
resources = ET.SubElement(root, "resources")
ET.SubElement(resources, "format", id="r1", name="FFVideoFormat1080p60",
              frameDuration="1/60s", width="1920", height="1080", colorSpace="1-1-1 (Rec. 709)")
ET.SubElement(resources, "asset", id="r2", name=movie.name, src=movie.as_uri(),
              start="0s", duration="180s", hasVideo="1", format="r1",
              hasAudio="1", audioSources="1", audioChannels="2", audioRate="48000")
library = ET.SubElement(root, "library")
event = ET.SubElement(library, "event", name="Frontier")
project = ET.SubElement(event, "project", name="The Eroded World")
sequence = ET.SubElement(project, "sequence", duration="180s", format="r1",
                         tcStart="0s", tcFormat="NDF", audioLayout="stereo", audioRate="48k")
spine = ET.SubElement(sequence, "spine")
for name, start, count in shots:
    position = f"{start}/60s" if start else "0s"
    ET.SubElement(spine, "asset-clip", name=name, ref="r2", start=position,
                  offset=position, duration=f"{count}/60s")
ET.indent(root)
with args.xml.open("xb") as stream:
    stream.write(b'<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE fcpxml>\n')
    stream.write(ET.tostring(root, encoding="utf-8"))
    stream.write(b"\n")
