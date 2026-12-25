# MicroVoxel Earth 6.8 desktop preview

The desktop menu starts the same embedded-shader game as the command-line
launcher. In a checkout use `./eval quick launcher`, then
`target/release/frontier --launcher`. A release executable named
`MicroVoxel` or `MicroVoxel-6.8-windows-x64.exe` opens the menu with no
arguments. Existing scripts with arguments still enter the engine directly.

Leave the seed blank or choose a 32-bit unsigned integer. Go resolves the
seed and leaves it in the launcher so you can repeat the world. A new
process owns each world. This keeps seed, terrain version and tool settings
separate. Worlds are unsaved. The launcher writes a game log to
`.microvoxel/latest.log` under LocalAppData, XDG_CACHE_HOME or the home
directory. The game needs a compatible desktop GPU and driver. Linux
requires X11 or XWayland. Aircraft audio currently uses PulseAudio on Linux.

* Wilderness begins in free flight above the terrain. Click to capture the pointer.
  Move with WASD, press F to walk or fly, and Escape to release the cursor.
* Runway chooses a seeded, graded airfield for every aircraft. Start
  beside the aircraft or choose cockpit or chase. Use V to board or
  leave a stopped aircraft. Shift and Ctrl change power. W/S control
  pitch, A/D roll, Q/E steering and C the camera.
* Ground equipment includes bare hands, the reinforced pickaxe and
  quarry saw (Z or X), or a throwable bomb (G, then G again).
  Strength multiplies blast volume. Large edits can stall or exhaust memory.
  The blast affects terrain and plants. Vehicles and detached bodies
  are outside the blast query.

## Verification and packaging

Use `./eval quick renderer destruction tools`. On Linux with X11, xprop,
xwininfo and ImageMagick, `./eval visual --desktop` opens and captures the
menu and checks native Earth captures with launcher arguments. This run
needs a display and a GPU. For a downloaded Linux package, extract it
and run `./eval visual --desktop-package /path/to/MicroVoxel` to verify the
no-argument entry point and render the same captures without rebuilding. `--launcher-check` in the packaged executable
checks the embedded artwork, GUI layout and game argument combinations
without requesting a GPU. It cannot prove graphics compatibility.

The MicroVoxel desktop packages workflow builds on a
`microvoxel-desktop-*` tag. It never publishes automatically. Inspect
the artifacts and their checksums before attaching them to a release.
Windows uses a portable EXE. Linux provides a portable tarball plus a
Debian package. macOS packages use ad hoc signatures and are not notarized.
