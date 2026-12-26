# /// script
# dependencies = ["pefile", "capstone"]
# ///
"""Inventory of every game engine and the Intel DLLs shipped beside it (read-only).

Usage: uv run tools/games-prep/inventory.py "GAME LIBRARY" OUT.json

For each DLL: image size and base, .pdata functions, exception handlers by kind,
and imports. Each import list is compared with halo3.dll's; only names halo3.dll
does not import are listed as new. Ends with code 1 if an image does not fit one
of hn-abi's 128 MiB slots, or a game needs more than its 32 slots.

A handler's kind comes from its code (an import stub, or the shape of Microsoft's
built-in versions) and is checked against its data: C++ handler data points to a
record that starts 0x1993052x. Any disagreement is listed under "handler_doubts".
"""

import collections
import hashlib
import json
import re
import struct
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import capstone
import pefile

GAMES = ["halo3", "halo3odst", "haloreach", "halo4", "groundhog", "halo2", "halo1"]
SHARED = ["MCC/Binaries/Win64/bink2w64.dll", "MCC/Binaries/Win64/xaudio2_9redist.dll"]
SLOT, SLOTS = 128 << 20, 32  # crates/hn-abi/src/memory.rs
GS_CODE = bytes.fromhex("4883ec284d8b4138488bca49")  # __GSHandlerCheck
GS_THEN = bytes.fromhex("488bc4488958084889681048")  # __GSHandlerCheck_EH and _SEH
RIP = re.compile(r"\[rip ([+-]) (0x[0-9a-f]+|\d+)\]")
SHORT = {
    "__CxxFrameHandler3": "cxx",
    "__C_specific_handler": "seh",
}


def handler_kind(img: bytes, at: int, slots: dict[int, str], md: capstone.Cs) -> str:
    """Name the handler at `at`; "gs+x" is the stack check that then calls x."""
    if img[at : at + len(GS_CODE)] == GS_CODE:
        return "gs"
    calls = 0
    for ad, sz, mn, op in md.disasm_lite(img[at : at + 192], at):
        if mn == "jmp" and ad == at and (m := RIP.search(op)):
            to = ad + sz + int(m[2], 0) * (1 if m[1] == "+" else -1)
            return SHORT.get(slots.get(to, ""), slots.get(to, "?"))
        if mn == "call" and op == "rax":
            return "seh"  # built in: calls the filter it read from the table
        if mn == "call":
            calls += 1  # first the stack check, then the real handler
            if calls == 2 and img[at : at + len(GS_THEN)] == GS_THEN:
                return "gs+" + handler_kind(img, int(op, 0), slots, md)
        if mn == "ret":
            break
    return "local"


def read(path: str) -> dict:
    pe = pefile.PE(path, fast_load=True)
    pe.parse_data_directories([0, 1, 13])
    head = pe.OPTIONAL_HEADER
    img = bytes(pe.get_memory_mapped_image())
    base = int(head.ImageBase or 0)
    md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    imports, slots = [], {}
    for kind in ("DIRECTORY_ENTRY_IMPORT", "DIRECTORY_ENTRY_DELAY_IMPORT"):
        for dll in getattr(pe, kind, []):
            for i in dll.imports:
                name = i.name.decode() if i.name else f"#{i.ordinal}"
                slots[i.address - base] = name
                late = kind.endswith("DELAY_IMPORT")
                imports.append([dll.dll.decode().lower(), name, late])
    first, size = (
        int(head.DATA_DIRECTORY[3].VirtualAddress or 0),
        int(head.DATA_DIRECTORY[3].Size or 0),
    )
    functions = pieces = 0
    kinds: collections.Counter[str] = collections.Counter()
    names: dict[int, str] = {}
    doubts: collections.Counter[str] = collections.Counter()
    for row in range(first, first + size, 12):
        start, _, info = struct.unpack_from("<III", img, row)
        if not start:
            continue
        flags = img[info] >> 3
        if flags & 4:
            pieces += 1
            continue
        functions += 1
        if not flags & 3:
            continue
        codes = img[info + 2]
        at = info + 4 + 2 * (codes + codes % 2)
        handler, data = struct.unpack_from("<II", img, at)
        if handler not in names:
            names[handler] = handler_kind(img, handler, slots, md)
        name = names[handler]
        magic = 0
        if data + 4 <= len(img):
            magic = struct.unpack_from("<I", img, data)[0] & 0x1FFFFFFF
        is_cxx = 0x19930520 <= magic <= 0x19930522
        if name == "local" and is_cxx:
            name = "cxx"
        elif name == "gs+local" and is_cxx:
            name = "gs+cxx"
        if is_cxx != name.endswith("cxx") or "local" in name or "?" in name:
            doubts[f"{handler:#x} {name}"] += 1
        kinds[name] += 1
    reloc = int(head.DATA_DIRECTORY[5].Size or 0)
    sections = {
        bytes(getattr(s, "Name", b"")).rstrip(b"\0").decode("latin1"): getattr(s, "Misc_VirtualSize", 0)
        for s in pe.sections
    }
    exports = getattr(pe, "DIRECTORY_ENTRY_EXPORT", None)
    return {
        "sha256": hashlib.sha256(Path(path).read_bytes()).hexdigest(),
        "machine": hex(int(pe.FILE_HEADER.Machine or 0)),
        "preferred_base": hex(base),
        "size_of_image": int(head.SizeOfImage or 0),
        "fits_128_mib_slot": int(head.SizeOfImage or 0) <= SLOT,
        "relocation_bytes": reloc,
        "tls": bool(head.DATA_DIRECTORY[9].Size),
        "sections": sections,
        "exports": len(exports.symbols) if exports else 0,
        "pdata_functions": functions,
        "pdata_chained_pieces": pieces,
        "handlers": dict(sorted(kinds.items())),
        "handler_total": sum(kinds.values()),
        "handler_doubts": dict(doubts),
        "imports": sorted(imports),
    }


