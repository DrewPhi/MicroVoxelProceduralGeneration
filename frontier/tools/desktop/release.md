Choose your system below. Each package includes the engine, shaders and native launch menu. No compiler or source checkout is required.

* **Windows x64** — Open the portable EXE. The program is unsigned and Windows may warn you.
* **macOS 13+** — Download the Apple silicon or Intel ZIP, extract it and open MicroVoxel.app. The application has an ad hoc signature only. It is not notarized and macOS may block it.
* **Linux x64** — Install the DEB and open MicroVoxel from Applications, or extract the tarball and open MicroVoxel inside. Requires glibc 2.35+, X11 or XWayland and a Vulkan driver.

### What’s new

**Adaptive sampling with integrated meadow filtering** is now the standard 6 km Earth display. It reduces shimmer over distant grass and flowers.

In the launcher, choose **Wildlife → Design**. Try `green newt land group 3` for grazing newts with flexible spines, or `red adder hunter sand pack of 3` for legless hunters. Try seed `2715813613` for sand.

Press **Apply** to preview one animal. Drag to orbit, **Push** to test balance or **Vary** to see another individual. **Go** starts the game. Groups need suitable habitat and space to spawn. **Export JSON** saves the design for later. Drop the file into the launcher to reuse it.

[Designer guide](https://github.com/DrewPhi/MicroVoxelProceduralGeneration/blob/6.8-changes/frontier/docs/CREATURE_DESIGN.md) · [Motion studies](https://drewphi.github.io/microvoxel-gallery/creatures/physics/)

### Play and save

Leave the seed blank for a random world or enter 0 to 4294967295. Choose **Wilderness**, **Runway** or **Wildlife**, then pick a tool and resolution. Some runways cross water on raised causeways.

* **Expeditions** autosave on normal exit. Reopen the same seed to resume. Custom populations also require the exact exported JSON. Even formatting changes select a different slot.
* **Other modes** start fresh. Fixed wildlife studies in the same world share a save slot. Flight has its own checkpoint.

On foot, **F5** saves edits and creatures and **F9** restores them. Wait for excavation or detonation to finish before saving.

* **Explore** with WASD. Click to capture the pointer, Esc to release, F to toggle flight and V to board a parked plane.
* **Wildlife** uses Q to zoom, F2 to select, arrows to steer, Page Up/Down to climb or dive and F1 to release. F3 sends a walker toward the cursor.
* **Bombs** use G to throw and G again to detonate. Start at 1× blast volume. Large blasts can stall the game or exhaust memory.

### Preview limitations

Only active groups receive blast impulses and generate wakes. Background groups can still change terrain. Offspring appear full-size.

A compatible GPU and current drivers are required. Start at 960 × 540 on integrated graphics. Aircraft audio currently uses Linux PulseAudio. Packaging checks exercise the embedded menu and launch options. Windows and macOS gameplay still needs hardware testing.

[Gallery and controls](https://drewphi.github.io/microvoxel-gallery/) · SHA-256 hashes are provided in SHA256SUMS.
