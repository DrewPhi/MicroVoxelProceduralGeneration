# Frontier — The Eroded World
## Production sources

The film uses engine revision `34b7b94322d99815ceca99c008ebb2548b18190c` from `frontier-voxel-engine`. The finished edit contains 26 shots and 10,800 frames of 1920 × 1080 video at 60 fps. Nine chapter markers and a 48 kHz stereo mix accompany it.

### Recut the finished film

Download the MP4, then run the following from this directory with Python 3.9 or later and FFmpeg installed.

```sh
python3 recut.py /path/to/Frontier-The-Eroded-World-1080p60.mp4 Frontier.fcpxml
```

Import the resulting timeline into an editor that reads Final Cut Pro XML, such as DaVinci Resolve. Each shot references the downloaded master at its original frame boundaries. The titles and sound mix are baked into that file. The editable composition, camera, title, and mix sources are below.

### Source inventory

| Path | Contents |
| --- | --- |
| `film_edit/` | Final timeline and chapter times, shot assembly, title design, depth-based camera motion, native grid illustration, audio mix, final mux, and full-decode checks. PNGs preserve custom lettering from the edit. |
| `engine-capture.patch` | Production capture modifications for frame export, camera paths, native depth, weather progression, and sunset relighting. Apply to a separate checkout of the engine revision above. |
| `nativefilm/` and `airfilm/habitats/` | Native terrain camera placements, vegetation and weather settings, ridge and steppe camera paths, habitat capture commands, and supersampling measurements. |
| `terrainfilm/` and `terraindata/` | Flower orbit and its depth-based focus treatment, terrain field exporters, biome atlas graphics and animation, and the EGL drawing helpers. |
| `weatherfilm/` and `film_build/lapse/` | Regional solver export, pressure and rainfall chart, and the sunset camera settings. |
| `biomefilm/` | Export of the editable native glacial ice, exposed-surface mesh, and sectional illustration renderer. |
| `film_audio/` | Original Lattice score and procedural wind and meadow recordings. The remaining environmental mix is in `film_edit/mix.py`. |
| `notes/` | Editable visual-development report and the exact eight JPEG figure crops embedded in the released PDF. |

### Regenerating individual elements

To regenerate the report, install Pillow, NumPy, ReportLab, Open Sans, and DejaVu, then run the command below. The build uses the Debian font locations in `notes/report.py`.

```sh
python3 notes/report.py /path/to/output-directory
```

The production capture and assembly scripts use a Linux staging directory. This command copies them to a fresh destination, rewrites the production paths, and copies the matching regional weather modules from your engine checkout.

```sh
python3 prepare.py /path/to/new-film-work /path/to/engine-at-film-revision
```

For new native captures, apply `engine-capture.patch` in a dedicated checkout at the source revision. Build the `frontier` binary and set the Cargo target directory to the staged `film_build/target`. The engine needs a working Vulkan adapter. The graphics studies use desktop OpenGL with EGL. Other production dependencies include a C++17 compiler, Rust, Python with NumPy, SciPy, Pillow and ReportLab, FFmpeg with libx264, FluidSynth with TimGM6mb, and the DejaVu, Open Sans and URW Base 35 fonts.

Most native moving shots can be generated with `nativefilm/capture.py NAME WIDTH HEIGHT FRAMES DEST`. The adjacent settings files record the seed, camera, weather, and source resolution used in the shoot. A frame count of zero captures an image with depth for the portrait compositor. The flower orbit uses the dedicated macro camera and an exact per-frame track. For the score, run `film_audio/score.py` in the staging directory. It generates a floating-point stereo score. Run `film_audio/location.py` for the wind and meadow stems.

The archive contains editable sources and selected graphic assets. Raw frame sequences, uncompressed depth buffers, intermediate video clips, and build caches must be regenerated for a source render. `film_edit/master.py` assembles the 26 encoded segments listed in `film_edit/timeline.json`.