def main(library: Path, out: Path) -> int:
    files: dict[str, list[str]] = {}
    for game in GAMES:
        own = [
            p
            for p in sorted((library / game).rglob("*"))
            if p.suffix.lower() in (".dll", ".flt", ".exe", ".asi", ".m3d")
        ]
        own.sort(key=lambda p: p.stem != game)
        files[game] = [str(p.relative_to(library)) for p in own]
        if files[game][0] != f"{game}/{game}.dll":
            sys.exit(f"{game}: engine DLL not found")
    order = list(dict.fromkeys([f for v in files.values() for f in v] + SHARED))
    with ProcessPoolExecutor(3) as pool:
        got = dict(zip(order, pool.map(read, [str(library / f) for f in order]), strict=True))

    have = {(d, n) for d, n, _ in got["halo3/halo3.dll"]["imports"]}
    shipped = {Path(f).name.lower() for f in order}
    bad = 0
    everything: dict[tuple[str, str], set[str]] = collections.defaultdict(set)
    for f, r in got.items():
        new: dict[str, list[str]] = collections.defaultdict(list)
        for dll, name, _ in r["imports"]:
            if (dll, name) not in have:
                new[dll].append(name)
                everything[dll, name].add(f)
        r["new_beyond_halo3"] = {
            "from_windows": {d: n for d, n in new.items() if d not in shipped},
            "from_the_games_own_dlls": {d: n for d, n in new.items() if d in shipped},
        }
        windows = sum(map(len, r["new_beyond_halo3"]["from_windows"].values()))
        bad += not r["fits_128_mib_slot"]
        print(
            f"{f}: {r['size_of_image']:#x} ({r['size_of_image'] / 2**20:.1f} MiB)"
            f" base {r['preferred_base']} functions {r['pdata_functions']}"
            f"+{r['pdata_chained_pieces']} handlers {r['handler_total']} {r['handlers']}"
            f" imports {len(r['imports'])}, new {sum(map(len, new.values()))}"
            f" ({windows} from Windows) doubts {r['handler_doubts'] or 0}"
        )
    slots = {g: len(v) + len(SHARED) for g, v in files.items()}
    different = {r["sha256"]: f for f, r in got.items()}
    bad += sum(n > SLOTS for n in slots.values()) + (len(different) > SLOTS)
    windows = {k: v for k, v in everything.items() if k[0] not in shipped}
    print("images per game", slots, "| different images in all", len(different), "of", SLOTS)
    print("over 128 MiB:", [f for f, r in got.items() if not r["fits_128_mib_slot"]])
    print("different new Windows imports, all games and companions:", len(windows))
    engines = [f"{g}/{g}.dll" for g in GAMES[1:]]
    first = {k for k, v in windows.items() if v & set(engines)}
    print("  of which the six engines themselves import:", len(first))
    result = {
        "slot_bytes": SLOT,
        "slots": SLOTS,
        "images_per_game": slots,
        "different_images": len(different),
        "new_windows_imports_all": {
            f"{d}!{n}": sorted(v) for (d, n), v in sorted(windows.items())
        },
        "modules": got,
    }
    old = json.loads(out.read_text()) if out.exists() else {}
    out.write_text(json.dumps(old | {"inventory": result}, indent=1))
    return 1 if bad else 0


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    sys.exit(main(Path(sys.argv[1]), Path(sys.argv[2])))
