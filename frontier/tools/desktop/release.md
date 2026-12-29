Choose your system below. Each package includes the engine, shaders and native launch menu. No compiler or source checkout is required.

* **Windows x64** — Open the portable EXE. The program is unsigned and Windows may warn you.
* **macOS 13+** — Download the Apple silicon or Intel ZIP, extract it and open MicroVoxel.app. The application has an ad hoc signature only. It is not notarized and macOS may block it.
* **Linux x64** — Install the DEB and open MicroVoxel from Applications, or extract the tarball and open MicroVoxel inside. Requires glibc 2.35+, X11 or XWayland and a Vulkan driver.

### First session

Leave the seed blank for a random world, or enter a number from 0 to 4294967295. Pick Wilderness for free flight or Runway for a DA62, Scout, Skyhawk or SR-71. Runways use surveyed terrain. On rough seeds the runway may be a raised causeway over water. Choose a tool and resolution, then press **Go**.

Choose **Wildlife** and pick an animal or group. These scenes use fixed seeds. Try the kingfisher over flowers, the rainbow trout underwater or the jewel beetle in the dunes. **Meerkat digging** follows an excavation in the actual terrain. Give it room to work. [Watch the motion studies](https://drewphi.github.io/microvoxel-gallery/creatures/physics/).

Click to capture the pointer and press **F2** to select an animal. Use the arrows to steer, **Page Up/Down** to climb or dive and **F1** to release control. For a walker, aim at the ground and press **F3** to give it a destination within 32 metres. The digging meerkat has its own task and cannot be steered.

To try a custom animal, download a JSON model from a study and drop the file into the launcher window. Press **Go** to start in a matching habitat. See the [model guide](https://github.com/DrewPhi/MicroVoxelProceduralGeneration/blob/6.8-changes/frontier/creatures/BLUEPRINTS.md) to change its shape, colour or movement.

On foot, **F5** saves the current world, including edits and creatures. Wildlife presets in the same world share one slot, so saving a new group replaces the previous group there. Reopen the same seed and start mode, then press **F9** to restore it. Flight uses its own checkpoint. Quitting does not autosave.

Click to capture the pointer. WASD moves, F toggles free flight and Esc releases the pointer. G throws a bomb and G again detonates it. Strength multiplies blast volume. Start with 1×. Large blasts can stall the game or exhaust memory. Blasts affect terrain, vegetation and creatures. Wait for detonation and excavation to finish before saving.

Press V beside a parked aircraft to board. Shift and Ctrl adjust power, W/S pitch, A/D roll, Q/E steer and C changes camera.

### Preview limitations

A compatible GPU and current drivers are required. Start at 960 × 540 on integrated graphics. Aircraft audio currently uses Linux PulseAudio. Packaging checks exercise the embedded menu and launch options. Windows and macOS gameplay still needs hardware testing.

[Gallery and controls](https://drewphi.github.io/microvoxel-gallery/) · SHA-256 hashes are provided in SHA256SUMS.
