"""Run serial checks from frontier/. Keep timing separate from image capture."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from eval_lock import acquire

BIN = Path("target/release/frontier")
TRACE = Path("renderer/src/bin/volume_fbm/trace.wgsl")
SHADERS = (TRACE, Path("renderer/src/interleaved.wgsl"), Path("renderer/src/horizon.wgsl"),
           Path("renderer/src/nearby.wgsl"), Path("renderer/src/highlands_weather.wgsl"),
           Path("renderer/src/bin/volume_fbm/static_weather.wgsl"))
SAMPLING = ("native", "temporal1", "temporal2", "temporal3", "stable", "fast", "adaptive", "checker", "flight")
OUT = Path("output/engine/eval")
AREAS = ("earth", "flora", "water", "destruction", "aircraft", "renderer", "creatures", "creature-game",
         "physics", "physics-load", "runtime", "tools", "reference", "launcher", "parity", "optics", "unified")
# Explicit smoke fixtures. Broad prefixes like "highlands" pull the entire
# plant atlas and six-tree destruction into every shader iteration.
RENDERER = {
    "aircraft": ["sr71_high_altitude_acceleration", "da62_asymmetric_thrust",
                 "scout_takes_off_from_the_runway", "highlands_clearance_",
                 "new_wingtip_obstacle_blocks_flight"],
    "water": ["water_view::tests::", "actual_contact_reaches_water", "thin_sheet_survives",
              "grouping_native_steps", "highlands_contacts_use_published_wake",
              "native_wave_transfers_whole_cells", "storm_never_moves_water",
              "fused_sea_tick_matches_snapshot_at_every_face", "alternate_solver_advances_all_regions_and_publishes_native_cells",
              "directed_wake_reconstructs", "native_patch_uses_the_actual_generated_pond",
              "cardinal_parcel_sweeps_match", "highlands_spring_", "frigate::hull::tests::",
              "local_flow_save::tests::", "a_generated_pond_fills_a_cut", "an_opened_barrier_admits_water"],
    "destruction": ["app::live::tests::", "collapse_edits_invalidate_", "pressure_samples_preserve_", "simultaneous_parked_wing_",
                    "parked_wing_intercepts_", "walking::impact::tests::", "mining::construction::", "mining::demolition::", "mining::hangar::", "mining::transfer::tests::", "mining::debris::tests::", "mining::salvage::tests::", "impact_support::tests::", "impact_support::blast::tests::", "highlands_clearance_parked_", "highlands_edits_preserve", "edit_light_tests::", "highlands_save_identity", "settings::torch_tests::",
                    "falling_body::sweep::", "falling_body::checkpoint::tests::", "falling_body::fracture", "falling_body::rock_runs::", "falling_body::stone_bricks::tests::", "mining::bore::", "mining::worker", "mining::bomb::", "isolated_native_cell_changes_owner",
                    "falling_body::contacts::", "falling_body::tests::", "short_sweeps_",
                    "highlands_clearance_fast_slab", "highlands_clearance_cut_releases",
                    "highlands_clearance_thin_", "highlands_clearance_wreckage_",
                    "retained_material_can_reenter_", "impact_work_depends_on_mass_"],
    "unified": ["unified::tests::"],
    "renderer": ["scene_view::tests::", "project_host::", "desktop_launcher_options", "wgsl_is_valid", "local_camera_is_stable", "highlands_edits_preserve",
                 "edit_light_tests::", "highlands_incremental_edits_match_fresh_traversal", "highlands_camera_",
                 "window_tests::"],
}
HABITAT = {
    "destruction": ["edited_crowns_", "highlands_forest_cut_releases_"],
    "aircraft": ["highlands_clearance_"],
    "flora": ["atlas_preserves_native_occupancy_for_alternate_model_source", "displaced_stands_have_unique_owners", "highlands_local_climate",
              "shoot_band_", "packed_stand_",
              "soil_cache_handles", "soil_margin_is_continuous",
              "atlas_rows_match_independent_native_rays", "empty_cubes_match_independent_summed_volumes"],
}
WORLD = {
    "earth": ["inland_incision_follows_the_bed"],
    "water": ["graph_and_external_ledger_conserve", "surveyed_spring_has_a_connected_channel",
              "surveyed_cascade_", "fluid::tests::"],
    "flora": ["coherent_meadow_and_colonies", "record_seed_drives_growth",
              "tree_clearance_crosses_negative_tile_borders"],
    "destruction": ["excavation::tests::", "terrain_edits::tests::", "cut_mask::tests::", "structural_support::", "construction::tests::", "excavated_native_ceiling", "bridge_last_abutment", "foliage_does_not_brace",
                    "atlas_support::", "excavate_batch_"],
}


def changed():
    # Include staged, unstaged and new files. Only consider the Frontier workspace.
    paths = set()
    for args in (["diff", "--relative", "--name-only", "-z", "HEAD"],
                 ["ls-files", "-z", "--others", "--exclude-standard"]):
        paths.update(subprocess.check_output(["git", *args, "--", "."]).decode().split("\0"))
    return paths - {""}


def select(paths):
    if not paths:
        return {"earth"}
    areas = set()
    for name in paths:
        if name in {"AGENTS.md", "EVALUATION.md", "DOCUMENTATION.md", "docs/MODULES.md"}:
            areas.add("tools")
        if name.endswith((".md", ".pdf")):
            continue
        part = name.split("/")[0]
        if name.startswith("tools/src/bin/"):
            areas.add("bin:" + Path(name).stem if Path(name).is_file() else "launcher")
        elif name.startswith("tools/src/"):
            areas.add("launcher")
        elif name.startswith("tools/tests/"):
            areas.add("parity")
        elif part == "creatures":
            areas.add("creatures")
        elif name.endswith(("Cargo.lock", "Cargo.toml", "rust-toolchain.toml")):
            areas.update(set(AREAS) - {"physics-load"})
        elif name.startswith("physics/src/liquid"):
            areas.update(("physics", "water"))
        elif name in ("physics/src/contact.rs", "physics/src/constraint_graph.rs", "physics/src/hinge.rs"):
            areas.update(("physics", "destruction"))
        elif part in ("physics", "runtime", "tools", "reference") or name == "eval":
            areas.add("tools" if name == "eval" else part)
        elif part == "habitat":
            areas.add("flora")
            if name == "habitat/src/gameplay.rs":
                areas.update(("aircraft", "destruction"))
            if name == "habitat/src/lib.rs":
                areas.add("renderer")
        elif name in ("world/src/beam_coverage.rs", "world/src/perspective_coverage.rs",
                      "world/src/layer_coverage.rs"):
            areas.add("optics")
        elif name.startswith("renderer/src/simulation/") or name in (
                "renderer/src/app/scene.rs", "renderer/src/scene_view.rs", "renderer/src/app/present.rs"):
            areas.update(("renderer", "tools"))
            system = Path(name).stem
            if system in ("actors", "scene", "scene_view", "mod", "present"):
                areas.update(("creature-game", "destruction"))
            if system in ("water", "scene", "scene_view", "mod", "present"):
                areas.add("water")
            if system in ("movement", "scene", "mod", "present"):
                areas.add("aircraft")
        elif name.startswith(("renderer/src/gpu/", "renderer/src/app/")) or name in (
                "renderer/src/earth.rs", "renderer/src/camera.rs", "renderer/src/native_eye.rs"):
            areas.update(("renderer", "tools"))
        elif name.startswith("renderer/src/unified/"):
            areas.add("unified")
        elif name.startswith("renderer/src/creature_"):
            areas.add("creature-game")
        elif part in ("world", "renderer"):
            areas.add("earth" if part == "world" else "renderer")
            for area, keywords in {
                "water": ("water", "wave", "fluid", "ocean", "hydro", "drainage", "frigate", "jetski", "boat", "highlands_play"),
                "flora": ("plant", "flora", "tree", "vegetation", "shoots", "habitat"),
                "aircraft": ("aircraft", "runway", "flight"),
                "destruction": ("destr", "falling", "fracture", "mining", "support", "stone", "edit", "cut_mask", "excavat", "construction", "section_load"),
            }.items():
                if any(word in name for word in keywords):
                    areas.add(area)
        else:
            areas.update(("tools", "earth"))
    return areas


def run(*command, earth=False):
    print("+", *command, flush=True)
    start = time.monotonic()
    # Cargo reprints every cached compiler warning on each no-op build.
    # Keep full diagnostics on failure without flooding the iteration log.
    if command[0] == "cargo":
        env = dict(os.environ, FRONTIER_EARTH="1") if earth else None
        proc = subprocess.run(command, stderr=subprocess.PIPE, pass_fds=(9,), env=env)
        if proc.returncode:
            sys.stderr.buffer.write(proc.stderr)
            proc.check_returncode()
        warnings = proc.stderr.count(b"warning:")
        if warnings and os.environ.get("FRONTIER_EVAL_WARNINGS") == "1":
            sys.stderr.buffer.write(proc.stderr)
        elif warnings:
            print(f"  {warnings} compiler warnings. Set FRONTIER_EVAL_WARNINGS=1 and repeat ./eval for details.")
    else:
        subprocess.run(command, check=True, pass_fds=(9,))
    print(f"  {time.monotonic()-start:.2f}s", flush=True)


def build(shaders=False):
    features = ["--features", "frontier-renderer/worktree-shaders"] if shaders else []
    run("cargo", "build", "--release", "--locked", "-q", "-p", "frontier-tools", "--bin", "frontier",
        *features)


def python_tests():
    run(sys.executable, "-m", "unittest", "discover", "-s", "tools", "-p", "test_*.py")


def quick(areas, *, shaders=False):
    print("Checks", ", ".join(sorted(areas)) or "documentation only")
    if "tools" in areas:
        python_tests()
    if "launcher" in areas:
        build(shaders)
    if "parity" in areas:
        run("cargo", "test", "--release", "--locked", "-p", "frontier-tools", "--test", "native_parity")
    for area in sorted(areas):
        if area.startswith("bin:"):
            run("cargo", "check", "--locked", "-p", "frontier-tools", "--bin", area[4:])
    cargo = ["cargo", "test", "--locked", "--release", "-q"]
    # Opt in explicitly. The smoke checks below turn off renderer optimization,
    # which would make the timings printed by these fixtures misleading.
    if "physics-load" in areas:
        run(*cargo, "-p", "frontier-world", "--lib", "--", "--ignored", "--show-output",
            "--test-threads=1", "structural_support::tests::mixed_material_collapse_pressure")
        run(*cargo, "-p", "frontier-renderer", "--lib", "--", "--ignored",
            "--show-output", "--test-threads=1",
            "settled_and_moving_voxel_groups_with_a_walker",
            "native_airframe_parts_rotate_and_settle_far_from_origin", "highlands_edit_packet_pressure", "compact_body_carve_pressure", "parked_panel_pressure")
        run(*cargo, "-p", "frontier-renderer", "--lib", "--", "--ignored",
            "--show-output", "--test-threads=1", "earth_blast_edit_cost",
            "earth_blast_releases_supported_deck", "earth_hangar_", earth=True)
    if "optics" in areas:
        run(*cargo, "-p", "frontier-world", "--lib", "--", "--include-ignored",
            "--show-output", "beam_coverage::", earth=True)
    if areas.intersection(("earth", "water")):
        run(*cargo, "-p", "frontier-world", "--test", "earth_ranges")
    for area in ("physics", "runtime", "reference", "creatures"):
        if area in areas:
            run(*cargo, "-p", "frontier-" + area, "--lib")
    if "creature-game" in areas:
        run(*cargo, "--config", "profile.release.package.frontier-renderer.opt-level=0",
            "-p", "frontier-renderer", "--lib", "--", "creature_trial::", "mining_gpu::tests::",
            "desktop_launcher_options", earth=True)
    for crate, groups in [("world", WORLD), ("habitat", HABITAT), ("renderer", RENDERER)]:
        filters = sorted({f for a in areas for f in groups.get(a, [])})
        if filters:
            config = ["--config", "profile.release.package.frontier-renderer.opt-level=0"] if crate == "renderer" else []
            run(*cargo, *config, "-p", "frontier-" + crate, "--lib", "--", *filters)
    # The generator is fixed at process startup. Exercise the Earth-only
    # seam and climate fixtures separately from the classic smoke tests.
    if areas.intersection(("flora", "aircraft", "destruction")):
        filters = []
        if "destruction" in areas:
            filters.extend(["earth_dense_blast_", "earth_shoot_excavation_"])
        if "flora" in areas:
            filters.extend(["earth_stem_crosses_666m", "earth_shoot_", "earth_conifer_",
                            "empty_cubes_match_independent_summed_volumes",
                            "soil_margin_is_continuous",
                            "highlands_local_climate", "coppice_keeps_every_branch_connected_to_wood",
                            "earth_beach_grass_has_one_supported_owner", "earth_outcrop_loses_every_exposed"])
        if "aircraft" in areas:
            filters.append("highlands_clearance_")
        run(*cargo, "-p", "frontier-habitat", "--lib", "--", "--include-ignored", "--show-output", "--test-threads=1", *filters, earth=True)
    if "destruction" in areas:
        run(*cargo, "--config", "profile.release.package.frontier-renderer.opt-level=0",
            "-p", "frontier-renderer", "--lib", "--", "--include-ignored",
            "mining::bomb::tests::earth_throw_", "earth_spring_manual_checkpoint_",
            "highlands_clearance_aircraft_transfers_", "highlands_edits_preserve_a_pierced_arch_", earth=True)
    if "water" in areas:
        run(*cargo, "--config", "profile.release.package.frontier-renderer.opt-level=0",
            "-p", "frontier-renderer", "--lib", "--", "--ignored", "--show-output",
            "earth_ocean_launch_", earth=True)
    # The plant provider and the vehicle, debris and contact fixtures
    # exercise the same clearance contract in separate packages.
    if "aircraft" in areas:
        run(*cargo, "--config", "profile.release.package.frontier-renderer.opt-level=0",
            "-p", "frontier-renderer", "--lib", "--", "--include-ignored", "highlands_clearance_",
            "desktop_runway_surface", "earth_flight_checkpoint_", "flight_and_motion_are_one_record", "--show-output", earth=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def desktop_menu(folder, package, design=None):
    """Capture only the new launcher's X11 window, identified by PID and title."""
    import re
    from PIL import Image
    env = dict(os.environ, FRONTIER_DESIGN_PROMPT=design) if design else None
    with subprocess.Popen([package] if package else [BIN, "--launcher"], pass_fds=(9,), env=env) as menu:
        try:
            for _ in range(150):
                time.sleep(0.2)
                if menu.poll() is not None:
                    raise RuntimeError(f"Launcher exited early ({menu.returncode})")
                tree = subprocess.check_output(["xwininfo", "-root", "-tree"], text=True, errors="replace")
                for xid in re.findall(r'(0x[0-9a-f]+) "MicroVoxel [|] Earth"', tree):
                    pid = subprocess.run(["xprop", "-id", xid, "_NET_WM_PID"], capture_output=True, text=True)
                    if not pid.stdout.strip().endswith("= " + str(menu.pid)):
                        continue
                    dest = folder / ("designer.png" if design else "menu.png")
                    subprocess.run(["import", "-window", xid, str(dest)], check=True)
                    with Image.open(dest) as im:
                        if len(im.convert("RGB").getcolors(128) or []) == 0:
                            return
            raise RuntimeError("No rendered launcher window")
        finally:
            if menu.poll() is None:
                menu.terminate()


