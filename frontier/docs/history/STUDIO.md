> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Frontier Studio 6.7 · Linux preview

Open a native 3D Highlands landscape with a small editor overlay. Studio also
accepts version 1 projects with `"generator": "empty"`. The included Sandstone
manifest contains a camera, seed and origin. It has no authored objects or game.

![Studio viewport](../../reference/studio67.png)

## Start

From the extracted package or a built checkout, run

```sh
./tools/studio.sh
```

For a fresh checkout, build first with the repository Rust toolchain
(`cargo build --release --locked -p frontier-tools --bin frontier`).
Use a Linux desktop with X11 or XWayland, a Vulkan driver, bash, coreutils and
flock. Check the adapter name printed in the terminal. Software Vulkan can
display the interface but will usually be slower.

Chat additionally needs Python 3 and an authenticated Codex CLI on PATH.
Use `codex login` outside Studio. The embedded bridge uses experimental
isolated dynamic tools, tested with CLI 0.180.0. A CLI without that protocol
may reject chat. The scene stays editable offline.

## First use

- Hold the right mouse button and drag to look. Use WASD to fly, Q/E for
  down/up, Shift to accelerate, and the wheel to move forward or back.
- Click a voxel within 256 m. Read its material, local cell and range above
  the prompt. Use `/inspect` for more information. A detached body has its own
  cell coordinates and can only be inspected.
- Ask “What material is selected and how far away is it?” or “Change the
  selected cell to wood and verify the result.” Enter sends. + and − toggle
  the conversation. Stop disconnects the agent. Already submitted operations
  can finish. Use Undo to reverse individual changes.
- F5 starts a play copy at the editor camera. Escape or F5 returns to the
  draft. Play changes are discarded. Finish or stop chat before playing.
- Type `/home` to restore the manifest camera. Use `/step 1` to deliberately
  advance the draft's simulation, `/paint wood` to edit a static cell,
  `/undo`, `/redo`, `/save`, or `/describe`. A single line beginning with
  `{` runs an [editor command](../../EDITOR.md) locally. Studio limits a step to
  600 ticks and supplies the current revision for local edits.

Each successful mutation saves a checkpoint under
`$XDG_DATA_HOME/frontier/studio` (default `~/.local/share/frontier/studio`).
The launcher prints its exact path. Drafts are keyed by the absolute path
and bytes of the source manifest. Copying or modifying the manifest opens a
different draft. Keep the original and its checkpoint together. History (up
to 32 changes or 64 MiB), camera and chat are session-only. If a save fails,
keep the window open, free space and retry with `/save`. A failed restore
does not authorize overwriting the checkpoint. Back it up before recovery.

## Run and distribute

Close Studio before using another launcher for the same draft.

```sh
./tools/studio.sh --play
./tools/studio.sh --export "$HOME/sandstone-preview"
cd "$HOME/sandstone-preview"
sha256sum -c SHA256SUMS
./play.sh
```

To use another manifest, put its path immediately after `studio.sh`.
Export requires a new directory. It includes the runtime, source manifest,
saved scene if present, launcher, license and checksums. It starts at the
manifest camera. It requires a compatible Linux system and graphics stack.
It does not require Rust, Python or Codex. To build a Studio distribution
from source, run `./tools/package_67.sh`. Extract its tarball and run
`sha256sum -c SHA256SUMS` inside the extracted directory before launching.

## Scope and data

The first natural language message starts a local Codex app-server process.
Submitted prompts, selection, camera, revision and requested scene query
results can go to the configured model. No automatic screenshots are sent.
The thread is ephemeral with no execution environments, read-only sandbox
and one Studio tool. Tool calls use the same bounded editor as local JSON
commands and can immediately change the draft. Each transaction is atomic.
A sequence of separate calls may need multiple undos. Use a copy for valuable
projects. Stop starts a fresh model context on the next prompt.

This preview targets scene editing, physics inspection and local export.
The [longer roadmap](PLAN_6_7.md) also describes future scripting, named
history, game-specific UI, capture and automated playtesting. Those features
and game case studies are outside the current preview.

## Release checks

Run `./tools/verify_67.sh path/to/frontier-6.7.tar.gz` on a trusted local
build to verify checksums, undo/redo, checkpoint reload and standalone scene
export. This uses a temporary data directory and makes no model requests.

A 1280×720 stationary Sandstone check on a Radeon 760M using RADV with
40 warmup frames and 159 measured intervals per run gave these results.
Intervals include presentation. The draft is paused, so the comparison
does not isolate the overlay cost or predict performance under destruction.

| Mode | Median | 95th percentile |
| --- | ---: | ---: |
| Standalone play | 6.02 ms | 6.90 ms |
| Studio edit | 5.31 ms | 6.25 ms |
