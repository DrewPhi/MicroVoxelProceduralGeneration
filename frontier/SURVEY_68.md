# Earth 6.8 aerial surveys

Run from `frontier/` on Linux with the pinned Rust toolchain, Python 3.10+,
NumPy, Pillow and a Vulkan adapter. The survey runs headlessly. See
[Evaluation](EVALUATION.md) for setup, motion studies and performance checks.

## Capture a gallery

```sh
./eval visual
```

Open the printed `output/engine/eval/visual-…/gallery/index.html` locally.
The default captures 12 views at 640×360 with native sampling. Seed 68
selects the survey sequence. Multiple views can share a world. To inspect
a different sample at 1280×720, run

```sh
./eval visual --seed 71 --count 24 --width 1280
```

Matching galleries can be reused. Add `--fresh` to force a new capture.
For the Adaptive sampler and integrated meadow lighting used in Earth play,
add `--sampling adaptive --meadow`. Survey stills exclude interactive
simulation and the HUD. Capture speed does not measure gameplay FPS.

## Compare the same cameras

Keep the original gallery intact. After changing the engine, replace
`visual-RUN` below with the directory printed for the original capture.

```sh
./eval visual --replay output/engine/eval/visual-RUN/gallery/frames.jsonl
```

Replay inherits the world, poses, count and resolution. Repeat any display
flags you want on the new run. Open `compare.html` in the replay gallery
and check `comparison.json` for paired scores. Check the matched count
before interpreting differences, especially if terrain changed.

- For native geometry checks, add `--hits` to both captures and keep native sampling.
- For repeated comparisons with limited disk space, add `--metrics-only` to the replay. This saves the measurements and discards its temporary images.
- To score two existing unmodified galleries again, use `./eval visual --cached-pair REFERENCE REPLAY` with the two `gallery/` directory paths.
