#!/usr/bin/env python3
"""usage: archives.py [--finds HN_BUILD] LISTS ARCHIVE [PACKED]. Exit 0: every pipeline in LISTS is in the ARCHIVE folder, and the app's
folder PACKED has that archive, nothing less and nothing more. `ARCHIVES.zsh` runs it.

A game with more pipelines than the app takes out before a match needs the lists of what its maps draw with (the folder
`drawn`). Without them every piece would be looked up in the middle of a drawing on the first visit to a map.

LISTS has the lists as they are made now: pipelines.json, or one draw.json in each folder (Halo CE and Halo 2). Every piece
of an archive has the list beside it that it was built from, and that is what counts here. With the program HN_BUILD the
packages themselves are asked, with the app's own look-up (`hn-build finds`): the lists spell out every mixture of blending
and masks, and an archive has one of each kind that the look-up tells apart (offline/shorten.zsh). A pipeline with another
depth buffer is no answer here, although the app would take it. Halo CE and Halo 2 have a folder `played` in theirs. Only that goes into the app (bundle.zsh), so only that is looked at.
"""

import hashlib
import importlib.util
import json
import re
import subprocess
import sys
from collections.abc import Iterator
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("more_shards", HERE / "offline/hn-h4-gh-pipelines/more_shards.py")
assert spec and spec.loader
more_shards = importlib.util.module_from_spec(spec)
spec.loader.exec_module(more_shards)


def pipelines(file: Path) -> Iterator[dict[str, Any]]:
    for one in json.loads(file.read_text())["pipelines"]:
        yield one.get("desc", one)


def key(pipeline: dict[str, Any]) -> bytes:
    """Two entries are one pipeline when they differ only in what the app's look-up leaves out."""
    return hashlib.sha256(more_shards.key(pipeline).encode()).digest()


class Wrong(Exception):
    pass


def most_ahead() -> int:
    """How many the app takes out before a match, from its own code."""
    code = (HERE / "crates/hn-metal/src/archive.rs").read_text()
    found = re.findall(r"^pub const MOST_AHEAD: usize = ([\d_]+);", code, re.MULTILINE)
    if len(found) != 1:
        raise Wrong("archive.rs no longer says how many pipelines are taken out before a match")
    return int(found[0])


def drawn(folder: Path) -> set[str]:
    return {f.name for f in folder.glob("drawn/map-*.txt")}


def home(archive: Path) -> Path:
    played = archive / "played"
    return played if (played / "manifest.json").is_file() else archive


def pieces(folder: Path) -> dict[str, dict[str, Any]]:
    """What the manifest says of each piece, by its folder. They have to be the ones that lie beside it, each whole."""
    beside = {str(f.parent.relative_to(folder)) for f in folder.rglob("*.package")}
    file = folder / "manifest.json"
    if not file.is_file():
        if len(beside) != 1:
            raise Wrong(f"{folder}: {len(beside)} pieces and no manifest")
        return {name: {} for name in beside}
    manifest = json.loads(file.read_text())
    found = {one.get("dir") or one["directory"]: one for one in manifest["shards"]}
    # Halo 3 and Reach keep the whole list in one package beside its pieces.
    if beside - {"."} != set(found) or len(found) != len(manifest["shards"]):
        other = ", ".join(sorted((beside - {"."}) ^ set(found))[:5])
        raise Wrong(f"{file}: not the pieces that lie beside it: {other or 'one is there twice'}")
    if manifest["pipelines"] != sum(one["pipelines"] for one in found.values()):
        raise Wrong(f"{file}: {manifest['pipelines']} pipelines, and its pieces have another number")
    return found


def sums(piece: dict[str, Any]) -> tuple[Any, ...]:
    """What names a piece: its number of pipelines, its archive and its stamp. The package's sum is another in the app."""
    kept = piece.get("sha256")
    if isinstance(kept, dict):
        kept = sorted((k, v) for k, v in kept.items() if k.startswith("archive/"))
    return piece.get("pipelines"), kept, piece.get("stamp_sha256")


