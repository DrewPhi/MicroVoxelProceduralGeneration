"""Fast architecture checks for ./eval quick tools. No Rust build or device needed."""
from pathlib import Path
import re
import unittest

from evaluate import check_sampling, select


ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "renderer/src"


def code(path):
    # Ignore explanatory comments. These are guardrails for direct imports.
    # The Rust compiler and the behavioral fixtures check the actual APIs.
    return re.sub(r"//[^\n]*", "", path.read_text())


class ModuleBoundaries(unittest.TestCase):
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
                self.assertNotRegex(code(path), r"\b(?:Gpu|Viewer|wgpu|winit|egui|naadf|native_lattice|settings_ui|woodland_volume|studio::)\b")
                self.assertNotRegex(code(path), r"\bcrate::(?:app|gpu|earth|highlands)\b")

    def test_earth_implementation_cannot_reach_back_into_the_session(self):
        for name in ("highlands", "highlands_sampling", "highlands_report", "highlands_shadow",
                     "long_range", "horizon", "earth"):
            with self.subTest(module=name):
                source = code(SRC / f"{name}.rs")
                self.assertNotRegex(source, r"\b(?:Viewer|Gpu|winit|egui|voxel_waves|play_water)\b")
                self.assertNotRegex(source, r"&\s*mut\s+(?:frontier_world::)?World\b")
                self.assertNotRegex(source, r"\bcrate::(?:simulation|app)\b")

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
