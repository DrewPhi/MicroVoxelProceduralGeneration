"""Fast architecture checks for ./eval quick tools. No Rust build or device needed."""
from pathlib import Path
import re
import unittest

from evaluate import check_sampling, select


ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "renderer/src"


def rust_source(text):
    """Skip comments and string literals, keeping explicit Rust child paths."""
    children = []

    def strip(match):
        if match["child"]:
            children.append(match["child"])
        return " "

    source = re.sub(
        r'//[^\n]*|/\*.*?\*/|r(?P<hashes>#+)".*?"(?P=hashes)|"(?:\\.|[^"\\])*"'
        r'|(?:#\[\s*path\s*=|include!\s*\()\s*"(?P<child>[^"\n]+\.rs)"',
        strip, text, flags=re.S,
    )
    return source, children


def local_modules(source):
    """First path segments only. A nested item or an alias can share a module name."""
    names = set()
    for path in re.finditer(r"\b(?:crate|super)(?:\s*::\s*super)*\s*::\s*(\w+|\{)", source):
        if path[1] != "{":
            names.add(path[1])
            continue
        depth, first = 1, True
        group = source[path.end():source.find(";", path.end())]
        for token in re.findall(r"\w+|[{},*]", group):
            if token == "{":
                depth += 1
            elif token == "}":
                depth -= 1
                if not depth:
                    break
            elif depth == 1:
                if first:
                    names.add(token)
                first = token == ","
    return names


def earth_sources():
    # The current pass uses both #[path] modules and nested include! files.
    pending = [SRC / "earth.rs", *(SRC / "earth").rglob("*.rs")]
    seen = set()
    while pending:
        path = pending.pop().resolve()
        if path in seen:
            continue
        seen.add(path)
        name = path.relative_to(SRC)
        source, children = rust_source(path.read_text())
        pending.extend(path.parent / child for child in children)
        yield name, source


class ModuleBoundaries(unittest.TestCase):
    def test_grouped_imports_distinguish_modules_from_aliases_and_nested_items(self):
        source, children = rust_source('''
            use crate::{physics::{self, app}, camera as gpu,
                        simulation::{Input, Session as Game}};
            use super::super::{earth, native_eye::NativeEye};
            use crate::scene_view::Consumer;
            use frontier_world::{highlands, World};
            /* use crate::gpu; */ let _ = "crate::app"; // crate::highlands
            #[path = "child.rs"] mod child;
            include!("nested/grid.rs");
        ''')
        self.assertEqual(local_modules(source), {
            "physics", "camera", "simulation", "earth", "native_eye", "scene_view",
        })
        self.assertEqual(children, ["child.rs", "nested/grid.rs"])

    def test_cpu_crates_do_not_depend_on_desktop_modules(self):
        # Works on Python 3.10, including manifests with a renamed dependency.
        allowed = {
            "world": set(),
            "physics": set(),
            "habitat": {"world"},
            "creatures": {"physics", "world"},
            "runtime": {"physics", "world"},
        }
        for name, dependencies in allowed.items():
            with self.subTest(crate=name):
                manifest = (ROOT / name / "Cargo.toml").read_text()
                manifest = re.sub(r"(?m)#.*$", "", manifest)
                paths = set(re.findall(r'\bpath\s*=\s*["\']\.\./([\w-]+)', manifest))
                packages = set(re.findall(r'\bfrontier-([\w-]+)\b', manifest)) - {name}
                self.assertFalse((paths | packages) - dependencies)
                self.assertNotRegex(manifest, r"\b(?:wgpu|winit|egui)\b")

    def test_simulation_and_edit_contracts_have_no_device_or_window_imports(self):
        protected = list((SRC / "simulation").rglob("*.rs"))
        self.assertTrue(protected)
        protected += [SRC / f"{name}.rs" for name in (
            "camera", "native_eye", "water_view", "scene_view", "project_host", "player_edit", "impact_support",
        )]
        for path in protected:
            with self.subTest(file=path.name):
                source, _ = rust_source(path.read_text())
                self.assertNotRegex(source, r"\b(?:Gpu|Viewer|wgpu|winit|egui|naadf|native_lattice|settings_ui|woodland_volume|studio::)\b")
                self.assertFalse(local_modules(source) & {"app", "gpu", "earth", "highlands", "studio"})

    def test_earth_implementation_cannot_reach_back_into_the_session(self):
        for name, source in earth_sources():
            with self.subTest(module=name):
                self.assertNotRegex(source, r"\b(?:Viewer|Gpu|winit|egui|voxel_waves|play_water)\b")
                self.assertNotRegex(source, r"&\s*mut\s+(?:frontier_world::)?World\b")
                self.assertFalse(local_modules(source) & {"simulation", "app"})

    def test_dependency_changes_select_the_relevant_quick_checks(self):
        for name, areas in {
            "physics/src/liquid/wakes.rs": {"physics", "water"},
            "physics/src/contact.rs": {"physics", "destruction"},
            "world/src/fluid/integer.rs": {"earth", "water"},
            "renderer/src/simulation/actors.rs": {"renderer", "tools", "destruction", "creature-game"},
            "renderer/src/simulation/water.rs": {"renderer", "tools", "water"},
            "renderer/src/earth.rs": {"renderer", "tools"},
            "renderer/src/app/scene.rs": {"tools", "renderer", "aircraft", "destruction", "water", "creature-game"},
        }.items():
            with self.subTest(path=name):
                self.assertLessEqual(areas, select({name}))

    def test_default_pair_requires_matching_embedded_reconstruction(self):
        valid = dict(integrated_meadow=True, display_sampling="adaptive", worktree_shader=False,
                     reconstruction={"interleaved_frames": 40})
        check_sampling({"native_volume": valid}, "default")
        for override in (dict(display_sampling="native"), dict(worktree_shader=True),
                         dict(integrated_meadow=False), dict(reconstruction={})):
            with self.subTest(override=override), self.assertRaises(ValueError):
                check_sampling({"native_volume": valid | override}, "default")

    def test_desktop_sonic_requires_full_history_resets(self):
        seeds = dict(full_frame_seeds=120, full_resolution_frames=0, interleaved_frames=0)
        native = dict(integrated_meadow=True, display_sampling="adaptive", worktree_shader=False,
                      encoded_frames=120, reconstruction=seeds)
        check_sampling({"native_volume": native}, "default", desktop_reset_frames=120)
        for override in (dict(encoded_frames=119), dict(display_sampling="native"),
                         dict(reconstruction=seeds | {"full_frame_seeds": 119}),
                         dict(reconstruction=seeds | {"interleaved_frames": 1})):
            with self.subTest(override=override), self.assertRaises(ValueError):
                check_sampling({"native_volume": native | override}, "default", desktop_reset_frames=120)
        with self.assertRaises(ValueError):
            check_sampling({"native_volume": native}, "default")