def machine_info():
    # The CPU shares memory and power with an integrated GPU. Preserve
    # processor and kernel information alongside the measured adapter.
    host = os.uname()
    info = dict(system=host.sysname, kernel=host.release, architecture=host.machine)
    try:
        for row in Path("/proc/cpuinfo").read_text(errors="replace").splitlines():
            field, _, value = row.partition(":")
            if field.strip() == "model name" and value.strip():
                info["cpu"] = value.strip()
                break
    except OSError:
        pass
    return info


def visual_key(options, sources=()):
    files = [BIN, Path("tools/play_highlands.sh"), Path("tools/flyover.py"),
             Path("tools/survey_review.py"), *sources]
    identity = [os.uname().nodename, os.uname().release, options, [digest(p) for p in files]]
    identity.append({k: v for k, v in sorted(os.environ.items())
                     if k.startswith(("WGPU_", "VK_", "MESA_", "DRI_", "CUDA_"))})
    for pattern in ("/sys/class/drm/renderD*/device/vendor",
                    "/sys/class/drm/renderD*/device/device", "/usr/share/vulkan/icd.d/*.json"):
        for path in sorted(Path("/").glob(pattern.lstrip("/"))):
            identity.append((str(path), digest(path)))
    return hashlib.sha256(json.dumps(identity).encode()).hexdigest()


def reusable(folder, key):
    try:
        record = json.loads((folder / "complete.json").read_text())
        return record["key"] == key and bool(record["files"]) and all(
            Path(name).name == name and digest(folder / name) == sha
            for name, sha in record["files"].items())
    except (OSError, ValueError, KeyError):
        return False


def survey_options(args):
    if args.replay:
        path = args.replay.resolve()
        # The survey inherits the source's dimensions, world and fixed eyes.
        # Similar successive views are expected during a camera replay.
        options = ["--replay", str(path), "--keep-similar", "--close"]
        sources = (path, path.with_name("run.json"))
    else:
        options = ["--earth", "--seed", str(args.seed if args.seed is not None else 68),
                   "--count", str(args.count or 12), "--per-seed", "3"]
        sources = ()
        if args.width:
            options.extend(["--width", str(args.width)])
    if args.far:
        options.extend(["--far", str(args.far)])
    for field in ("cloud_coverage", "overcast", "weather", "weather_phase", "weather_age"):
        value = getattr(args, field, None)
        if value is not None:
            options.extend(["--" + field.replace("_", "-"), str(value)])
    if getattr(args, "sampling", "native") != "native":
        options.extend(["--sampling", args.sampling])
    if getattr(args, "meadow", False):
        options.append("--meadow")
    if getattr(args, "wide_history", False):
        options.append("--wide-history")
    if getattr(args, "hits", False):
        options.append("--hits")
    if getattr(args, "horizon", False):
        options.append("--horizon")
    return options, sources


