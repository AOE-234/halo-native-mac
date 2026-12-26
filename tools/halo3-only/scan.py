#!/usr/bin/env python3
"""Looks for Halo 3 offsets, map names and shader names outside the folders that may hold them (docs/plan.md, 6).

usage: scan.py ROOT | --self-test
Reads every file of the Git folder ROOT that is tracked, or new and not ignored.
Exit 0: none found. Exit 3: found, each printed as path:line. Anything else: the scan itself failed.
"""

import re
import subprocess
import sys
import tempfile
from collections.abc import Iterator
from pathlib import Path


def listed(text: str) -> list[str]:
    return text.split()


# Each game's own crate and pipeline tool may hold that game's offsets and names. Everything else is shared and scanned.
GAMES = (
    *(f"crates/hn-{game}/" for game in ("h3", "h1", "h2", "odst", "reach", "h4", "groundhog")),
    *(f"offline/hn-{tool}pipelines/" for tool in ("", "h1-", "h2-", "h4-gh-", "odst-reach-")),
)
ALLOWED = (*GAMES, "referee/", "tools/", "docs/", "work/")

# Places in halo3.dll that this project has used: docs/plan.md 3, referee/host/src/{reference,coop}.rs, work/reports.
OFFSETS = {
    int(x, 16)
    for x in listed("""
    b2750 b0edc ef0a9 ef120 12f247 b31fc 1095f0 9d22c 6fab80 b1778 6fab98 6faba0 a39f9c
    1065f4 11b184 2d946a 2d96ef 60bc10 62154c 11df8 21b5ca8 21b5d10 1e434a8 8ddf18 a65a5c 20b9768 2d6731c
    7d8938 7d8678 7d8b08 7d85d8 7d8768 7d6b98 4768000
    """)
}
# The same places as addresses: where the file wants to be, and where we put it.
BASES = (0, 0x1_8000_0000, 0x5A00_0000_0000)

# Names nobody uses for anything else.
MAPS = listed("""
    005_intro 010_jungle 020_base 030_outskirts 040_voi 050_floodvoi 070_waste 100_citadel 110_hc 120_halo 130_epilogue
    bunkerworld chillout cyberdyne ghosttown midship riverworld s3d_edge s3d_turf s3d_waterfall sidewinder snowbound
    spacecamp zanzibar
""")
# Ordinary words too, so these count only as a whole text in quotes or as a file name.
WORDS = listed("""
    armory chill construct deadlock descent docks fortress guardian isolation lockout salvation sandbox shrine warehouse
""") + ["last resort", "high ground", "the pit", "valhalla", "epitaph", "narrows", "sierra 117", "tsavo highway"]

words = "|".join(WORDS)
PATTERNS = [
    ("offset", re.compile(r"halo3(\.dll)?[`'\"]?\s*\+\s*[`'\"]?(0x)?[0-9a-f]{3,}", re.IGNORECASE)),
    ("map name", re.compile(rf"(?<![a-z0-9])({'|'.join(MAPS)})(?![a-z0-9])", re.IGNORECASE)),
    # Not `isolation.map(...)`, which is Rust.
    ("map name", re.compile(rf"([\"'])({words})\1|(?<![a-z0-9])({words})\.map\b(?!\s*[(:])", re.IGNORECASE)),
    ("shader name", re.compile(r"ShaderId\s*\(\s*\[\s*0x[0-9a-f]+\s*,", re.IGNORECASE)),
    ("file checksum", re.compile(r"(?<![0-9a-z])b209d845", re.IGNORECASE)),
]
NUMBER = re.compile(r"(?<![0-9a-z_])(0x)?([0-9a-f][0-9a-f_]{4,}?)(_?[ui](?:8|16|32|64|128|size)|u?l{0,2})(?![0-9a-z_])", re.IGNORECASE)


def number_kind(match: re.Match[str]) -> str | None:
    digits = match[2].replace("_", "")
    if len(digits) == 32:
        return "shader name"
    values = {int(digits, 16)}
    if not match[1] and digits.isdecimal():
        values.add(int(digits))
    return "offset" if any(v - base in OFFSETS for v in values for base in BASES) else None


def findings(text: str) -> Iterator[tuple[int, str, str]]:
    """Line, kind and the words found."""
    hits = [(m, kind) for kind, pattern in PATTERNS for m in pattern.finditer(text)]
    hits += [(m, kind) for m in NUMBER.finditer(text) if (kind := number_kind(m))]
    for m, kind in sorted(hits, key=lambda hit: hit[0].start()):
        yield text.count("\n", 0, m.start()) + 1, kind, " ".join(m[0].split())


def scan(root: Path) -> tuple[int, list[str]]:
    """Number of files read, and what was found."""
    names = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        check=True,
        capture_output=True,
    ).stdout.decode()
    found, count = [], 0
    for name in sorted(set(names.split("\0")) - {""}):
        path = root / name
        # A folder is a separate Git repository, a missing file was deleted but not committed yet.
        if name.startswith(ALLOWED) or not path.is_file():
            continue
        count += 1
        found += [f"{name}: {kind} in the file's name: {what}" for _, kind, what in findings(name)]
        text = path.read_bytes().decode("utf-8", "replace")
        found += [f"{name}:{line}: {kind}: {what}" for line, kind, what in findings(text)]
    return count, found


def self_test() -> None:
    """Plants each kind in a small folder of its own and expects it to be found, but not where it is allowed."""
    planted = [
        "const X: u32 = 0xb2750;",
        "const X: u64 = 0x5A00_000B_2750_u64;",
        "case 0x1800B2750ULL:",
        "hook at b2750",
        "let rva = 730960; // decimal",
        "halo3.dll+0x1234",
        "`halo3+a39f9c`",
        'open("guardian")',
        "maps/isolation.map",
        "fn load_zanzibar() {}",
        '"010_jungle"',
        'vs: "0123456789abcdef00ff10203040506f"',
        "ShaderId([0x01, 0x02])",
        "sha256 b209d845",
    ]
    clean = [
        "a deadlock in the sandbox",
        "isolation.map(|x| x)",
        "0x5A00_0000_0000..0x5B00_0000_0000",
        'checksum = "8cccbe505377e09edd634cc071be482879f2a2c6e8503a71693da34dba924308"',
        "Title::Halo3, halo3.dll",
        "ShaderId([n; 16])",
    ]
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        subprocess.run(["git", "init", "-q", folder], check=True)

        def put(name: str, text: str) -> Path:
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text + "\n")
            return path

        for text in planted:
            for name in ALLOWED:
                put(name + "allowed.rs", text)
            path = put("crates/hn-other/src/lib.rs", "//\n" + text)
            count, found = scan(root)
            if count != 1 or not found or not all(f.startswith("crates/hn-other/src/lib.rs:2: ") for f in found):
                sys.exit(f"self-test: planted {text!r}, got {count} files, {found}")
            path.unlink()
        put("crates/hn-other/src/lib.rs", "\n".join(clean))
        if (result := scan(root)) != (1, []):
            sys.exit(f"self-test: nothing planted, got {result}")
        path = put("assets/snowbound.map", "")
        if not scan(root)[1]:
            sys.exit(f"self-test: did not see the name of {path}")
    print(f"self-test: {len(planted) + 1} of {len(planted) + 1} planted violations found, {len(clean)} harmless lines passed")


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    if sys.argv[1] == "--self-test":
        self_test()
        return 0
    count, found = scan(Path(sys.argv[1]))
    print("\n".join(found + [f"{count} files read, {len(found)} found"]))
    if not count:
        return 2
    return 3 if found else 0


if __name__ == "__main__":
    sys.exit(main())
