"""What the tests of checks/guards.py share."""

import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parents[2]
COMMON = HERE / "checks/lib/common.zsh"


def zsh(text: str, *args: object) -> subprocess.CompletedProcess[str]:
    """`text` as a check of ours runs: with set -eu, pipefail and the shared functions."""
    head = f"set -eu -o pipefail; source {COMMON}\n"
    return subprocess.run(["zsh", "-c", head + text, "test", *map(str, args)], capture_output=True, text=True, check=False)


class Temporary(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def file(self, name: str, text: str) -> Path:
        path = self.dir / name
        path.write_text(text)
        return path
