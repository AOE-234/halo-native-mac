# /// script
# dependencies = ["pefile", "capstone", "numpy"]
# ///
"""Does Halo 2 draw with the hull and domain shaders in its cache? (read-only)

Usage: uv run tools/games-prep/halo2_tessellation.py "GAME LIBRARY" OUT.json LISTING.txt

1. Shader kinds per family in the shaders_2_cache of Halo 1 and Halo 2.
2. Every call in halo2.dll that sets a hull or domain shader on the engine's own
   Direct3D context, and a listing of the functions report 22 cites.
3. Every Halo 2 pack, unpacked and searched for the material property that turns
   tessellation on. A property read by the same function is the control.
4. Particle effects with lighting on (the only users left), followed back through
   the shipped object classes and effect_name_mapping.ps to the missions.
"""

import collections
import itertools
import json
import os
import re
import struct
import sys
import zlib
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / d) for d in ("step0-shaders", "step0-open-questions")]
from count_packed_shaders import scan
from d3dcompile_audit import Engine

PROPERTY, CONTROL = b"tessellation_parameters", b"lod_root_intl"
CITED = {
    0x106420: "set domain shader",
    0x106470: "set hull shader",
    0xF4890: "bind a whole program",
    0x107C20: "draw: topology 3-point patches when both are bound",
    0x1405A0: "glt: which stages",
    0x193A20: "zfill: which stages",
    0x15DAF0: "particles: which stages",
    0x1210F0: "read tessellation_parameters from a material",
    0x13F2F0: "glt: key bits",
    0x193220: "zfill: key bits",
    0x15D270: "particles: key bits",
    0x4715D0: "particles: build the lit variant",
    0x4719B0: "particles: pick the variant at draw",
    0x10C250: "feature level to renderer +0x114",
}
Chunk = tuple[str, list[tuple[int, int]], bool]


def packs(path: Path) -> list[Chunk]:
    """A pack is: block count, one word, 64-bit offsets, then 32 KiB blocks."""
    with path.open("rb") as f:
        count = struct.unpack("<I", f.read(4))[0]
        f.read(4)
        starts = [*struct.unpack(f"<{count}Q", f.read(8 * count)), path.stat().st_size]
        f.seek(starts[0])
        raw = f.read(1) != b"\x78"
    blocks = list(itertools.pairwise(starts))
    # one extra block each time, so a word across a boundary is not lost
    return [(str(path), blocks[i : i + 1025], raw) for i in range(0, len(blocks), 1024)]


def unpack(chunk: Chunk) -> list[bytes]:
    path, blocks, raw = chunk
    with open(path, "rb") as f:
        f.seek(blocks[0][0])
        data = f.read(blocks[-1][1] - blocks[0][0])
    zero = blocks[0][0]
    cut = [data[a - zero : b - zero] for a, b in blocks]
    return cut if raw else [zlib.decompress(c) for c in cut]


def search(chunk: Chunk) -> tuple[str, int, int, int, set[str]]:
    got = unpack(chunk)
    more = got.pop() if len(got) == 1025 else b""
    size = sum(map(len, got))
    data = b"".join(got)
    text = data + more[:96]
    hits = [data.count(w) + (data[1 - len(w) :] + more[: len(w) - 1]).count(w) for w in (PROPERTY, CONTROL)]
    parts = {m.decode().lower() for m in re.findall(rb"part_[\w-]{3,90}", text)}
    return Path(chunk[0]).name, size, hits[0], hits[1], parts


def cache_files(path: Path) -> dict[str, str]:
    """cache.pck: names, then offsets and sizes, checked against cache.csv."""
    data = b"".join(b for c in packs(path) for b in unpack((c[0], c[1][:1024], c[2])))
    at, base = 295, 217
    names = []
    while (n := struct.unpack_from("<I", data, at)[0]) and n < 400 and data[at + 4 : at + 5] == b"<":
        names.append(data[at + 4 : at + 4 + n].decode("latin1"))
        at += 4 + n
    offsets = struct.unpack_from(f"<{len(names)}Q", data, at + 1)
    sizes = struct.unpack_from(f"<{len(names)}I", data, at + 2 + 8 * len(names))
    # member files start with "- "; the other two lines name the containers
    lines = path.with_suffix(".csv").read_text("latin1").splitlines()
    want = {k[2:]: int(v) for k, v in (x.rsplit(",", 1) for x in lines) if k.startswith("- ")}
    wrong = [n for n, s in zip(names, sizes, strict=True) if want.get(n) != s]
    if wrong or len(names) != len(want):
        sys.exit(f"cache.pck: {len(names)} names, {len(want)} in the list, {len(wrong)} sizes differ")
    return {
        n: data[base + o : base + o + s].decode("latin1")
        for n, o, s in zip(names, offsets, sizes, strict=True)
    }


