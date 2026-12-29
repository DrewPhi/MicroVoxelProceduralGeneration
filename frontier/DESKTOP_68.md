# MicroVoxel Earth 6.8 desktop preview

The desktop menu starts the same embedded-shader game as the command-line
launcher. In a checkout use `./eval quick launcher`, then
`target/release/frontier --launcher`. A release executable named
`MicroVoxel` or `MicroVoxel-6.8-windows-x64.exe` opens the menu with no
arguments. Existing scripts with arguments still enter the engine directly.

Ordinary 6 km Earth sessions use Adaptive sampling and integrated meadow
filtering across wilderness, aircraft and wildlife. Shader files are
embedded in each download. Device limits on large windows can prevent
temporal history from fitting in a single GPU buffer. In that case Earth
traces every pixel, keeps meadow filtering and restarts reconstruction
when the window fits again.

Leave the seed blank or choose a 32-bit unsigned integer. Go resolves the
seed and leaves it in the launcher so you can repeat the world. A new
process owns each world. This keeps seed, terrain version and tool settings
separate. The launcher writes a game log to
`.microvoxel/latest.log` under LocalAppData, XDG_CACHE_HOME or the home
directory. The game needs a compatible desktop GPU and driver. Linux
requires X11 or XWayland. Aircraft audio currently uses PulseAudio on Linux.

* Wilderness begins in free flight above the terrain. Click to capture the pointer.
  Move with WASD, press F to walk or fly, and Escape to release the cursor.
* **Fox + bird** opens the dunes with a fox and a sun conure. **Koi**
  opens underwater near a swimming fish. These use fixed locations and
  preserve any seed you entered for Wilderness or Runway.
* **Wildlife → Design** opens a [creature preview](docs/CREATURE_DESIGN.md).
  Enter `newt` to try a group of three, or drop in a JSON blueprint.
  Inspect a variant, push the preview animal, then export or press **Go**.
* Runway chooses a seeded, graded airfield for every aircraft. Start
  beside the aircraft or choose cockpit or chase. Use V to board or
  leave a stopped aircraft. Shift and Ctrl change power. W/S control
  pitch, A/D roll, Q/E steering and C the camera.
* **Build** opens a timber lookout or a DA62 hangar. Click the scene
  to capture the mouse. **0** opens the builder and **K** sets each
  corner. Press **F4** to fire the planted charge, **G** for a thrown
  bomb. The hangar roof always uses 125×. Strength changes thrown
  bombs and the lookout charge. See the [construction controls](EARTH_68.md).
* Ground equipment includes bare hands, the reinforced pickaxe and
  quarry saw (Z or X), or a throwable bomb (G, then G again).
  Strength multiplies blast volume. Large edits can stall or exhaust memory.

## Checkpoints and impacts

Wildlife expeditions autosave on exit. Use the same seed and, for custom
wildlife, the identical exported JSON to resume. Other presets start
fresh with autosave off. Press **F5** on foot to save your
position, edits, loose pieces, creatures and local water. Reopen the same seed and
start mode, then press **F9** on foot. While piloting, these keys use a
separate flight checkpoint. Use the same aircraft and terrain edits. The desktop
launcher stores both under `.microvoxel/output/earth-play/`.
The lookout has its own manual save. The hangar always starts fresh
and disables both checkpoint keys. Desktop blueprint slots live under
`.microvoxel/output/blueprints/` and persist across worlds. The checkout
scripts use a separate `frontier/output/blueprints/` folder.
On Linux the launcher uses `$XDG_CACHE_HOME/.microvoxel` when that
variable is set, otherwise `$HOME/.microvoxel`. Back up the folder
before clearing caches. A blueprint save needs a filesystem that supports
hard links.

A bomb can stick to a moving piece. Detonation strikes that piece once
and can split it. The surrounding blast cuts standing terrain, placed
blocks and plants. It can knock over a creature or break joints.
Detonation also carves detached voxel structures and pushes exposed
rubble and supported vehicles. The aircraft receives damage and impulse
through its own flight model. Wait for the blast to finish before saving.
Older builds cannot load saves containing the new body pigment format.
See [construction and checkpoints](COLLISIONS_68.md).

The [waterfall, ship, rowboat and jet ski](WATER_68.md) launch separately
from the command line. Try `./tools/play_earth.sh waterfall --seed 44`
from `frontier/`.

## Verification and packaging

Use `./eval quick renderer destruction tools`. On Linux with X11, xprop,
xwininfo and ImageMagick, `./eval visual --desktop` opens and captures the
menu and checks Earth captures with launcher arguments. This run
needs a display and a GPU. For a downloaded Linux package, extract it
and run `./eval visual --desktop-package /path/to/MicroVoxel` to verify the
no-argument entry point and render the same captures without rebuilding. `--launcher-check` in the packaged executable
checks the embedded artwork, GUI layout, a custom newt preview and game argument combinations
without requesting a GPU. It cannot prove graphics compatibility.

## Publishing updates

Push to `6.8-changes` to update the public downloads. GitHub Actions
builds all four targets. The extracted programs check the menu and
Earth runway placement on seven seeds. A failing package prevents
promotion. The publish job verifies uploaded SHA-256 hashes in a draft
and checks branch head before promoting the release to Latest. Only the
publish job has write access. Tag pushes matching `microvoxel-desktop-*`
build packages without publishing.

Keep the five asset names stable. The gallery uses GitHub's
`releases/latest/download/` links. Mark unrelated releases as non-latest.
To roll back the links, promote an earlier complete desktop release to
Latest. Players download a fresh copy for updates. Existing installations
do not run background updates.

Windows uses a portable unsigned EXE. Linux provides a portable tarball
and a Debian package. macOS uses ad hoc signatures without notarization.

## Airport checks

Run `./eval quick aircraft` for Earth shoulder checks. The desktop site
search probes both axes, prefers dry sites and allows a raised causeway
when the land is too steep. It checks
unmodified terrain outside the pavement and both departure paths. This
is a sampling test and can miss features between probes. If no acceptable
site is found the menu reports the failure.
Use `./eval visual --desktop` for the walk-up, cockpit and aerial views.
