"""The referee's comparison of converted code with the original Intel code (levels L1 and L2)."""

import importlib.util
import os
import sys

PACKAGES = {"unicorn": "2.1.4", "capstone": "5.0.9", "pefile": "2024.8.26"}


def ensure_tools() -> None:
    """Start again under uv with the fixed tool versions from its cache, offline, if they are missing."""
    if all(importlib.util.find_spec(p) for p in PACKAGES):
        return
    if os.environ.get("REFEREE_TOOLS"):
        sys.exit("Unicorn, Capstone and pefile are not in uv's cache")
    os.environ["REFEREE_TOOLS"] = "1"
    os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
    uv = ["uv", "run", "--offline", "--no-project", "--quiet"]
    for name, version in PACKAGES.items():
        uv += ["--with", f"{name}=={version}"]
    os.execvp("uv", [*uv, "python", *sys.argv])