def lit_effects(files: dict[str, str]) -> dict:
    """Particle effects with lighting on, and what leads to them."""
    named = {n.split(":", 1)[-1].lower(): t.lower() for n, t in files.items()}
    lit = {
        n[:-4]
        for n, t in named.items()
        if n.endswith(".sfx") and re.search(r'isenablelighting\s*=\s*(true|"per)', t)
    }
    classes = {n[:-4]: set(re.findall(r"[\w-]{4,}", t)) for n, t in named.items() if n.endswith(".cls")}

    def reach(name: str) -> set[str]:
        seen, todo = set(), [name]
        while todo:
            x = todo.pop()
            if x not in seen:
                seen.add(x)
                todo += [y for y in classes.get(x, ()) if y in classes or y in lit]
        return seen & lit

    missions: dict[str, set[str]] = collections.defaultdict(set)
    now: set[str] = set()
    # entries look like: name = "original effect", //,mission,mission   or a [ list ] of those
    for line in named["effect_name_mapping.ps"].splitlines():
        if line.lstrip().startswith("//"):
            continue
        if m := re.match(r'\s*([\w-]+)\s*=\s*["\[]', line):
            now = reach(m[1])
        if '"' in line:
            for effect in now:
                missions[effect] |= set(re.findall(r"\b(\d\d[ab]?_\w+)", line.partition("//")[2]))
    objects = set().union(*(reach(c) for c in classes if not c.startswith("sfx_")))
    return {
        "effects": sum(n.endswith(".sfx") for n in named),
        "lit": sorted(lit),
        "lit_reached_from_effect_name_mapping": {k: sorted(v) for k, v in sorted(missions.items())},
        "lit_reached_from_object_classes": sorted(objects),
    }


def code(path: str, listing: Path) -> dict:
    e = Engine(path)
    calls: dict[str, list[str]] = {"hull +0x1e0": [], "domain +0x200": []}
    other = 0
    for a, b, _ in e.funcs:
        last = ""
        for ad, _, mn, op in e.md.disasm_lite(e.img[a:b], a):
            if mn == "mov" and op.startswith("rcx, "):
                last = op
            if mn == "call" and (m := re.fullmatch(r"qword ptr \[\w+ \+ (0x1e0|0x200)\]", op)):
                key = "hull +0x1e0" if m[1] == "0x1e0" else "domain +0x200"
                if last.endswith("+ 0xd58]"):  # where the engine keeps its context
                    calls[key].append(hex(ad))
                else:
                    other += 1
    with listing.open("w") as out:
        for at, what in CITED.items():
            own = e.owner(at)
            start = at if own is None else e.whole(own)
            print(f"\n== {start:#x} {what}", file=out)
            pieces = [
                (a, b)
                for i, (a, b, _) in enumerate(e.funcs)
                if own is not None and start <= a < start + 0x4000 and e.whole(i) == start
            ]
            # a small function without a .pdata entry: list it up to the padding
            for a, b in pieces or [(at, at + 0x400)]:
                for ad, _, mn, op in e.md.disasm_lite(e.img[a:b], a):
                    if mn == "int3":
                        break
                    print(f"{ad:x} {mn} {op}", file=out)
    return {"calls_on_the_engines_context": calls, "same_slot_on_other_objects": other}


def main(library: Path, out: Path, listing: Path) -> None:
    result: dict = {}
    paks = library / "halo2/preload/paks"
    with ProcessPoolExecutor(3) as pool:
        asm = pool.submit(code, str(library / "halo2/halo2.dll"), listing)
        caches = {}
        for game in ("halo2", "halo1"):
            sdc = [p for p in (library / game / "prebuild/shaders_2_cache").rglob("*.sdc") if p.stat().st_size]
            sdc.sort(key=os.path.getsize, reverse=True)  # the longest first, to finish together
            caches[game] = sdc, pool.map(scan, sdc)
        chunks = [c for p in sorted(paks.glob("*.pck")) for c in packs(p)]
        found = pool.map(search, chunks)
        for game in ("halo1", "halo2"):
            sdc, scans = caches[game]
            kinds: dict[str, set[bytes]] = collections.defaultdict(set)
            families = {}
            bad = 0
            for p, (nums, shaders) in zip(sdc, scans, strict=True):
                bad += nums[3]
                for h, k in shaders.items():
                    kinds[k[:2]].add(h)
                n = collections.Counter(k[:2] for k in shaders.values())
                if n["hs"] or n["ds"]:
                    families[p.stem] = {"hull": n["hs"], "domain": n["ds"]}
            result[game] = {
                "different_shaders": {k: len(v) for k, v in sorted(kinds.items())},
                "unreadable": bad,
                "families_with_hull_or_domain": families,
            }
            print(game, result[game])
        totals: dict[str, list[int]] = collections.defaultdict(lambda: [0, 0, 0])
        for name, size, hit, control, _ in found:
            totals[name] = [a + b for a, b in zip(totals[name], (size, hit, control), strict=True)]
        result["packs"] = {
            k: dict(zip(("unpacked_bytes", PROPERTY.decode(), CONTROL.decode()), v, strict=True))
            for k, v in totals.items()
        }
        result["code"] = asm.result()
    print("code", result["code"])
    outside = sum(v[1] for k, v in totals.items() if k != "cache.pck")
    print(f"packs: {len(totals)}, {sum(v[0] for v in totals.values()):,} bytes unpacked")
    print(f"  tessellation_parameters outside cache.pck: {outside}; control {sum(v[2] for v in totals.values())}")
    files = cache_files(paks / "cache.pck")
    result["tessellation_parameters_in_cache"] = [n for n, t in files.items() if PROPERTY.decode() in t]
    print("  in cache.pck, files:", result["tessellation_parameters_in_cache"])
    lit = result["lit_particles"] = lit_effects(files)
    by_map = lit["lit_reached_from_effect_name_mapping"]
    per = collections.Counter(m for v in by_map.values() for m in v)
    lit["effects_per_mission"] = dict(sorted(per.items()))
    print(
        f"lit particle effects {len(lit['lit'])} of {lit['effects']};"
        f" tied to original effects {len(by_map)}; per mission {lit['effects_per_mission']}"
    )
    old = json.loads(out.read_text()) if out.exists() else {}
    out.write_text(json.dumps(old | {"halo2_tessellation": result}, indent=1))


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    main(*map(Path, sys.argv[1:]))