def unified_review(folder):
    """Keep tiny crops at integer zoom for visual inspection without interpolation."""
    import base64
    from PIL import Image

    study = json.loads((folder / "study.json").read_text())
    html = ["""<!doctype html><meta charset="utf-8"><title>MicroVoxel · Visibility</title>
<style>
body { background:#1c1b22; color:#faf8fa; font:16px system-ui; margin:3vw auto; width:94vw }
h1, h2 { color:#ffda58 } strong {color:#c4a4ee} a{color:#eacafa}
section { display:flex; flex-wrap:wrap; gap:14px } figure {margin:0}
img { image-rendering:pixelated; display:block } figcaption {margin:6px 0 12px}
</style>
<h1>MicroVoxel · Analytic visibility</h1>
<p>Earth 6.8 · Seed 3744885251 · Fixed face lighting · 6.25 cm native cells · 85° down</p>
<p>These are enlarged centre crops of the same bounded meadow.
The 74 m view uses the recorded climb camera. Other poses track the patch.
The displayed error is mean absolute RGB difference from the analytic CPU integral on an 8-bit scale.</p>"""]
    for label, height in (("near", 14), ("mid", 38), ("rise", 74), ("high", 135)):
        row = study[label]
        html.append(f"<h2>{height} m</h2><section>")
        for key, title in (("reference1", "Centre ray"), ("reference16", "16 samples"),
                           ("reference256", "256 samples"), ("analytic", "Analytic CPU"),
                           ("gpu", "Vulkan candidate")):
            path = folder / f"{label}-{key}.png"
            if not path.exists():
                continue
            image = base64.b64encode(path.read_bytes()).decode("ascii")
            with Image.open(path) as crop:
                width = crop.width * max(1, 384 // crop.width)
            text = f'{title} · {row[key]["rgb_mae"]:.3f}' if key in row else title
            html.append(f'<figure><img width="{width}" alt="{title}" src="data:image/png;base64,{image}">'
                        f'<figcaption>{text}</figcaption></figure>')
        html.append(f'</section><p>Changed pixels after regrouping on CPU &nbsp;'
                    f'<strong>{row["retile"]["different_pixels"]}</strong></p>')
    cross = study["crossing"]
    html.append(f'<h2>Banking through the previous thresholds</h2><p>'
                f'{cross["poses"]} poses · {cross["checked"]:,} pixels · '
                f'{cross["cpu_changed"]} CPU differences after regrouping</p>')
    if cross["gpu_tested"]:
        html.append(f'<p>Raw GPU vs CPU · {cross["gpu_changed"]} differing pixels · '
                    f'{cross["gpu_max_code"]} maximum channel difference · '
                    f'{cross["gpu_unresolved"]} unresolved pixels</p>')
    html.append("<h2>Vertical drift at 74 m</h2><p>Mean absolute change in green excess "
                "per 0.2 mm rise, measured over 11 intervals in 8-bit display codes. "
                "The rotating control uses one offset sample per frame without history.</p>")
    for mode in ("analytic", "rotating", "gpu"):
        values = [v[mode]["green"] for v in study["drift"].values() if mode in v]
        if not values:
            continue
        html.append(f'<p>{mode.capitalize()} &nbsp; <strong>{sum(values)/len(values):.5f}</strong></p>')
        print(f"Mean 0.2 mm step green change, {mode} {sum(values)/len(values):.5f}")
    html.append("<h2>Fixed orientation translation cache</h2>")
    sweep_errors = []
    for name, trial in study["sweep"].items():
        if trial.get("rejected"):
            html.append(f"<p>{name} exceeded the coverage or work limit</p>")
            continue
        text = (f'{name} · {trial["checked"]:,} evaluations · '
                f'{trial["nodes"]:,} cuts · {trial["device_bytes"]:,} device bytes')
        if "gpu" in trial:
            gpu = trial["gpu"]
            text += (f' · {gpu["unresolved"]} unresolved · '
                     f'{gpu["worst"]} maximum channel difference')
            sweep_errors.append(gpu["worst"])
        html.append(f"<p>{text}</p>")
    (folder / "index.html").write_text("\n".join(html))
    print("Visibility report", folder / "index.html")
    for name in ("near", "drift", "slide", "high"):
        if study["sweep"].get(name, {}).get("checked", 0) == 0:
            sys.exit(f"Missing required translation cache check for {name}. See study.json")
    if cross["gpu_tested"]:
        unresolved = cross["gpu_unresolved"] + sum(study["gpu_drift_unresolved"].values())
        for label in ("near", "mid", "rise", "high"):
            unresolved += study[label]["unresolved"]
        unresolved += sum(row["gpu"]["unresolved"] for row in study["sweep"].values() if "gpu" in row)
        if unresolved:
            sys.exit(f"GPU left {unresolved} unresolved pixel evaluations. See study.json")
        # This tolerance is only a numerical regression test. An answer
        # differing by even one code cannot certify an invisible switch.
        if max(sweep_errors + [cross["gpu_max_code"]] + [study[k]["gpu"]["max_code"]
                                         for k in ("near", "mid", "rise", "high")]) > 1:
            sys.exit("GPU exceeded one display code of error against analytic CPU")


def browse_review(folder, meta, end, movie):
    """Project the leaf in the two native readbacks, independently of the movie codec."""
    import base64
    from PIL import Image
    # This is the autonomous bite in deer_finds_a_tree_leaf_on_unmodified_earth.
    leaf = (-111107, 1694, -589623)
    point = [(c + .5) / 16 - eye for c, eye in zip(leaf, meta["eye"])] + [1.]
    matrix = meta["eye_relative_view_projection_columns"]
    x, y, _, w = [sum(a * b for a, b in zip(point, matrix[i::4])) for i in range(4)]
    with Image.open(folder / "000001.png") as before, Image.open(end) as after:
        p = (int(.5 * before.width * (1 + x / w)), int(.5 * before.height * (1 - y / w)))
        first, last = before.getpixel(p)[:3], after.getpixel(p)[:3]
        print("Tree leaf", leaf, "pixel", p, "early and late RGB", first, last, flush=True)
        width, height = before.size
    # Display the same original files in both panes, with an optional
    # screen-space guide around the projected point. No recoloring.
    def source(path):
        return base64.b64encode(path.read_bytes()).decode("ascii")

    page = f"""<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>MicroVoxel · A single bite</title>
<style>
body {{margin:3vw auto;padding:0 4vw;max-width:960px;background:#201f26;color:#faf9fc;font:16px/1.5 system-ui}}
h1 {{margin:0;font-size:clamp(26px,4vw,44px)}} header,figcaption {{color:#ffda58;font-weight:bold}}
p {{margin:.4em 0 1em}}video {{width:100%;display:block}}label {{display:block;padding:1em 0;cursor:pointer}}
section {{display:grid;grid-template-columns:1fr 1fr;gap:2vw}}figure {{margin:0;min-width:0}}
.zoom {{aspect-ratio:1.65;overflow:hidden;position:relative;background:#17151e}}
.zoom img {{position:absolute;left:50%;top:50%;width:{width/96*100}%;image-rendering:pixelated;
transform:translate({-100*(p[0]+.5)/width}%,{-100*(p[1]+.5)/height}%)}}
.zoom:after {{content:"";position:absolute;left:50%;top:50%;width:21%;aspect-ratio:1;
transform:translate(-50%,-50%);outline:2px solid #ffda58}}
body:has(input:not(:checked)) .zoom:after {{display:none}}
small {{display:block;color:#ccbbfa;margin-top:1em}}
</style>
<header>MICROVOXEL &nbsp; / &nbsp; EARTH &nbsp; / &nbsp; 2715813613</header>
<h1>A single bite</h1>
<p>Watch the deer's nose in the first second. The deer reaches a low branch and eats a single 6.25 cm leaf voxel.</p>
<video controls muted loop playsinline preload="metadata" src="data:video/mp4;base64,{source(movie)}"></video>
<label><input type="checkbox" checked> Mark the same spot in both frames</label>
<section><figure><figcaption>Before the bite</figcaption>
<div class="zoom"><img alt="Tree at the start of the recording" src="data:image/png;base64,{source(folder/'000001.png')}"></div></figure>
<figure><figcaption>After the deer lowers its head</figcaption>
<div class="zoom"><img alt="Tree at the end of the recording" src="data:image/png;base64,{source(end)}"></div></figure></section>
<small>Native frames at the same camera position · Cell {leaf} · Pixel {p} · RGB {first} → {last}</small>
<p>The square marks the projected leaf center. Other leaves can still be visible behind it.</p></html>"""
    (folder / "browse.html").write_text(page)
    (folder / "browse.html").replace(folder.parent / "browse.html")


def custom_population(report, controller, expected):
    """Use active territory records for identity. Stock animals can share a model name."""
    groups = [g for g in report["wildlife"]["families"] if g["custom"]]
    count = sum(g["actors"] for g in groups)
    key = {"walk": "custom", "fly": "conure", "swim": "koi"}[controller]
    models = report.get(key + "_models", [])
    if not count:
        raise ValueError(f"No active {expected} group. Choose a seed with suitable habitat.")
    if (models.count(expected) < count or len(models) != len(report.get(key + "_positions", []))
            or (key == "custom" and len(models) != count)):
        raise ValueError(f"Expected {count} active {expected} animals, got {models}")
    print(f"Custom wildlife {expected} · active actors {count} · groups {len(groups)}", flush=True)


def creature_scene(species, film=False, model=None, expedition_seed=None):
    """Exercise live companions in the normal Earth image and lighting pipeline."""
    suffix = "-" + str(expedition_seed) if expedition_seed is not None else ""
    population = model is not None and species == "expedition"
    folder = OUT / (("species" if population else species) + "-earth" + suffix)
    folder.mkdir(exist_ok=True)
    if model is not None:
        controller, expected, source = model
        if not population:
            species = {"walk": "beetle", "fly": "kingfisher", "swim": "trout"}[controller]
    # A six-second glimpse only reaches the first layer of the dune.
    # Record 72 s of simulation at 3x, within the clock's 100 ms tick limit.
    timelapse = film and species == "burrow"
    frames = 720 if timelapse else 180 if film else 32
    ticks = frames * (24 if timelapse else 8)
    if film and shutil.disk_usage(folder).free < (512 + 2 * frames) * 1024**2:
        raise ValueError("Insufficient scratch space for the Earth recording")
    if film and not (shutil.which("ffmpeg") and shutil.which("ffprobe")):
        raise ValueError("An Earth recording needs ffmpeg and ffprobe")
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        camera, seed, actors = {
            "conure": ("flowers", 3744885251, ("conure",)),
            "fox": ("companions", 1270969192, ("conure", "fox")),
            "pack": ("pack", 1270969192, ("conure", "fox")),
            "beetle": ("beetle", 1270969192, ("custom",)),
            "trout": ("trout", 44, ("koi",)),
            "kingfisher": ("kingfisher", 3744885251, ("conure",)),
            "burrow": ("burrow", 1270969192, ("meerkat",)),
            "wildlife": ("wildlife", 1270969192, ("conure", "fox", "meerkat", "deer", "spider", "humanoid")),
            "koi": ("koi", 44, ("koi",)),
            "flock": ("flock", 3744885251, ("conure",)),
            "school": ("school", 44, ("koi",)),
            "herd": ("herd", 3744885251, ("deer",)),
            "hunt": ("hunt", 1270969192, ("fox", "meerkat")),
            "browse": ("browse", 2715813613, ("deer",)),
            "nature": ("nature", 3744885251, ("deer", "conure")),
            "expedition": ("expedition", expedition_seed if expedition_seed is not None else 68, ()),
        }[species]
        preset = [camera]
        if species == "expedition":
            preset.append("--fresh")
        if model is not None:
            # Never reread the original after selecting a habitat from its contents.
            snapshot = Path(tmp) / "model.json"
            snapshot.write_bytes(source)
            if population:
                preset.extend(["--species", str(snapshot.resolve())])
            else:
                preset = ["creature", controller, str(snapshot.resolve())]
                camera = "custom"
        elif species in ("beetle", "kingfisher", "trout"):
            expected = json.loads((Path("creatures/examples") / (species + ".json")).read_text())["name"]
        if species == "expedition":
            preset.extend(["--seed", str(seed)])
        path, image = Path(tmp) / "report.json", Path(tmp) / (camera + ".png")
        env = dict(os.environ, FRONTIER_FIXED_REPLAY="1", FRONTIER_HIGHLANDS_SAVE="off")
        for key in ("conure", "fox", "koi"):
            env["FRONTIER_" + key.upper()] = "1" if key in actors else "0"
        if species == "pack":
            env["FRONTIER_FOX"] = "16"
        command = ["tools/play_earth.sh", *preset, "--route", "static", "--route-clock", "frame",
                   "--route-step", "0.1" if timelapse else "0.033333333", "--benchmark-input-lock", "--uncapped",
                   "--frames", str(frames), "--warmup", "0", "--report", str(path),
                   "--capture-on-exit", str(image)]
        if film:
            command.extend(["--width", "960", "--height", "540"])
            if timelapse:
                command.extend(["--eye", "-10528.74,123.19,-9999.69",
                                "--target", "-10524.92,121.48,-10000.5"])
            env["FRONTIER_RECORD_FRAMES"] = str(Path(tmp).resolve())
        subprocess.run(command, env=env, check=True, pass_fds=(9,))
        report = json.loads(path.read_text())
        capture = image.with_suffix(".capture.json")
        # Wildlife uses the embedded launcher and its ordinary Earth defaults.
        # Require real reconstruction work after the initial full frame.
        check_sampling(report, "adaptive")
        check_display(report, None, True)
        if report["native_volume"].get("worktree_shader") is not False:
            raise ValueError("Wildlife capture requires embedded shaders")
        if population:
            custom_population(report, controller, expected)
        underwater = controller == "swim" if population else species in ("koi", "trout", "school")
        if json.loads(capture.read_text()).get("camera_submerged") is not underwater:
            raise ValueError(f"Unexpected camera immersion in {camera}")
        if (not image.is_file() or not report.get("fixed_replay") or report["seed"] != seed
                or report.get("benchmark_requested_frames") != frames):
            raise ValueError(f"Expected the fixed {camera} camera and a {frames}-frame Earth replay")
        if species == "expedition":
            territories = report["wildlife"]["territories"]
            if not 1 <= len(territories) <= 6:
                raise ValueError(f"Expected a populated wildlife expedition, got {territories}")
            print("Earth territories", territories, flush=True)
            actors = [k for k in ("fox", "deer", "meerkat", "spider", "conure", "koi", "custom")
                      if report.get(k + "_positions")]
            if not actors:
                raise ValueError("No animals were reported")
        if species in ("flock", "school", "herd", "hunt", "nature", "browse", "expedition"):
            ecology = report["wildlife"]
            print("Wildlife", ecology)
            if (species == "browse" or film and species in ("herd", "nature")) and not ecology["grazed_cells"]:
                raise ValueError("No native plant cells were grazed")
            if film and species == "hunt" and not (ecology["pursuit_actor_ticks"]
                                                  and ecology["flee_actor_ticks"] and ecology["captures"]):
                raise ValueError("Expected pursuit, evasion and a physical catch")
        if species == "burrow":
            removed = report.get("burrow", {}).get("removed", 0)
            if removed <= 0:
                raise ValueError("Expected the meerkat to excavate native Earth cells")
            print("Burrow removed", removed, "native cells")
        for key in actors:
            at = report.get(key + "_positions", [])
            models = report.get(key + "_models", [])
            if species in ("beetle", "kingfisher", "trout"):
                if models != [expected]:
                    raise ValueError(f"Expected {expected}, got {models}")
            lo, hi = (4, 16) if key == "fox" and species == "pack" else (1, 1)
            if species in ("flock", "school", "herd", "nature"):
                lo, hi = (3, 12)
            if species == "expedition":
                lo, hi = (1, sum(g["actors"] for g in ecology["families"]))
            if species == "hunt" and key == "meerkat":
                lo, hi = (2, 6)
            if not lo <= len(at) <= hi or any(len(p) != 3 or not all(map(math.isfinite, p)) for p in at):
                raise ValueError(f"The {key} did not return a valid world position")
            if len(set(map(tuple, at))) != len(at):
                raise ValueError(f"Overlapping {key} actors")
            if report.get(key + "_parts", 0) < 2 or report.get(key + "_ticks", 0) not in (ticks - 1, ticks):
                raise ValueError(f"The {key} did not advance as expected in the live scene")
            print(models[0] if models else key, len(at), "actors,", report[key + "_parts"], "parts,", report[key + "_ticks"], "ticks at", at[0])
        if film:
            # These are actual post-composition GPU readbacks. Never compare
            # these frame times with perf runs. Keep raw frames temporary.
            movie = Path(tmp) / (camera + ".mp4")
            encode_recording(tmp, movie, frames, 960, 540)
            movie.replace(folder / movie.name)
            if species == "browse":
                browse_review(Path(tmp), json.loads(capture.read_text()), image, folder / movie.name)
                for frame in (1, 19, 52):
                    (Path(tmp) / f"{frame:06d}.png").replace(folder / f"browse-{frame}.png")
        for p in (image, path, capture):
            p.replace(folder / p.name)
    print("Earth companions", folder / image.name, flush=True)


def encode_recording(tmp, movie, frames, width, height, rate=30):
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-framerate", str(rate),
                    "-i", str(Path(tmp) / "%06d.png"), "-frames:v", str(frames),
                    "-pix_fmt", "yuv420p", "-c:v", "libx264", "-crf", "16",
                    "-threads", "3", "-movflags", "+faststart", str(movie)], check=True)
    metadata = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-select_streams", "v:0",
        "-show_entries", "stream=width,height,nb_read_frames,r_frame_rate",
        "-of", "json", str(movie)]))["streams"][0]
    if (metadata["width"], metadata["height"], metadata["r_frame_rate"],
            int(metadata["nb_read_frames"])) != (width, height, f"{rate}/1", frames):
        raise ValueError(f"Unexpected Earth recording {metadata}")
    print("Verified Earth video", movie.name, frames, f"frames at {rate} fps")


