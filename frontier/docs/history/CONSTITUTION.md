> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# USS Constitution sailing trial

![USS Constitution under sail in the engine](../../reference/physics64/constitution.png)

[Watch the 25.5-second preview](../../reference/physics64/constitution.mp4) · [Storm view](../../reference/physics64/constitution-storm.png)

Build and launch from the `frontier/` directory on `6.4-changes`. The launcher reuses the local release binary when present. Rebuild after updating the branch.

```bash
cargo build --release --locked --bin frontier
tools/constitution_64.sh
```

Click to capture the mouse. The ship starts on a reach with working canvas and automatic trim. Let her gather way. **A** and **D** move the wheel, and **Space** brings it back amidships. The ship retains momentum. Turning the wheel at rest has little effect. Watch the blue apparent wind arrow and the gold yards in the lower left. **F1** shows controls and **I** hides the overlay.

| Action | Controls |
|---|---|
| Wheel view and third person | C switches between the helm and the selected exterior view. Tab cycles through trailing, bow, broadside, stern and quarter views. |
| Orbit and zoom | Move the mouse. Use the wheel or + and − to zoom outside. Home restores the view. L toggles mouse look at the helm. J levels the first-person horizon. |
| Steering | Hold A or D for port or starboard. Space centers the wheel. |
| Canvas | Tap W to set more sail or S to shorten. R reduces one stage. Orders range from 0 for bare poles to 5 for full sail. The crew takes time to move the canvas. |
| Select group | 1 all, 2 fore, 3 main, 4 mizzen, 5 jibs, 6 spanker |
| Manual trim | Hold Q/E to brace yards and Z/X to adjust sheets. Manual trim turns off the automatic setting. F toggles it. |
| Maneuvers | T orders a tack through the wind. Y orders a gybe downwind. Repeat to cancel or steer manually. A tack can stall without enough speed. |
| Equipment | H operates the anchor, P opens or shuts gunports, hold B to pump. High loads can tear sailcloth. Open ports can admit water in a roll. |
| Leave or take the wheel | V. Return within reach of the wheel to take command again. The ship keeps sailing while you walk. |
| On deck | WASD to walk, Shift to run, Space to jump, hold G to brace. E works the nearby capstan, reefs at a mast, toggles ports near the gun battery or takes the wheel. |
| Lower decks | From the wheel, walk forward along the starboard side, past the stair opening. Turn aft and descend. Cross to port on the gun deck for the next flight. |
| Ship checkpoint | F5 writes `output/play64/constitution.bin`. F9 resumes the ship at the helm. Wind, wave history, camera and player position are session state. The sailing slot is separate from shared-world saves. |
| Weather and settings | F4 opens the radar. Esc opens settings. F12 captures a viewport. |

Try one launch at a time. The presets specify the prevailing wind in world X/Z metres per second. Local and apparent winds change with the atmosphere and ship motion.

```bash
tools/constitution_64.sh calm
tools/constitution_64.sh reach
tools/constitution_64.sh storm
tools/constitution_64.sh gale
FRONTIER_SAIL_FULL=1 FRONTIER_SAIL_VIEW=chase tools/constitution_64.sh reach
```

The available starting views are `helm`, `chase`, `bow`, `side`, `stern` and the default quarter view. Use `FRONTIER_SAIL_SAVE` for a separate checkpoint path.

## Historical basis

The [USS Constitution Museum's ship facts](https://ussconstitutionmuseum.org/uss-constitution-facts/) give a 175 ft waterline, 43 ft 6 in beam, loaded 24 ft aft draft and a 172 ft mainmast above the spar deck. The reconstruction uses a 53.34 m design waterline, 13.26 m beam and 7.3125 m keel depth. The spread from the tip of the flying jib boom to the end of the spanker boom varies with trim. The centerline arrangement spans about 93 m. The native grid is 6.25 cm in all three axes.

The [museum's stern research](https://ussconstitutionmuseum.org/2016/04/27/artwork-i/) supports six cabin windows. The [paint history](https://ussconstitutionmuseum.org/2017/07/07/finishing-touches/) places the black hull and white gun stripe by 1811. [Tyrone Martin's spar tables](https://ussconstitutionmuseum.org/wp-content/uploads/dlm_uploads/2020/01/closeup_martin.pdf) inform the yard lengths. The [museum's account of sail handling](https://ussconstitutionmuseum.org/2016/07/29/sails/) describes the crew work represented by group orders.

## Simulation boundaries

This is a playable interpretation of the 1812 frigate. Hull stations, quarters, sail cuts, wind coefficients and inertia are estimates. Fifteen working sails share five pressure groups. The museum counts 48 sails in the full inventory. Auxiliary sails and individual hauling crews are omitted. Three ship's boats are fittings. The guns are decorative. Canvas follows a pressure-driven shape, and damage removes cloth. The spars, rigging and hull do not break into independent bodies.

The ship uses the same weather field, ocean, surface impulses and native depth buffer as the game. The shader traverses two sparse voxel volumes. Static timber stays resident. A worker updates the moving rig and fittings roughly ten times per simulated second at the same cell size. Hull pose and camera move every frame. Only empty regions are skipped.

The 27 buoyancy samples, seabed probes, compliant anchor tether and grouped flooding are approximations. The anchor is an idealized mooring, even in deep water. Ingress adds mass to a common bilge. There is no compartment-by-compartment liquid mesh or simulated crew. Walking uses deck-local planes, obstacles and stair heights. The vessel launches separately at sea with no transfer to the DA62 or shared-world inventory.

## Reproduce the sailing benchmark

```bash
mkdir -p output/constitution
for sea in calm reach storm; do
    FRONTIER_FIXED_REPLAY=1 FRONTIER_SAIL_DEMO=1 tools/constitution_64.sh "$sea" \
        --route static --route-clock frame --route-step 0.033333333 \
        --benchmark-input-lock --uncapped --frames 900 --warmup 30 \
        --report "output/constitution/$sea.json"
done
```

This 30-second input sequence sets more canvas, steers, centers the rudder, reefs, switches views, leaves the helm, braces during the walk and attempts to return. Compare `constitution` for distance, speed, heel, pitch, wind, pressure, trim, damage and flooding. Use `frames` and `gpu_full_render` for timing and `wake_impulses` for the water reaction. Fixed playback waits for canvas updates. To measure interactive throughput omit the replay environment variables and input lock and use `--route-clock realtime`. Keep video capture separate from timing.

## Laptop check

[Watch the quarter, helm, chase and bow views](../../reference/physics64/constitution.mp4) · [Detailed measurements](../../reference/physics64/constitution.json)

The video begins with full canvas. The comparison runs begin with working sail. The test machine used an integrated Radeon 760M at 1280 × 720, 6 km visibility and native render scale. Results below are one run per condition.

| 30 seconds from rest | Distance | Peak speed | Peak heel |
|---|---:|---:|---:|
| Calm | 0.58 m | 0.06 kn | 0.47° |
| Reach | 24.55 m | 2.29 kn | 4.87° |
| Storm | 57.15 m | 5.32 kn | 14.38° |

Each scripted run returned to the helm. The storm tore canvas on the headsails and spanker. These are simulation outputs. Historical speeds and handling across points of sail still need calibration.

Separate real-time chase-camera trials used 330 frames per run including 30 warmup frames. Median / p95 frame times were 28.58 / 30.05 ms on a reach and 38.69 / 40.03 ms in the storm. Synchronous canvas updates in fixed playback produced longer tails, up to 91.57 ms p95 in the storm. Performance varies with wind, view and hardware.