def same(archive: Path, packed: Path) -> None:
    """The app has the pieces of the archive, and its own manifest says the same of them."""
    ours, theirs = home(archive), home(packed)
    if ours.relative_to(archive) != theirs.relative_to(packed):
        raise Wrong(f"{packed.name}: the app has another folder of the archive")
    want, have = pieces(ours), pieces(theirs)
    if want.keys() != have.keys():
        raise Wrong(f"{packed.name}: {len(have)} pieces in the app, {len(want)} in the archive")
    for name in want:
        if sums(want[name]) != sums(have[name]):
            raise Wrong(f"{packed.name}: the manifest in the app says something else of {name}")
        # An archive's file is named after its own checksum. A package has its body's sum at byte 8.
        one, two = ({f.name: f.stat().st_size for f in (at / name / "archive").iterdir()} for at in (ours, theirs))
        if not one or one != two:
            raise Wrong(f"{packed.name}: {name} is {'another' if one else 'an empty'} archive in the app")
        heads = [f.open("rb").read(40) for at in (ours, theirs) for f in (at / name).glob("*.package")]
        if len(heads) != 2 or heads[0] != heads[1]:
            raise Wrong(f"{packed.name}: {name} has another package in the app")
    if drawn(archive) != drawn(packed):
        raise Wrong(f"{packed.name}: the app has other lists of what the maps draw with")
    index(packed, theirs, have)
    more = {f for f in packed.rglob("*.mtl4archive")} - {f for n in have for f in (theirs / n / "archive").iterdir()}
    if more:
        raise Wrong(f"{packed.name}: {len(more)} archives in the app that no manifest names")


def index(packed: Path, theirs: Path, have: dict[str, dict[str, Any]]) -> None:
    """The table of where each pipeline is was made from these packages. Without it the app makes one before each match."""
    file = packed / "pipelines.index"
    raw = file.read_bytes() if file.is_file() else b""
    if raw[:8] != b"HNINDEX1" or hashlib.sha256(raw[40:]).digest() != raw[8:40]:
        raise Wrong(f"{packed.name}: no whole table of pipelines (pipelines.index) in the app")
    parts = int.from_bytes(raw[48:52], "little")
    sums = [raw[68 + n * 40 : 100 + n * 40] for n in range(parts)]
    heads = [f.open("rb").read(40)[8:] for n in have for f in (theirs / n).glob("*.package")]
    if sums != heads:
        raise Wrong(f"{packed.name}: the table of pipelines in the app belongs to other packages")
    different, listed = (int.from_bytes(raw[at : at + 4], "little") for at in (56, 60))
    if listed != different:
        raise Wrong(f"{packed.name}: {listed - different} pipelines in the app that no draw can be given: offline/shorten.zsh")


def main() -> int:
    words = sys.argv[1:]
    tool = words[1] if words[0] == "--finds" else None
    lists, archive, *apps = map(Path, words[2:] if tool else words)
    try:
        code = compare(lists, archive, tool)
        for packed in apps:
            same(archive, packed)
            print(f"{archive.name}: the app has it, and nothing else")
    except Wrong as why:
        print(why)
        return 1
    return code


def compare(lists: Path, archive: Path, tool: str | None) -> int:
    asked = [*sorted(lists.rglob("draw.json"))] or [lists / "pipelines.json"]
    # The list of all beside the pieces says what was asked for, not what was built.
    have: set[bytes] = set()
    apart = 0
    for name, piece in pieces(home(archive)).items():
        built = [key(p) for p in pipelines(home(archive) / name / "pipelines.json")]
        if piece.get("pipelines", len(built)) != len(built):
            raise Wrong(f"{archive.name}: {name} has {len(built)} pipelines, its manifest says {piece['pipelines']}")
        have.update(built)
        apart += len(set(built))
    total, lost = 0, []
    for file in asked:
        for one in pipelines(file):
            total += 1
            if key(one) not in have:
                lost.append(f"{one.get('rules') or file.parent.name}: vs {one.get('vs')}, ps {one.get('ps')}")
    if not total or not have:
        print(f"{archive.name}: an empty list")
        return 1
    if tool:
        found = subprocess.run([tool, "finds", archive, *asked], capture_output=True, text=True, check=False)
        print(f"{found.stdout}{found.stderr}".rstrip())
        lost = lost if found.returncode else []
        if found.returncode and not lost:
            raise Wrong(f"{archive.name}: its packages have not what the lists beside them say")
    else:
        print(f"{home(archive)}: {total} listed, {len(lost)} of them not among the {len(have)} in the archive")
    for line in lost[:5]:
        print(f"  missing: {line}")
    if apart > (most := most_ahead()) and not drawn(archive):
        print(f"{archive.name}: {apart} pipelines, {most} are taken out before a match, and no list says which a map needs")
        return 1
    return bool(lost)


if __name__ == "__main__":
    sys.exit(main())