def verify_blast(event):
    """Account the direct edit and the finite dynamic work, independently."""
    if not event or event["removed"] <= 0 or not 0 < event["chips"] <= 32:
        raise ValueError(f"Missing excavation or physical debris {event}")
    detached = event["detached_materials"].values()
    mass = event["detached_exported_kg"]
    if (any(type(n) is not int or n <= 0 for n in detached)
            or sum(detached) != event["detached_exported"]
            or not math.isfinite(mass) or mass < 0 or (mass > 0) != bool(sum(detached))):
        raise ValueError("Invalid moving-body export")
    parts = event["materials"].values()
    for row in (*parts, event):
        if not 0 <= row["retained"] <= row["removed"] or row["removed"] != row["retained"] + row["exported"]:
            raise ValueError("Unbalanced removed material")
    if any(sum(row[k] for row in parts) != event[k] for k in ("removed", "retained", "exported")):
        raise ValueError("Material totals do not match the direct edit")
    kg = [event[k] for k in ("removed_kg", "retained_kg", "exported_kg")]
    if not all(math.isfinite(x) and x >= 0 for x in kg) or not math.isclose(kg[0], sum(kg[1:]), rel_tol=1e-9):
        raise ValueError("Unbalanced direct mass")
    costs = [event[k] for k in ("pressure_work_j", "pressure_damage_j", "chip_motion_j",
                                 "release_motion_j", "remaining_j")]
    if (not all(math.isfinite(x) and x >= 0 for x in costs)
            or not math.isclose(event["budget_j"], sum(costs), rel_tol=1e-6, abs_tol=1e-5)):
        raise ValueError("Unbalanced pressure work")


def verify_wreckage_work(damage):
    loss = damage["wreckage_pair_loss_j"]
    costs = [damage["wreckage_pair_" + k + "_j"] for k in ("joints", "launch", "heat")]
    if (not all(math.isfinite(x) and x >= 0 for x in (loss, *costs))
            or not math.isclose(loss, sum(costs), rel_tol=1e-6, abs_tol=1e-5)):
        raise ValueError("Unbalanced wreckage impact work")


def verify_hangar(report, frames):
    verify_wreckage_work(report["destruction"])
    mine = report["mining"]
    scene = mine["hangar"]
    audit = scene["audit"]
    impact = report["rubble_aircraft"]
    print("Hangar", scene, "rubble contacts", impact, flush=True)
    if not scene["scripted"] or (scene["standing"], scene["loose"]) != (413696, 512):
        raise ValueError("Incorrect starting geometry")
    if frames <= 120:
        if scene["cut_frame"] is not None or mine["last_blast"] is not None:
            raise ValueError("Hangar detonated ahead of schedule")
        return
    verify_blast(mine["last_blast"])
    if scene["cut_frame"] != 120 or scene["sleeping_at_charge"] != 64:
        raise ValueError("All 64 loose blocks must have fallen asleep before the scheduled cut")
    if frames >= 210:
        if (scene["blocks_woken"] != 64 or scene["direct"] != 69070
                or audit["unique_standing_transfer"] is not True
                or audit["standing_after"] != 280208 or audit["released"] != 64418
                or any(audit[key] != 64 for key in ("panels_released", "bores_at_rest",
                                                   "bores_at_release", "bores_in_flight"))):
            raise ValueError("Hangar transfer, wake or native bore check failed")
        if not impact["two_way_groups"]:
            raise ValueError("No two-way parked aircraft contact was recorded")


def collapse_intervals(report, frames, trigger, six=None):
    """Frame i records the interval since frame i-1 started, including CPU work and waits."""
    rows = report.get("frame_observations", {}).get("frames", [])
    sample_count = report["frames"]["sample_count"]
    if (len(rows) != frames or not 0 < sample_count < frames
            or report["frames"].get("accepted_frames") != sample_count):
        raise ValueError("Expected a complete untruncated frame trace with warmup")
    intervals = [row["frame_ms"] for row in rows[-sample_count:]]
    if any(not math.isfinite(x) or x <= 0 for x in intervals):
        raise ValueError("Invalid measured frame interval")
    start = frames - sample_count - 1

    def stats(first, last):
        xs = intervals[first-start:last-start]
        ordered = sorted(xs)
        return dict(first=first, count=len(xs), total_ms=sum(xs), mean_fps=1000 * len(xs) / sum(xs),
                    p95_ms=ordered[math.ceil(len(xs) * .95) - 1],
                    p99_ms=ordered[math.ceil(len(xs) * .99) - 1], worst_ms=ordered[-1],
                    worst_at=first + xs.index(ordered[-1]), over_33ms=sum(x > 1000 / 30 for x in xs))

    end = frames - 1
    if not start < trigger < end:
        raise ValueError("No measured intervals on both sides of the trigger")
    if six is not None and not trigger < six < end:
        raise ValueError("Missing live collapse window")
    split = six if six is not None else min(end, trigger + 60)
    result = {"all": stats(start, end), "before": stats(start, trigger),
              ("seconds_2_to_6" if six is not None else "first_second"): stats(trigger, split)}
    if end > split:
        result["later"] = stats(split, end)
    return result


def check_live_hangar(report):
    run = report["live_hangar"]
    physics = report["interactive_physics"]
    if (not run["complete"] or run["scene_steps"] != 2400 or run["scene_hz"] != 120
            or physics["requested_ns"] != 20_000_000_000 or physics["admitted_ns"] != 20_000_000_000
            or physics["outstanding_ns"] or report["fixed_replay"] or not 20 <= run["wall_s"] < 120
            or not 0 < run["trigger_frame"] < run["six_second_frame"]):
        raise ValueError(f"Live hangar did not finish all physics deadlines {run} {physics}")
    count = len(report["frame_observations"]["frames"])
    if count >= 3600 or report["frames"]["sample_count"] != count - 11:
        raise ValueError("Unexpected live frame trace length")
    return count


