"""Small offline checks for the instructions seen by agents and contributors."""
from pathlib import Path
import re
import unittest

from evaluate import select


ENGINE = Path(__file__).resolve().parents[1]
REPO = ENGINE.parent


def live_guides():
    yield from (REPO / name for name in ("AGENTS.md", "README.md", "guide_for_devs.md"))
    for directory in ("", "docs", "creatures"):
        yield from (ENGINE / directory).glob("*.md")
    yield ENGINE / "world/README.md"
    yield ENGINE / "reference/README.md"


class GuideChecks(unittest.TestCase):
    def test_branch_entry_points(self):
        self.assertIn("(frontier/AGENTS.md)", (REPO / "AGENTS.md").read_text())
        instructions = (ENGINE / "AGENTS.md").read_text()
        for doc in ("MICROVOXEL_PRINCIPLES.md", "EVALUATION.md", "docs/MODULES.md", "DOCUMENTATION.md"):
            self.assertIn(f"({doc})", instructions)
        for doc in ("AGENTS.md", "EVALUATION.md", "docs/MODULES.md", "DOCUMENTATION.md"):
            self.assertIn("tools", select({doc}))

    def test_local_links_and_play_scripts_exist(self):
        for path in live_guides():
            text = path.read_text()
            for target in re.findall(r"\]\(([^:#()\s]+)(?=[)#\s])", text):
                with self.subTest(guide=path.name, target=target):
                    self.assertTrue((path.parent / target.partition("?")[0]).exists())
            for script in re.findall(r"\./tools/[\w-]+\.sh\b", text):
                with self.subTest(guide=path.name, script=script):
                    self.assertTrue((ENGINE / script).is_file())

    def test_current_guides_use_eval(self):
        # Historical commands may remain in docs/history for provenance.
        retired = r"\bcargo\s+(?:test|bench|build|run)\b|(?:python3?\s+)?\btools/(?:verify_|bench\w*|primary_visual_check\.py|flyover\.py|survey_review\.py)"
        for path in live_guides():
            with self.subTest(guide=path.name):
                match = re.search(retired, path.read_text())
                self.assertIsNone(match)
