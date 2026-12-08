"""Create a new working copy with the original production paths relocated."""
import argparse
import shutil
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("destination", type=Path)
parser.add_argument("engine", type=Path, help="Frontier checkout at the film's source revision")
args = parser.parse_args()
source = Path(__file__).resolve().parent
dest = args.destination.expanduser().resolve()
engine = args.engine.expanduser().resolve()
weather = engine / "frontier/runtime/src"
if not (weather / "weather/regional.rs").is_file():
    parser.error("engine must contain frontier/runtime/src/weather/regional.rs")
if dest.exists() or dest.is_relative_to(source):
    parser.error("choose a new working directory outside this production kit")
dest.mkdir(parents=True)
for directory in ("film_edit", "film_audio", "airfilm", "nativefilm", "terrainfilm",
                  "terraindata", "weatherfilm", "biomefilm", "film_build", "notes"):
    shutil.copytree(source / directory, dest / directory)
for file in dest.rglob("*"):
    if not file.is_file() or file.suffix in (".png", ".jpg"):
        continue
    original = file.read_text()
    relocated = original.replace("/workspace/MicroVoxelProceduralGeneration", str(engine))
    relocated = relocated.replace("/workspace/", str(dest) + "/")
    if original != relocated:
        file.write_text(relocated)
for module in ("weather.rs", "weather/checkpoint.rs", "weather/radar.rs", "weather/regional.rs"):
    shutil.copyfile(weather / module, dest / "weatherfilm/src" / module)
with (dest / "weatherfilm/src/weather.rs").open("a") as stream:
    stream.write("\npub mod film_export;\n")
for directory in ("film_edit/segments", "film_build/cache", "Deliverables"):
    (dest / directory).mkdir(parents=True, exist_ok=True)
print(dest)