def demolition_scene(args):
    """Measure the unrecorded run separately from any readback or encoding."""
    perf = args.mode == "perf"
    live = perf and args.live
    film = not perf and args.film
    seed = 44 if perf or args.seed is None else args.seed
    construction = getattr(args, "construction", False)
    name = "construction" if construction else "hangar" if args.hangar else "lookout"
    rate = 60 if perf or args.hangar else 30
    frames = (1200 if args.hangar else 150) if perf else (args.ticks or (360 if args.hangar else 108))
    if construction or (perf and args.profile_collapse):
        frames = 360
    width = args.width or (960 if film else 1280)
    height = width * 9 // 16
    if film and not (shutil.which("ffmpeg") and shutil.which("ffprobe")):
        raise ValueError("A recorded demolition needs ffmpeg and ffprobe")
    # Reserve enough room for incompressible RGBA plus the final capture.
    if film and shutil.disk_usage(OUT).free < frames * width * height * 4 + (384 << 20):
        raise ValueError("Insufficient space for the temporary frames. Use fewer --ticks or a still.")
    folder = Path(tempfile.mkdtemp(prefix=name + ("-live-" if live else "-" + args.mode + "-"), dir=OUT))
    print("Construction" if construction else "Demolition", folder, flush=True)
    path = folder / "report.json"
    image = folder / (name + ".png")
    preset = [] if construction else ["hangar" if args.hangar else "demolition"]
    command = ["tools/play_earth.sh", *preset, "--seed", str(seed),
               "--width", str(width), "--height", str(height), "--weather", "clear",
               "--route", "static", "--route-clock", "frame",
               "--route-step", "0.016666667" if rate == 60 else "0.033333333",
               "--benchmark-input-lock", "--uncapped",
               *(["--seconds", "120"] if live else ["--frames", str(frames)]),
               "--warmup", "10" if perf else "0", "--report", str(path)]
    if not perf and not construction:
        command.extend(["--capture-on-exit", str(image)])
    env = dict(os.environ, FRONTIER_FIXED_REPLAY="0" if live else "1",
               FRONTIER_LIVE_HANGAR="1" if live else "0", FRONTIER_HIGHLANDS_SAVE="off",
               FRONTIER_SERIAL_AIRCRAFT="1" if perf and args.serial_aircraft else "0",
               FRONTIER_PHYSICS_TIMING="1" if perf and args.profile_collapse else "0")
    if construction:
        # Keep the construction overlay and suppress the variable frame-time panel.
        env.update(FRONTIER_BUILD_STUDY="film" if film else "stills",
                   FRONTIER_EARTH_BOMBS="0", FRONTIER_HIDE_HUD="1")
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        if film or construction:
            env["FRONTIER_RECORD_FRAMES"] = str(Path(tmp).resolve())
        peak_mib = None
        if perf and sys.platform.startswith("linux"):
            # Wait only for this process. The build often consumes more memory than play.
            with subprocess.Popen(command, pass_fds=(9,), env=env) as proc:
                _, status, usage = os.wait4(proc.pid, 0)
                proc.returncode = os.waitstatus_to_exitcode(status)
                if proc.returncode:
                    raise subprocess.CalledProcessError(proc.returncode, command)
                peak_mib = usage.ru_maxrss / 1024
        else:
            subprocess.run(command, pass_fds=(9,), env=env, check=True)
        report = json.loads(path.read_text())
        if live:
            frames = check_live_hangar(report)
        check_sampling(report, "default")
        if (report["seed"] != seed or report.get("fixed_replay") != (not live)
                or (not live and report["benchmark_requested_frames"] != frames) or report["benchmark_failed"]
                or report["benchmark_interrupted"] or report["output"] != {"width": width, "height": height}
                or report["native_volume"].get("display_sampling") != "adaptive"):
            raise ValueError("Expected a complete native Earth demolition with embedded desktop settings")
        mine = report["mining"]
        if construction:
            study = report["construction"]
            if (mine["impacts"] != 3 or mine["detached_voxels"] != 7168
                    or study["released_cells"] != 5120 or study["peak_drop_m"] < .35
                    or study["peak_tilt_deg"] < 10 or mine["last_blast"] or mine["demolition"]):
                raise ValueError(f"Construction did not release and tip the rotated arch {study}")
            if film:
                encode_recording(tmp, folder / "construction.mp4", frames, width, height, rate)
            stills = {26: "panel-preview", 54: "panel", 91: "opening-preview", 122: "arch",
                      158: "copy", 189: "rotated-stamp", 220: "pair", 254: "notch-preview",
                      289: "release-preview", 310: "drop", 332: "tip", 359: "result"}
            for frame, stage in stills.items():
                shutil.move(Path(tmp) / f"{frame:06}.png", folder / f"{frame:03}-{stage}.png")
            print("Construction", study, flush=True)
            return
        if args.hangar:
            verify_hangar(report, 1200 if live else frames)
        else:
            drop = mine["demolition"]
            event = mine["last_blast"]
            if not drop["scripted"] or drop["placed"] < 10000:
                raise ValueError(f"Missing lookout {drop}")
            if frames <= 24:
                if event or mine["rigid_bodies"] or drop["first_release"] is not None:
                    raise ValueError("Lookout fell before its supports were cut")
            else:
                if drop["cut_frame"] != 24:
                    raise ValueError("Lookout charge missed the scheduled frame")
                verify_blast(event)
            if frames >= 60 and (drop["first_release"] is None or drop["first_release"] < 24
                    or drop["largest_piece_drop_m"] < 0.2 or not mine["rigid_bodies"]):
                raise ValueError(f"No falling native structure detected {drop}")
            print("Lookout", drop, "blast", event, flush=True)
        if perf:
            med, p95, p99 = timings(report, frames, live=live)
            if live:
                run = report["live_hangar"]
                phases = collapse_intervals(report, frames, run["trigger_frame"], run["six_second_frame"])
                if abs(phases["all"]["total_ms"] - run["wall_s"] * 1000) > .05:
                    raise ValueError("Live trace dropped a measured interval")
                print("Hangar live", run, report["interactive_physics"], flush=True)
            else:
                phases = collapse_intervals(report, frames, 120 if args.hangar else 24)
            if peak_mib is not None:
                phases["all"]["peak_process_mib"] = peak_mib
                print(f"Peak RSS {peak_mib:.1f} MiB")
            (folder / "intervals.json").write_text(json.dumps(phases, indent=2) + "\n")
            info = phases["all"]
            if report["frames"]["sample_count"] < frames - 11:
                raise ValueError("Missing measured frames in the collapse")
            print(f"{name} {width}x{height}, p50 {med:.2f} ms ({1000/med:.1f} median FPS), "
                  f"p95 {p95:.2f} ms, p99 {p99:.2f} ms, worst {info['worst_ms']:.2f} ms, "
                  f"{info['over_33ms']} over 33.3 ms, {info['mean_fps']:.1f} mean FPS", flush=True)
            for key, phase in phases.items():
                if key != "all":
                    print(f"  {key} {phase['mean_fps']:.1f} FPS over {phase['count']} intervals, "
                          f"p95 {phase['p95_ms']:.2f}, p99 {phase['p99_ms']:.2f}, "
                          f"worst {phase['worst_ms']:.2f} ms after frame {phase['worst_at']}")
        elif not image.is_file():
            raise ValueError("Missing demolition capture")
        elif film:
            encode_recording(tmp, folder / (name + ".mp4"), frames, width, height, rate)
            for frame in ((85, 121, 153, 179, 225, 300) if args.hangar else (15, 26, 38, 55, 85)):
                if frame < frames:
                    shutil.copyfile(Path(tmp) / f"{frame:06}.png", folder / f"frame-{frame}.png")


