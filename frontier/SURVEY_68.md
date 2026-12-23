# 6.8 · Aerial survey

Judge the pictures first. The classifier reads saved images and reports a
diagnostic. It has no access to world parameters or the renderer.

## Capture

Build the release launcher with the repository Rust toolchain. Use Python 3
with Pillow and NumPy, and a working Vulkan adapter. No display is required.

```sh
cargo build --release --locked -p frontier-tools --bin frontier
python3 tools/flyover.py output/engine/before --seed 68 --count 96
python3 tools/survey_review.py output/engine/before
```

Open `index.html` or `sheet.jpg` in that directory. The gallery can preview blur or greyscale without changing the files. Every run requires a new
directory. Use `--count 1000` for a broad pass, `--per-seed 1` for independent
worlds, `--width 1280 --format png` for closer visual inspection. Default
640×360 JPEG is for quick screening. Choose another master seed for fresh
poses. Changing the requested count leaves the existing prefix unchanged.
Use a distinct, unseen set of seeds for final evaluation.

* The default draws one random region per world within ±60 km on each
  horizontal axis. Twelve headings and offsets per region amortize terrain
  preparation. The images are correlated. Count independent worlds too.
* `--spawn` adds the random-play watershed and samples around its spring
  when available, otherwise around the origin. Check the spring flag in
  the manifest. This separate sample is useful for river regression checks.
* The game supplies the world and the visible column envelope. The sampler
  chooses a height 170–750 m above that surface or sea level, raising the
  camera to clear a nine-point fan covering the next 240 m. Depression
  varies from 12 to 42 degrees. This is a visibility heuristic.
* The renderer uses the normal headless still path with a fixed sun, weather
  off, 6 km range and native voxels. There is no new terrain function or
  appearance filter. Simulation, player tools and interactive HUD are absent.
  This measures offline survey throughput, never game FPS.
* An opt-in stdin protocol keeps the device, shader pipelines and plant
  atlas alive. Each new seed starts with a fresh world and cleared terrain,
  edit and projection state. One temporary PNG is consumed at a time.
* Near-black, white, near-flat or near-duplicate shots are logged and
  retried up to five times. This can exclude legitimate uniform landscapes.
  Retain the failure counts. The script stops below 1 GiB free space.
  Check `engine.log` for the actual GPU and `run.json` for timing and settings.

## Compare the same cameras

```sh
python3 tools/flyover.py output/engine/after --replay output/engine/before/frames.jsonl
python3 tools/survey_review.py output/engine/before output/engine/after
```

Open `after/compare.html`. Replay reads the original manifest and run settings.
It keeps absolute positions even if a mountain moved. Below 30 m of
clearance it records an obstruction. A failed slot causes a nonzero exit and
stays missing. Do not rank an incomplete survey as an improvement.

## Optional classifier

Prepare a CSV with columns `file,group,source`. Paths are relative to the
CSV. Use photographs you may use. Assign related images to the same group
by geography and origin. Keep source URLs for review. Avoid near-duplicates,
watermarks, borders, synthetic images, very different lenses and mismatched
weather. Compare similar altitude and biome mixes. Do not publish source
images without the necessary rights.

```sh
python3 tools/test_survey.py
python3 tools/earth_probe.py output/engine/before path/to/earth.csv
```

The two probes use 8×4 pooled RGB or blurred greyscale, four hidden tanh
units and a logistic output. Only the probes are trained. A deterministic
three-to-five-fold split holds out complete reference groups and world seeds.
Train-only normalization and inverse group weights reduce leakage and
overrepresentation. Scores are the mean of the two class accuracies, each
averaged equally over groups. Always report sample counts and inspect fold
variation. A 50% score could mean a weak classifier. A high score could
reflect clouds, framing or camera processing. Neither is a realism percentage.

The [pilot reference list](reference/earth68.csv) records the sources for
18 locally reviewed photographs grouped into six regions. Images are not
redistributed. Supply local files relative to the CSV, or use your own
reference set. This pilot mixes elevated and airborne views, some clouds,
and different camera processing. It only exercises the pipeline.
The group count is too small for a meaningful generalization claim.

## Initial measurements

On the Radeon 760M, master seed 68 produced 1,000 accepted 640×360 JPEGs
from 84 seeds in 120.44 seconds, occupying about 109 MiB with the gallery.
All matched the prior capture implementation's JPEGs byte for byte.
Twelve spawn-region PNGs also replayed identically. An ordinary headless
still at one of those cameras with `--player-edit off` (no held pickaxe)
matched the survey RGB exactly. The smoke tests do not guarantee visibility
at every possible position or deterministic pixels across GPU drivers.
