#!/usr/bin/env python3
"""usage: recordings.py FOLDER [LIST]. Exit 0: the recordings of the original game in FOLDER are the ones in LIST.

FOLDER is build/step0-reference; LIST is checks/original-recordings.sha256. The referee's own programs are sealed, but what
they compare our game with lies outside git, in a folder that every copy of the project shares, and cannot be recorded
again. A line whose name ends in "/" stands for a whole folder: the sum of its files' sums, each as `shasum` prints it.
The sums come from the second copy of 27 December 2026 (its SHA256SUMS; work/reports or the leader's page says where).
"""

import hashlib
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


def digest(file: Path) -> str:
    if not file.is_file():
        return "missing"
    with file.open("rb") as data:
        return hashlib.file_digest(data, "sha256").hexdigest()


def folder(root: Path, name: str, pool: ThreadPoolExecutor) -> str:
    names = sorted(str(f.relative_to(root)) for f in (root / name).rglob("*") if f.is_file() and f.name != ".DS_Store")
    sums = pool.map(lambda one: digest(root / one), names)
    return hashlib.sha256("".join(f"{s}  {n}\n" for s, n in zip(sums, names, strict=True)).encode()).hexdigest()


def main() -> int:
    root = Path(sys.argv[1])
    listed = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(__file__).with_name("original-recordings.sha256")
    lines = [line.split("  ", 1) for line in listed.read_text().splitlines() if line and line[0] != "#"]
    with ThreadPoolExecutor(8) as pool:
        single = [(want, name) for want, name in lines if not name.endswith("/")]
        found = list(pool.map(lambda one: digest(root / one[1]), single))
        bad = [f"{name}: {was}" for (want, name), was in zip(single, found, strict=True) if was != want]
        for want, name in lines:
            if name.endswith("/") and folder(root, name, pool) != want:
                bad.append(f"{name}: another content")
    if bad or not lines:
        print(f"{len(bad)} of {len(lines)} recordings are not the original ones:", *bad[:10], sep="\n  ")
        return 1
    print(f"{len(lines)} recordings of the original game, all as they were made")
    return 0


if __name__ == "__main__":
    sys.exit(main())