def water_scene(args):
    """Capture the actual window after fixed simulation ticks, including dynamic water."""
    folder = Path(tempfile.mkdtemp(prefix="water-" + args.water_scene + "-", dir=OUT))
    print("Water capture", folder, flush=True)
    seed = args.seed if args.seed is not None else 44
    width = args.width or 1280
    env = dict(os.environ, FRONTIER_FIXED_REPLAY="1")
    default = args.sampling == "default"
    if not default:
        env["FRONTIER_SAMPLING"] = args.sampling
    if args.water_scene == "jetski":
        env["FRONTIER_JET_DEMO"] = "1"
    elif args.water_scene == "ship":
        env["FRONTIER_SAIL_DEMO"] = "1"
        env["FRONTIER_SAIL_SAVE"] = str(folder / "trial.bin")
    path = folder / "report.json"
    image = folder / "scene.png"
    command = ["tools/play_earth.sh", args.water_scene, "--seed", str(seed),
               "--width", str(width), "--height", str(width * 9 // 16),
               "--route", "static", "--route-clock", "frame", "--route-step", "0.033333333",
               "--benchmark-input-lock", "--uncapped", "--frames", str(args.ticks or 60),
               "--warmup", "0", "--report", str(path), "--capture-on-exit", str(image)]
    subprocess.run(command, pass_fds=(9,), env=env, check=True)
    report = json.loads(path.read_text())
    if not image.is_file() or report["seed"] != seed or "voxel_ripples" not in report:
        raise ValueError("Expected a live Earth water capture at the requested seed")
    volume = report.get("native_volume", {})
    if default and volume.get("worktree_shader") is not args.shaders:
        raise ValueError("Unexpected shader source for the default Earth display")
    motion = volume.get("water_surface", {})
    if (not report.get("fixed_replay") or report.get("benchmark_requested_frames") != (args.ticks or 60)
            or volume.get("display_sampling") != ("adaptive" if default else args.sampling)
            or volume.get("integrated_meadow", False) != (default or args.meadow)):
        raise ValueError("The live water capture used a different clock, frame count or renderer")
    if report["wake_impulses"]["worker_failures"]:
        raise ValueError("The water worker failed during this capture")
    if args.water_scene == "waterfall":
        spring = report.get("highlands_spring")
        if not spring or spring["airborne_cells"] <= 0 or spring["drop_m"] <= 0:
            raise ValueError("Waterfall did not produce a free jet")
        if (args.ticks or 60) >= 45 and motion.get("peak_channel_changed_cells", 0) <= 0:
            raise ValueError("No native pool or channel displacement in the waterfall capture")
        print("Waterfall", spring)
    else:
        if "ocean_launch_m" not in report:
            raise ValueError("Missing surveyed ocean launch")
        print("Ocean launch", report["ocean_launch_m"])
    print("Water surface", motion)
    print("Ripples", report["voxel_ripples"], image)


def visual(args):
    if getattr(args, "water_scene", None):
        return water_scene(args)
    options, sources = survey_options(args)
    # A replay manifest can be a list of poses with no reference images.
    # Pair identical ranges by default. An extended native hit capture
    # also supports a labelled 6 km horizon comparison on the same rays.
    reference = None
    horizon_pair = False
    if args.replay:
        parent = args.replay.resolve().parent
        inventory = parent / "complete.json"
        settings = json.loads((parent / "run.json").read_text())
        far = settings.get("far", 6000)
        horizon_pair = (args.horizon and args.far == 6000 and far > 6000
                        and settings.get("native_hit_audit", False)
                        and any(parent.glob("*.ranges.npz")))
        if inventory.is_file() and (args.far is None or args.far == far or horizon_pair):
            record = json.loads(inventory.read_text())
            if not reusable(parent, record["key"]):
                sys.exit("Reference gallery has changed since capture")
            reference = parent
            sources = (*sources, inventory)
    if args.metrics_only and reference is None:
        sys.exit("--metrics-only needs a verified ./eval gallery as --replay")
    if args.shaders:
        sources = (*sources, *SHADERS)
    key = visual_key(options, sources)

    def capture(folder):
        run(sys.executable, "tools/flyover.py", folder, *options)
        if reference:
            # Only write comparison files in the new gallery. Keep the
            # reference reusable even if comparison or validation fails.
            from survey_review import frames, pair
            baseline = frames(reference)
            if args.metrics_only and (not baseline or frames(folder).keys() != baseline.keys()):
                sys.exit("Incomplete metrics replay")
            pair(reference, baseline, folder, horizon_pair=horizon_pair)
        if (args.shaders or args.metrics_only) and visual_key(options, sources) != key:
            sys.exit("Worktree changed while capturing the gallery")

    if args.metrics_only:
        # Temporary PNGs can be much larger than the retained measurements.
        # Allow a local scratch volume without relocating the reference.
        scratch_dir = os.environ.get("EVAL_REPLAY_TMPDIR") or OUT
        with tempfile.TemporaryDirectory(prefix="replay-", dir=scratch_dir) as scratch:
            candidate = Path(scratch) / "gallery"
            capture(candidate)
            report = Path(tempfile.mkdtemp(prefix="metrics-", dir=OUT))
            for name in ("comparison.json", "run.json", "frames.jsonl"):
                shutil.copyfile(candidate / name, report / name)
            (report / "source.json").write_text(json.dumps(dict(key=key, reference=str(reference))))
            print("Saved paired measurements", report)
        return
    if not args.fresh:
        for folder in sorted(OUT.glob("visual-*/gallery"), key=lambda p: p.stat().st_mtime, reverse=True):
            if reusable(folder, key):
                print("Reusing", folder / "index.html")
                return
    folder = Path(tempfile.mkdtemp(prefix="visual-", dir=OUT)) / "gallery"
    capture(folder)
    files = {p.name: digest(p) for p in folder.iterdir() if p.is_file()}
    (folder / "complete.json").write_text(json.dumps(dict(key=key, files=files)))


def flight_settings(report, width=1280, route="Fly"):
    rep = report["representation"]
    if (report["renderer_backend"] != "volumetric-highlands" or rep["levels"] != 1
            or rep["finest_spacing_m"] != 0.0625 or rep["triangles"] != 0
            or report["visual"]["render_scale"] != 1 or report["voxel_filter"]
            or report["native_shading_filter"] or report["vsync"]
            or report["route_clock"] != "frame" or report["route"] != route
            or report["warmup"]["frames"] != 30
            or report["output"] != {"width": width, "height": width * 9 // 16}):
        raise ValueError("Flight did not use the requested native benchmark settings")
    return {key: report[key] for key in ("seed", "camera_start", "projection", "adapter",
            "route_step_seconds", "route_speed_mps", "msaa_samples")}


def timings(report, frames, *, live=False):
    stats = report["frames"]
    values = [stats[name + "_ms"] for name in ("p50", "p95", "p99")]
    if (report["benchmark_failed"] or report["benchmark_interrupted"]
            or (not live and report["benchmark_requested_frames"] != frames)
            or stats["sample_count"] < frames - 31 or report["projection"]["far_m"] != 6000
            or not all(isinstance(v, (int, float)) and math.isfinite(v) and v > 0 for v in values)):
        raise ValueError("Invalid or incomplete flight report")
    return values


def check_sampling(report, expected, *, desktop_reset_frames=None):
    native = report.get("native_volume", {})
    if expected == "default":
        if not native.get("integrated_meadow") or native.get("worktree_shader") is not False:
            raise ValueError("Expected embedded desktop defaults with integrated meadow")
        if desktop_reset_frames is not None:
            # At 1,000 m/s and 30 Hz each camera step exceeds the 32 m limit.
            counts = native.get("reconstruction", {})
            if (native.get("display_sampling") != "adaptive"
                    or native.get("encoded_frames") != desktop_reset_frames
                    or counts.get("full_frame_seeds") != desktop_reset_frames
                    or counts.get("interleaved_frames") != 0
                    or counts.get("full_resolution_frames") != 0):
                raise ValueError("Expected a fresh full-frame seed at every sonic step")
            return
        expected = "adaptive"
    if native.get("display_sampling", "native") != expected:
        raise ValueError("Requested display sampler did not run")
    counter = "full_resolution_frames" if expected in ("temporal1", "stable") else "interleaved_frames"
    if expected != "native" and native.get("reconstruction", {}).get(counter, 0) < 1:
        raise ValueError("No moving frames used reconstruction")


def publication_windows(native, length, samples):
    """Relate publication to intervals without claiming GPU causality.

    The frame interval is recorded at the beginning of a frame. Look
    at the next three intervals after a publication, allowing for queuing.
    Avoid pairing a truncated or multi-sample trace with encode indices.
    """
    changes = (native.get("local_publication") or {}).get("recent")
    if not changes or native.get("encoded_frames") != length:
        return None
    first = length - len(samples)
    affected = set()
    windows = []
    for change in changes:
        index = change["encode_index"]
        if not first <= index + 1 < length:
            continue
        span = range(index + 1 - first, min(index + 4, length) - first)
        affected.update(span)
        windows.append(dict(encode_index=index, following_ms=[samples[j] for j in span]))
    if not windows:
        return None
    return dict(windows=windows, intervals=len(affected),
                max_following_ms=max(samples[i] for i in affected),
                max_other_ms=max((t for i, t in enumerate(samples) if i not in affected),
                                  default=None))


def diagnostics(report):
    """Use the same measured tail as the reported frame intervals.

    Stage timestamps are asynchronous samples. Their medians don't add
    up to a measured frame and their maxima needn't be simultaneous.
    """
    native = report.get("native_volume") or {}
    data = {k: native[k] for k in ("variant", "source_version", "active_buffer_bytes",
                                    "condensate_texture_bytes", "nearby", "reconstruction",
                                    "local_publication") if k in native}
    if "render_appearance_version" in report:
        data["render_appearance_version"] = report["render_appearance_version"]
    stats = report["frames"]
    rows = report.get("frame_observations", {}).get("frames", [])
    count = stats["sample_count"]
    if 0 < count <= len(rows) and count == stats.get("accepted_frames"):
        samples = [row["frame_ms"] for row in rows[-count:]]
        if all(math.isfinite(t) and t >= 0 for t in samples):
            data["max_frame_ms"] = max(samples)
            data["measured_intervals"] = len(samples)
            data["frames_over_16ms"] = sum(t > 1000 / 60 for t in samples)
            data["frames_over_33ms"] = sum(t > 1000 / 30 for t in samples)
            shifts = publication_windows(native, len(rows), samples)
            if shifts:
                data["publication_intervals"] = shifts
    stages = (report.get("native_visibility_gpu") or {}).get("stages", [])
    data["gpu"] = {
        stage: report[f"native_{stage}_gpu"] for stage in stages
        if (report.get(f"native_{stage}_gpu") or {}).get("samples", 0)
    }
    return data


def check_display(report, cutoff, meadow):
    native = report.get("native_volume") or {}
    if native.get("integrated_meadow", False) != meadow:
        raise ValueError("Meadow experiment mismatch")
    if native.get("diagnostic_range_m") != cutoff:
        raise ValueError("Diagnostic range mismatch")


def perf(mode, baseline, tolerance, width=1280, shaders=False, sampling="native", workload="flight",
         horizon=False, cutoff=None):
    folder = Path(tempfile.mkdtemp(prefix="perf-", dir=OUT))
    out = folder / "flights"
    print("Results", out, flush=True)
    frames = {"quick": 120, "short": 240, "long": 3031}[mode]
    routes = ["inlet", "trough", "basalt"] if mode == "long" else ["needles", "valley", "crest"]
    if workload == "motion":
        routes = ["glade", "canopy", "crossing"]
    elif workload == "terrain":
        routes = ["flowers", "woodland", "cliffs"]
    elif workload == "meadow":
        routes = ["overhead"]
    elif workload in ("stream", "sonic", "sonic40"):
        frames = {"stream": 360, "sonic": 120, "sonic40": 160}[workload]
        routes = ["sound", "saddle", "dash"]
    desktop = sampling == "default"
    control = "default" if desktop else "native"
    meta = dict(mode=mode, width=width, height=width * 9 // 16, candidate=digest(BIN), machine=machine_info(),
                worktree_shaders={str(p): digest(p) for p in SHADERS} if shaders else None,
                sampling=sampling, baseline_sampling=control if baseline else None, workload=workload,
                display_horizon=horizon,
                baseline=digest(baseline) if baseline else None,
                max_p95_increase_percent=tolerance, routes={})
    if desktop:
        print("Desktop defaults on both builds, verifying adaptive reconstruction and integrated meadow.")
    elif sampling != "native":
        print(f"Experimental {sampling} display reconstruction. Baselines use native rays.")
    meadow = desktop or os.environ.get("FRONTIER_EVAL_MEADOW") == "1"
    if meadow:
        meta["integrated_meadow"] = True
    wide_history = os.environ.get("FRONTIER_EVAL_WIDE_HISTORY") == "1"
    if wide_history:
        meta["history_limit_m"] = 48
    if cutoff:
        print(f"Diagnostic only: missing geometry beyond {cutoff} m", flush=True)
        os.environ["FRONTIER_EVAL_RANGE_M"] = str(cutoff)
        meta["diagnostic_range_m"] = cutoff
    else:
        os.environ.pop("FRONTIER_EVAL_RANGE_M", None)
    run("tools/verify_ranges.sh", baseline or "-", BIN, out, mode, str(width), sampling, workload,
        str(int(horizon)))
    if shaders and any(digest(p) != meta["worktree_shaders"][str(p)] for p in SHADERS):
        sys.exit("Worktree shader changed during flight")
    failures = []
    for route in routes:
        result = meta["routes"][route] = {}
        for label in (["after", "before"] if baseline else ["after"]):
            report = json.loads((out / f"{route}-{label}.json").read_text())
            check_display(report, cutoff, meadow)
            if report.get("native_volume", {}).get("history_limit_m", 32) != (48 if wide_history else 32):
                raise ValueError("Unexpected temporal history limit")
            check_sampling(report, sampling if label == "after" else control,
                           desktop_reset_frames=frames if desktop and workload == "sonic" else None)
            if report.get("native_volume", {}).get("worktree_shader", False) != (shaders and label == "after"):
                sys.exit("A baseline must be a self-contained build with embedded shaders")
            beyond = report.get("native_volume", {}).get("display_horizon", {})
            if beyond.get("active", False) != (horizon and label == "after"):
                raise ValueError("Unexpected display horizon mode")
            kind = {"glade": "WalkTurnReturn", "canopy": "BankReturn",
                    "saddle": "BankReturn"}.get(route, "Fly")
            settings = flight_settings(report, width, kind)
            if workload == "meadow" and (settings["route_speed_mps"] != .75 or not math.isclose(
                    settings["route_step_seconds"], 1 / 30, rel_tol=1e-6)):
                raise ValueError("Unexpected overhead descent speed or step")
            if workload in ("stream", "sonic", "sonic40"):
                expected = ({"sound": 240, "saddle": 220, "dash": 425} if workload == "stream"
                            else dict.fromkeys(routes, 1000))
                if (settings["route_speed_mps"] != expected[route]
                        or not math.isclose(settings["route_step_seconds"], 1 / (40 if workload == "sonic40" else 30), rel_tol=1e-6)):
                    raise ValueError(f"Unexpected speed or step on {route}")
            if settings != result.setdefault("settings", settings):
                raise ValueError(f"Unmatched camera, route or GPU for {route}")
            result[label] = timings(report, frames)
            result[label + "_details"] = diagnostics(report)
        print(route, "p50/p95/p99 ms", *(round(t, 2) for t in result["after"]))
        details = result["after_details"]
        stages = [f"{stage} {sample['p50_ms']:.2f}" for stage, sample in details["gpu"].items()
                  if sample.get("p50_ms") is not None]
        if stages:
            print("  GPU medians in ms", "  ".join(stages))
        if "max_frame_ms" in details:
            print(f"  worst {details['max_frame_ms']:.2f} ms, "
                  f"{details['frames_over_33ms']} intervals over 1/30 s, "
                  f"{details['frames_over_16ms']} over 1/60 s of {details['measured_intervals']}")
        windows = details.get("publication_intervals")
        if windows:
            print(f"  {len(windows['windows'])} measured shifts, "
                  f"worst of {windows['intervals']} following intervals "
                  f"{windows['max_following_ms']:.2f} ms")
        if workload in ("stream", "sonic", "sonic40") and (not windows or len(windows["windows"]) < 2):
            raise ValueError(f"Expected multiple measured terrain shifts on {route}")
        if baseline:
            earlier = result["before_details"].get("source_version")
            later = details.get("source_version")
            if earlier != later:
                print(f"  source versions {earlier or 'unreported'} to {later or 'unreported'}, workload may differ")
            increase = 100 * (result["after"][1] / result["before"][1] - 1)
            print(f"  p95 change {increase:+.1f}%")
            if increase > tolerance:
                failures.append(route)
    (folder / "summary.json").write_text(json.dumps(meta, indent=2))
    if failures:
        sys.exit("Investigate p95 regressions on " + ", ".join(failures))
    return folder, meta


def range_sweep(args):
    # Compare identical flights within one build. Stage medians are diagnostic
    # only. They cannot be summed to reconstruct individual frame times.
    results = []
    for distance in args.cutoffs:
        folder, meta = perf("quick", None, args.max_p95_increase, args.width, True,
                            workload=args.workload, cutoff=distance if distance < 6000 else None)
        if results:
            control = results[0][2]
            for key in ("worktree_shaders", "candidate"):
                if meta[key] != control[key]:
                    raise ValueError("Build or shader changed between ranges")
            for route, run in meta["routes"].items():
                if run["settings"] != control["routes"][route]["settings"]:
                    raise ValueError(f"Flight changed between ranges on {route}")
        results.append((distance, folder, meta))
    print("Diagnostic only. Short ranges omit geometry and change shading.")
    print("route range_m p50_ms p95_ms p99_ms beam_ms trace_ms resume_ms shade_ms run")
    for distance, folder, meta in sorted(results, key=lambda row: row[0]):
        for route, run in meta["routes"].items():
            gpu = run["after_details"]["gpu"]
            medians = [gpu.get(k, {}).get("p50_ms") for k in ("beam", "trace", "resume", "shade")]
            print(route, distance, *["-" if t is None else f"{t:.2f}"
                                     for t in (*run["after"], *medians)], folder.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    q = modes.add_parser("quick", help="select CPU checks by working changes or explicit area")
    q.add_argument("areas", nargs="*", metavar="AREA", help=", ".join(AREAS))
    q.add_argument("--shaders", action="store_true", help="build the local development launcher with worktree shaders")
    v = modes.add_parser("visual", help="small Earth survey and contact sheet")
    definition = v.add_mutually_exclusive_group()
    definition.add_argument("--model", type=Path, help="inspect a local creature JSON definition in the motion lab or with --in-game")
    definition.add_argument("--species", type=Path, help="capture a wildlife JSON population with --creature expedition --in-game")
    v.add_argument("--creature", choices=["meerkat", "beetle", "kingfisher", "trout", "fox", "deer", "spider", "humanoid",
                                          "koi", "conure", "burrow", "climber", "crossing", "collision", "pack", "injury", "shore", "wildlife", "ecosystem",
                                          "herd", "hunt", "flock", "school", "nature", "browse", "expedition"],
                   help="interactive procedural creature study")
    capture = v.add_mutually_exclusive_group()
    capture.add_argument("--film", action="store_true", help="also record the creature study as MP4")
    capture.add_argument("--stills", action="store_true", help="render creature preview frames without MP4")
    capture.add_argument("--recovery", action="store_true", help="film side, inverted and knockdown recovery tests")
    capture.add_argument("--herd", action="store_true", help="compare 20 individuals of a species at a common scale")
    capture.add_argument("--play", action="store_true", help="drive a creature live in a local Chrome window")
    v.add_argument("--in-game", action="store_true", help="capture a live Earth creature preset, add --film for six seconds of presented frames")
    capture.add_argument("--turntable", action="store_true", help="record a 360 degree studio view of the four animals")
    v.add_argument("--cached-pair", nargs=2, type=Path, metavar=("REFERENCE", "REPLAY"),
                   help="re-score two complete visual gallery folders without capturing again")
    v.add_argument("--water-scene", choices=("waterfall", "ship", "jetski", "rowboat"),
                   help="capture a live 30 Hz Earth water scene with physics and report")
    v.add_argument("--construction", action="store_true", help="build, copy, rotate and topple an Earth arch with optional --film")
    v.add_argument("--hangar", action="store_true", help="capture falling panels above a DA62 with optional --film")
    v.add_argument("--demolition", action="store_true", help="capture the live lookout collapse with optional --film")
    v.add_argument("--ticks", type=int, help="fixed simulation frames for --water-scene (60) or --demolition (108)")
    v.add_argument("--desktop-package", type=Path, help="test a downloaded Linux executable without rebuilding")
    v.add_argument("--desktop", action="store_true", help="verify the packaged menu and Earth spawn modes")
    v.add_argument("--design", help="with --desktop, inspect a local design in the live launcher preview only")
    v.add_argument("--fresh", action="store_true")
    v.add_argument("--metrics-only", action="store_true",
                   help="compare a verified replay and discard its temporary images")
    v.add_argument("--count", type=int, help="number of fresh cameras (default 12)")
    v.add_argument("--seed", type=int, help="survey seed (default 68)")
    v.add_argument("--width", type=int, choices=(320, 640, 960, 1280, 1920))
    v.add_argument("--far", type=int, help="Earth survey range in metres")
    v.add_argument("--cloud-coverage", type=float, help="cloud coverage from 0 to 1, inherited on replay")
    v.add_argument("--overcast", type=float, help="overcast from 0 to 1, inherited on replay")
    v.add_argument("--weather", choices=("off", "clear", "dynamic", "rain", "convective"),
                   help="freeze a local Earth solver publication, inherited on replay")
    v.add_argument("--weather-phase", type=float, help="interpolation between snapshots, 0 to 1")
    v.add_argument("--weather-age", type=int,
                   help="seconds of development before the first snapshot, in two-second steps (default 148)")
    v.add_argument("--replay", type=Path, help="repeat every accepted camera in a frames.jsonl")
    shader_help = "read the terrain shader from the checkout to avoid rebuilding Rust for WGSL edits"
    v.add_argument("--shaders", action="store_true", help=shader_help)
    meadow_help = "experiment with projected distant shoot coverage (changes visible hits)"
    history_help = "test a 48 m temporal history limit instead of 32 m"
    v.add_argument("--wide-history", action="store_true", help=history_help)
    v.add_argument("--meadow", action="store_true", help=meadow_help)
    v.add_argument("--unified", action="store_true", help="analytic Earth visibility study on a fixed native volume")
    v.add_argument("--hits", action="store_true", help="hash native first-hit records for every view")
    horizon_help = "experimental display horizon beyond the local 6 km Earth range"
    v.add_argument("--horizon", action="store_true", help=horizon_help)
    sampling_help = "experimental moving display sampling, default native (one ray per pixel)"
    v.add_argument("--sampling", choices=(*SAMPLING, "default", "reference4", "reference16", "reference64", "reference256"), default="native",
                   help="native, temporal reconstruction, default (live water scene) or offline 2×2 / 4×4 / 8×8 / 16×16 spatial reference")
    for mode, help_text in [("perf", "three short Earth flights"),
                            ("regression", "engine CPU checks and paired-capable Earth flights"),
                            ("release", "engine checks, Highlands GPU qualification and long Earth flights")]:
        p = modes.add_parser(mode, help=help_text)
        if mode == "perf":
            p.add_argument("--wide-history", action="store_true", help=history_help)
            p.add_argument("--meadow", action="store_true", help=meadow_help)
            p.add_argument("--unified", action="store_true", help="time the analytic Earth visibility study")
            p.add_argument("--creatures", action="store_true", help="time fixed 240 Hz creature simulations")
            p.add_argument("--hangar", action="store_true", help="measure a 20 second fixed-step orbit during a hangar collapse")
            p.add_argument("--live", action="store_true", help="use wall time, asynchronous support and 120 Hz deadlines with --hangar")
            p.add_argument("--serial-aircraft", action="store_true", help="disable parallel hit collection in the hangar profile")
            p.add_argument("--profile-collapse", action="store_true", help="trace physics stages for the first six seconds of the fixed --hangar orbit")
            p.add_argument("--demolition", action="store_true", help="measure the live 60 Hz native lookout collapse")
            p.add_argument("--wildlife", action="store_true", help="compare native Earth creature CPU cost with identical motion")
            p.add_argument("--cutoffs", nargs="+", type=int, choices=(64, 128, 256, 512, 1024, 2048, 4096, 6000),
                           help="diagnostic traversal range sweep in metres, 6000 is the full control")
            p.add_argument("--workload", choices=("flight", "motion", "terrain", "meadow", "stream", "sonic", "sonic40"),
                           default="flight", help="standard flights, walking and banking, dense "
                           "terrain and cliffs, slow meadow descent, 12-second streaming or 1000 m/s flights at 30 or 40 Hz")
            p.add_argument("--shaders", action="store_true", help=shader_help)
            p.add_argument("--sampling", choices=(*SAMPLING, "default"), default="native",
                           help=sampling_help + ". Use default for embedded desktop settings on both builds.")
            p.add_argument("--horizon", action="store_true", help=horizon_help)
            p.add_argument("--width", type=int, choices=(1280, 1920), default=1280,
                           help="native flight output width (default 1280)")
        p.add_argument("--baseline", type=Path, help="saved game executable for paired flights")
        p.add_argument("--max-p95-increase", type=float, default=10, metavar="PERCENT")
    args = parser.parse_args()
    if getattr(args, "serial_aircraft", False) and not args.profile_collapse:
        parser.error("--serial-aircraft requires --profile-collapse")
    if getattr(args, "profile_collapse", False) and (not args.hangar or args.live):
        parser.error("--profile-collapse requires fixed perf --hangar")
    if getattr(args, "live", False) and not args.hangar:
        parser.error("--live requires perf --hangar")
    construction = getattr(args, "construction", False)
    if construction:
        if any(k.split("=")[0] not in {"--construction", "--film", "--width"} for k in sys.argv[2:] if k.startswith("--")):
            parser.error("--construction accepts only --film and --width")
    elif getattr(args, "demolition", False) or getattr(args, "hangar", False):
        allowed = {"--hangar" if args.hangar else "--demolition", "--width"}
        if args.mode == "perf" and args.hangar:
            allowed.update(("--live", "--profile-collapse", "--serial-aircraft"))
        if args.mode == "visual":
            allowed.update(("--film", "--seed", "--ticks"))
            if args.hangar and args.seed not in (None, 44):
                parser.error("The audited hangar uses seed 44")
            if args.seed is not None and not 0 <= args.seed < 2**32:
                parser.error("Expected an unsigned 32-bit seed")
            if args.ticks is not None and args.ticks < 1:
                parser.error("Expected a positive simulation frame count")
        if any(k.split("=")[0] not in allowed for k in sys.argv[2:] if k.startswith("--")):
            parser.error("Demolition uses desktop defaults. Options are " + ", ".join(sorted(allowed)))
    if args.mode == "quick" and set(args.areas) - set(AREAS):
        parser.error("Unknown area. Choose " + ", ".join(AREAS))
    if args.mode == "quick" and args.shaders and "launcher" not in args.areas:
        parser.error("Use ./eval quick launcher --shaders for the development launcher")
    if args.mode == "visual":
        if args.design is not None and (not args.desktop or args.desktop_package or not args.design.strip()):
            parser.error("Use --desktop --design 'newt' to capture the local designer")
        if args.species is not None and (args.creature != "expedition" or not args.in_game):
            parser.error("Use --species FILE with --creature expedition --in-game [--film]")
        definition = args.species or args.model
        if definition is not None:
            if args.model is not None and (args.creature or args.turntable or args.herd or args.recovery):
                parser.error("Use --model FILE with lab controls or --in-game [--film]")
            if not definition.is_file():
                parser.error("Expected a local creature file")
            try:
                with definition.open("rb") as f:
                    data = f.read(16385)
                if len(data) > 16384 or b"\0" in data:
                    parser.error("Use a UTF-8 creature file up to 16 KiB")
                source = data.decode("utf-8")
                if args.in_game:
                    # Only select the camera here. Rust validates and builds the rig.
                    info = json.loads(source)
                    if not isinstance(info, dict) or not isinstance(info.get("name"), str):
                        parser.error("Expected a creature model with a name")
                    controller = info.get("controller", "walk")
                    if controller not in ("walk", "fly", "swim"):
                        parser.error("Expected a walk, fly or swim controller")
                    if args.species is not None and not isinstance(info.get("wildlife"), dict):
                        parser.error("Expected a creature definition with a wildlife section")
                    args.model = (controller, info["name"], data)
                else:
                    # Keep the same definition for the HTML and live subprocess.
                    os.environ["CREATURE_MODEL_JSON"] = source
            except (OSError, ValueError, RecursionError) as e:
                parser.error(str(e))
            if args.species is None:
                args.creature = "custom"
        if args.creature in ("wildlife", "herd", "hunt", "flock", "school", "nature", "browse", "expedition") and not args.in_game:
            parser.error("Use --in-game for this Earth creature preset")
        if args.in_game and (args.herd or args.recovery or args.stills or args.play or args.turntable):
            parser.error("Use --in-game alone or with --film")
        if args.in_game and (args.creature not in ("conure", "fox", "koi", "pack", "wildlife", "burrow", "beetle", "kingfisher", "trout", "custom",
                                                    "herd", "hunt", "flock", "school", "nature", "browse", "expedition") or
                             (args.seed is not None and args.creature != "expedition")):
            parser.error("Use --model FILE or a supported creature preset with --in-game. Only expedition accepts --seed.")
        if (args.film or args.stills or args.herd or args.recovery or args.play) and not (args.creature or args.demolition or args.hangar or construction):
            parser.error("Creature captures need --creature NAME")
        if args.turntable and any(s.split("=")[0] not in ("--seed", "--turntable")
                                  for s in sys.argv[2:] if s.startswith("-")):
            parser.error("--turntable records the four animal rigs and accepts only --seed")
        if args.creature:
            if args.creature in ("burrow", "climber", "crossing", "collision", "pack", "injury", "shore", "ecosystem") and (args.recovery or args.play or args.herd):
                parser.error("These physics studies accept --seed and either --film or --stills.")
            if args.creature in ("conure", "koi", "kingfisher", "trout") and (args.recovery or args.herd):
                parser.error("This creature supports --seed and one of --play, --film or --stills.")
            if any(s.split("=")[0] not in ("--seed", "--creature", "--model", "--species", "--film", "--stills", "--herd", "--recovery", "--play", "--in-game")
                   for s in sys.argv[2:] if s.startswith("-")):
                parser.error("Use --creature, --seed and one of --film, --stills, --herd, --recovery or --play")
        if (args.creature or args.turntable) and args.seed is not None and not 0 <= args.seed < 2**32:
            parser.error("Expected an unsigned 32-bit seed")
        if args.sampling == "default":
            if not args.water_scene or args.meadow or args.wide_history:
                parser.error("Use --sampling default with an unmodified live --water-scene")
        if args.cached_pair and (len(sys.argv) != 5 or sys.argv[2] != "--cached-pair"):
            parser.error("--cached-pair takes exactly two saved gallery paths and no capture flags")
        if args.water_scene:
            if (args.desktop or args.desktop_package or args.unified or args.metrics_only or args.hits
                    or args.replay or args.horizon or args.far or args.count is not None or args.weather
                    or any(x is not None for x in (args.weather_phase, args.weather_age, args.cloud_coverage, args.overcast))
                    or args.sampling.startswith("reference")):
                parser.error("--water-scene requires a live local camera and game sampling")
            if args.ticks is not None and args.ticks < 1:
                parser.error("Expected a positive simulation frame count")
            if args.seed is not None and not 0 <= args.seed < 2**32:
                parser.error("Expected an unsigned 32-bit seed")
        elif args.ticks is not None and not (args.demolition or args.hangar):
            parser.error("--ticks requires --water-scene")
        if args.metrics_only:
            if args.desktop or args.desktop_package or args.unified:
                parser.error("--metrics-only cannot be used with desktop or unified captures")
            if (not args.replay or args.replay.resolve().name != "frames.jsonl"
                    or not args.replay.resolve().with_name("complete.json").is_file()):
                parser.error("--metrics-only requires --replay with a verified ./eval gallery/frames.jsonl")
        if args.count is not None and args.count <= 0:
            parser.error("Expected a positive view count")
        if args.far is not None and not 6000 <= args.far <= 800000:
            parser.error("Survey range must be between 6000 and 800000 metres")
        if any(x is not None and not 0 <= x <= 1 for x in (args.cloud_coverage, args.overcast)):
            parser.error("Expected cloud coverage and overcast between 0 and 1")
        if args.weather_phase is not None and not 0 <= args.weather_phase <= 1:
            parser.error("Expected a weather phase between 0 and 1")
        if args.weather_age is not None and (args.weather_age < 0 or args.weather_age % 2):
            parser.error("Expected an even, nonnegative weather age in seconds")
        if args.replay:
            if any(x is not None for x in (args.count, args.seed, args.width)):
                parser.error("Replay inherits the count, seed and width")
            if not args.replay.is_file() or not args.replay.with_name("run.json").is_file():
                parser.error("Replay needs a frames.jsonl and its neighbouring run.json")
        if args.sampling != "native":
            if args.hits:
                parser.error("Native hit audits cannot use display reconstruction")
            manifest = json.loads(args.replay.with_name("run.json").read_text()) if args.replay else {}
            if not manifest.get("earth", True) or (args.far or manifest.get("far", 6000)) > 6000:
                parser.error("The selected sampling mode needs the local Earth renderer")
        if args.horizon and args.hits:
            parser.error("Use a separate local native pass for a hit audit")
    if getattr(args, "wildlife", False) and sys.argv[2:] != ["--wildlife"]:
        parser.error("Use ./eval perf --wildlife on its own")
    if getattr(args, "creatures", False) and sys.argv[2:] != ["--creatures"]:
        parser.error("Use ./eval perf --creatures on its own")
    if args.mode == "perf" and args.sampling == "default" and (
            args.shaders or args.horizon or args.meadow or args.wide_history or args.cutoffs):
        parser.error("Desktop defaults require embedded shaders without overrides")
    baseline = getattr(args, "baseline", None)
    if baseline and (not os.access(baseline, os.X_OK) or not baseline.is_file() or baseline.resolve() == BIN.resolve()):
        parser.error("Save the previous executable at a separate path first")
    tolerance = getattr(args, "max_p95_increase", 10)
    if not math.isfinite(tolerance) or tolerance < 0:
        parser.error("Expected a nonnegative finite tolerance")
    cutoffs = getattr(args, "cutoffs", None)
    if cutoffs and (baseline or args.sampling != "native" or args.horizon):
        parser.error("Range diagnostics require native flights without baseline or horizon")
    meadow = getattr(args, "meadow", False)
    if meadow:
        if (baseline or cutoffs or args.sampling not in SAMPLING or args.horizon
                or any(getattr(args, k, None) for k in ("desktop", "desktop_package", "hits"))):
            parser.error("Meadow needs a local flight or visual without spatial reference or hit audit")
        if args.mode == "visual":
            manifest = json.loads(args.replay.with_name("run.json").read_text()) if args.replay else {}
            if (args.far or manifest.get("far", 6000)) != 6000 or not manifest.get("earth", True):
                parser.error("Meadow requires a 6 km Earth survey")
            if manifest.get("destruction") and args.sampling == "native":
                parser.error("The native garden hit audit requires unfiltered vegetation")
        args.shaders = True
    if getattr(args, "sampling", "") in ("stable", "fast", "adaptive", "checker", "flight") and args.horizon:
        parser.error("The new reconstruction modes require a local view")
    wide_history = getattr(args, "wide_history", False)
    if wide_history:
        if (baseline or args.sampling not in ("temporal2", "stable", "fast", "adaptive", "checker", "flight") or args.horizon
                or any(getattr(args, k, None) for k in ("desktop", "desktop_package", "hits"))):
            parser.error("Wide history needs temporal2 or a new local AA mode without baseline")
        args.shaders = True
    acquire()
    for k in list(os.environ):
        if k.startswith("FRONTIER_"):
            del os.environ[k]
    os.environ.update(RUST_TEST_THREADS="1", FRONTIER_PHYSICS_64="1",
                      CARGO_TARGET_DIR=str(Path("target").resolve()))
    if meadow:
        os.environ["FRONTIER_EVAL_MEADOW"] = "1"
    if wide_history:
        os.environ["FRONTIER_EVAL_WIDE_HISTORY"] = "1"
    if args.mode == "quick":
        quick(set(args.areas) or select(changed()), shaders=args.shaders)
        return
    if getattr(args, "wildlife", False):
        run("cargo", "test", "--locked", "--release", "-q", "-p", "frontier-renderer", "--lib",
            "--", "--ignored", "--show-output", "--test-threads=1", "creature_trial::cost::earth_wildlife_cost", earth=True)
        return
    if getattr(args, "creatures", False):
        run("cargo", "build", "--release", "--locked", "-q", "-p", "frontier-creatures",
            "--bin", "creature_lab")
        run("target/release/creature_lab", "perf")
        return
    OUT.mkdir(parents=True, exist_ok=True)
    if construction or getattr(args, "demolition", False) or getattr(args, "hangar", False):
        build()
        demolition_scene(args)
        return
    if args.mode == "visual" and args.in_game:
        build()
        if args.creature == "expedition":
            creature_scene(args.creature, args.film, model=args.model, expedition_seed=args.seed)
        elif args.model is None:
            creature_scene(args.creature, args.film)
        else:
            creature_scene("custom", args.film, args.model)
        return
    if args.mode == "visual" and (args.creature or args.turntable):
        seed = args.seed if args.seed is not None else 68
        if (args.film or args.turntable or args.recovery) and shutil.disk_usage(OUT).free < 512 * 1024**2:
            parser.error("Less than 512 MiB free. Use --creature NAME for a small HTML replay.")
        run("cargo", "build", "--release", "--locked", "-q", "-p", "frontier-creatures",
            "--bin", "creature_lab")
        names = ("fox", "deer", "meerkat", "spider") if args.turntable else (args.creature,)
        for name in names:
            folder = OUT / f"{name}-{seed}"
            folder.mkdir(exist_ok=True)
            run("target/release/creature_lab", folder, str(seed), name, *(["herd"] if args.herd else []))
        if args.turntable:
            run("node", "creatures/record.mjs", OUT, str(seed), "turntable", *names)
            print("Creature turntable", (OUT / f"models-{seed}.mp4").resolve())
            return
        for mode in ("film", "stills", "herd", "recovery", "play"):
            if getattr(args, mode):
                try:
                    run("node", "creatures/record.mjs", folder, args.creature, mode)
                except KeyboardInterrupt:
                    if mode != "play":
                        raise
                    print("\nClosed live creature controls.")
                    return
        print("Creature study", folder.resolve())
        return
    if args.mode == "visual" and args.cached_pair:
        from survey_review import cached_pair
        print("Comparison", cached_pair(*args.cached_pair))
        return
    if getattr(args, "unified", False):
        if sorted(sys.argv[2:]) not in (["--unified"], ["--shaders", "--unified"]):
            parser.error("The fixed unified fixture accepts only --shaders for hardware comparison")
        build(True)
        folder = Path(tempfile.mkdtemp(prefix="unified-" + args.mode + "-", dir=OUT))
        os.environ["FRONTIER_EARTH"] = "1"
        shaders = [Path("renderer/src/unified") / name for name in ("visibility.wgsl", "sweep.wgsl")]
        copies = {p: p.read_bytes() for p in shaders} if args.shaders else {}
        run(BIN, "--unified", args.mode, folder, "gpu" if args.shaders else "cpu")
        for shader, original in copies.items():
            if shader.read_bytes() != original:
                sys.exit("Unified shader changed during evaluation")
            (folder / shader.name).write_bytes(original)
        if args.mode == "visual":
            unified_review(folder)
        return
    if args.mode in ("regression", "release"):
        python_tests()
        run("tools/check_66.sh")
    shaders = getattr(args, "shaders", False) or bool(cutoffs)
    package = getattr(args, "desktop_package", None)
    if package:
        package = package.resolve(strict=True)
    else:
        build(shaders)
    if args.mode == "visual" and (args.desktop or package):
        folder = Path(tempfile.mkdtemp(prefix="desktop-", dir=OUT)).resolve()
        print("Desktop captures", folder)
        desktop_menu(folder, package, args.design)
        if args.design is None:
            run(package or BIN, "--launcher-capture", folder)
        return
    if args.mode == "visual":
        visual(args)
        return
    if cutoffs:
        range_sweep(args)
        return
    if args.mode == "release":
        run("tools/verify_highlands.sh", "--built")
    perf({"perf": "quick", "regression": "short", "release": "long"}[args.mode],
         baseline, tolerance, getattr(args, "width", 1280), shaders, getattr(args, "sampling", "native"),
         getattr(args, "workload", "flight"), getattr(args, "horizon", False))


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as exc:
        sys.exit(exc.returncode)
