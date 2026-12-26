# /// script
# dependencies = ["pefile", "capstone", "numpy"]
# ///
"""What Halo CE and Halo 2 can hand to the shader compiler while running (read-only).

Usage: uv run tools/games-prep/compile_routes.py "GAME LIBRARY" OUT.json TEXT_DIR

1. The fixed shader texts inside halo1.dll and halo2.dll, saved in TEXT_DIR.
2. Halo CE's ready-made shader files, which it tries before compiling from a file,
   and whether any source file it would compile is shipped.
3. Halo CE's transparent_generic_shader: compiled only for a key that fx.bin does
   not hold. The engine's key builder is repeated here for every shipped map.
Ends with code 1 if a map needs a key that is not shipped.
"""

import hashlib
import json
import re
import struct
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "step0-shaders"))
from d3dcompile_audit import Engine

RIP = re.compile(r"\[rip ([+-]) (0x[0-9a-f]+|\d+)\]")
CE_COMPILE_ONE, CE_COMPILE_ALL = 0xBF6B94, 0xBF6CD4
CE_FLAGS = {0x2EA3244: "skip the ready-made files", 0x2EA3250: "use the Xbox folders"}
CE_FILE_SITES = [0x82071, 0x820B7, 0x820FD, 0x82143, 0xB10287]
H2_TEXT = 0xB5CF50
KEY = 0xE8


def target(at: int, size: int, op: str) -> int | None:
    m = RIP.search(op)
    return at + size + int(m[2], 0) * (1 if m[1] == "+" else -1) if m else None


def text(e: Engine, at: int) -> bytes:
    return e.img[at : e.img.index(b"\0", at)]


def save(where: Path, name: str, body: bytes, profile: str) -> dict:
    where.mkdir(parents=True, exist_ok=True)
    (where / f"{name}.hlsl").write_bytes(body)
    sha = hashlib.sha256(body).hexdigest()
    return {"at": name, "bytes": len(body), "sha256": sha, "profile": profile, "entry": "main"}


def ce_code(path: str, where: Path) -> dict:
    e = Engine(path)
    own = e.owner(CE_COMPILE_ALL)
    if own is None:
        sys.exit("halo1.dll is not the expected build")
    calls, last = [], None
    a, b, _ = e.funcs[own]
    regs: dict[str, int | None] = {}
    for ad, sz, mn, op in e.md.disasm_lite(e.img[a:b], a):
        reg = op.split(", ")[0]
        if mn == "lea" and "rip" in op:
            regs[reg] = target(ad, sz, op)
        elif mn == "mov" and op.split(", ")[-1] in regs:
            regs[reg] = regs[op.split(", ")[-1]]
        last = regs.get("r9")
        if mn == "call" and op == hex(CE_COMPILE_ONE):
            if last is None:
                sys.exit(f"{ad:#x}: no fixed text")
            calls.append(last)
    flags: dict[str, list[str]] = {what: [] for what in CE_FLAGS.values()}
    for a, b, _ in e.funcs:
        for ad, sz, mn, op in e.md.disasm_lite(e.img[a:b], a):
            if "[rip" in op and (what := CE_FLAGS.get(target(ad, sz, op) or 0)):
                writes = mn.startswith("mov") and "ptr [rip" in op.split(", ")[0]
                flags[what].append(f"{ad:#x} {'WRITES' if writes else 'reads'}: {mn} {op}")
    names = {n: hex(e.img.find(n.encode() + b"\0")) for n in ("D3DCompileFromFile", "D3DCompile")}
    return {
        "fixed_texts": [save(where, f"halo1-{t:#x}", text(e, t), "vs_5_0") for t in dict.fromkeys(calls)],
        "fixed_text_calls": len(calls),
        "flags": flags,
        "flag_start_values": {what: e.img[at] for at, what in CE_FLAGS.items()},
        "compile_from_file_sites": list(map(hex, CE_FILE_SITES)),
        "looked_up_by_name": names,
    }


def h2_code(path: str, where: Path) -> dict:
    e = Engine(path)
    return save(where, f"halo2-{H2_TEXT:#x}", text(e, H2_TEXT), "ps_5_0")


def shipped(root: Path, where: Path) -> tuple[dict, set[bytes]]:
    """fx.bin: 138 effects, 3 more shaders, one text, then size, key size, key, shader."""
    d = (root / "shaders/fx.bin").read_bytes()
    if d[:4] != b"SH02":
        sys.exit("fx.bin is not the expected version")
    p = 4
    for _ in range(141):
        p += 4 + struct.unpack_from("<I", d, p)[0]
    size = struct.unpack_from("<I", d, p)[0]
    info = save(where, "halo1-transparent_generic", d[p + 4 : p + 4 + size], "ps, with defines")
    p += 4 + size
    keys = set()
    while p < len(d):
        code, key = struct.unpack_from("<II", d, p)
        p += 8
        if key != KEY or d[p + key : p + key + 4] != b"DXBC":
            sys.exit(f"fx.bin: unexpected entry at {p}")
        keys.add(d[p : p + key])
        p += key + code
    source = [
        str(f.relative_to(root))
        for f in root.rglob("*")
        if f.suffix.lower() in (".vsh", ".psh", ".fx", ".hlsl", ".hsh", ".dsh")
    ]
    count = {
        n: (root / "shaders" / n).read_bytes().count(b"DXBC") for n in ("vsh.bin", "psh.bin", "fx.bin")
    }
    return {
        "generic_text": info,
        "generic_ready_made": len(keys),
        "dxbc_in": count,
        "source_files_shipped": source,
    }, keys


def key_of(tag: bytes, stages: list[bytes]) -> bytes:
    """The key halo1.dll builds from a transparent generic shader tag."""
    k = bytearray(KEY)
    n = struct.unpack_from("<i", tag, 0x60)[0]
    k[3] = struct.unpack_from("<H", tag, 0x2A)[0] != 0
    k[4] = (max(n, 1) + 1) & 255
    k[5], k[6], k[7] = tag[0x2C], tag[0x2E], tag[0x30]
    if n == 0:
        for o, v in ((0xA, 5), (0xC, 1), (0x12, 1), (0x18, 5), (0x1A, 1), (0x20, 1)):
            k[o] = v
    for i, s in enumerate(stages):
        q = 0xA + 0x1C * i
        k[q - 2], k[q - 1] = s[0] & 1, s[0] >> 1 & 1
        k[q : q + 0x1A] = s[0x3C : 0x3C + 0x34 : 2]
    end = k[4] * 0x1C
    low, high = {0: (0x13, 9), 1: (0x14, 0xA), 2: (0xA, 0x14)}.get(k[6], (0, 0))
    blend = k[5]
    if blend in (1, 2, 5):
        k[end - 0xE], k[end - 0xC], k[end - 0xB] = (2 if blend == 2 else 1), low, 1
    if 1 <= blend <= 7:
        k[end - 0x12], k[end - 0x10], k[end - 6] = 0xB, low, 1
    if blend in (0, 7):
        k[end + 6], k[end - 2], k[end - 4] = 1, high, 0xB
    return bytes(k)


def one_map(path: Path) -> tuple[str, dict[bytes, str]] | None:
    m = path.read_bytes()
    if m[:4] != b"daeh":
        return None
    start = struct.unpack_from("<I", m, 0x10)[0]
    array = struct.unpack_from("<I", m, start)[0]
    count = struct.unpack_from("<I", m, start + 12)[0]
    base = array - 0x28

    def at(address: int, size: int) -> bytes:
        o = start + address - base
        if not start <= o <= len(m) - size:
            sys.exit(f"{path.name}: address {address:#x} is outside the tag data")
        return m[o : o + size]

    keys = {}
    for i in range(count):
        kind, _, _, _, name, data, _, _ = struct.unpack("<4s7I", at(array + 32 * i, 32))
        if kind == b"rtos":  # "sotr", transparent generic shader
            tag = at(data, 0x6C)
            n, first = struct.unpack_from("<iI", tag, 0x60)
            if not 0 <= n <= 7:
                sys.exit(f"{path.name}: {n} stages")
            stages = [at(first + 0x70 * j, 0x70) for j in range(n)]
            label = at(name, 200).split(b"\0")[0].decode("latin1")
            keys.setdefault(key_of(tag, stages), label)
    return path.name, keys


def main(library: Path, out: Path, where: Path) -> int:
    halo1 = library / "halo1"
    files = sorted((halo1 / "maps").rglob("*.map"))
    with ProcessPoolExecutor(3) as pool:
        one = pool.submit(ce_code, str(halo1 / "halo1.dll"), where)
        two = pool.submit(h2_code, str(library / "halo2/halo2.dll"), where)
        maps = pool.map(one_map, files)
        ready, have = shipped(halo1, where)
        got = [m for m in maps if m]
        ce, h2 = one.result(), two.result()
    need = {k: f"{name}: {label}" for name, keys in got for k, label in keys.items()}
    missing = sorted(v for k, v in need.items() if k not in have)
    ready |= {
        "maps_checked": [n for n, _ in got],
        "files_that_are_not_maps": len(files) - len(got),
        "generic_keys_needed": len(need),
        "generic_keys_missing": missing,
    }
    result = {"halo1": ce | ready, "halo2": {"fixed_texts": [h2]}}
    print("Halo CE fixed texts", len(ce["fixed_texts"]), "from", ce["fixed_text_calls"], "calls")
    print("Halo CE flags", json.dumps(ce["flags"], indent=1), ce["flag_start_values"])
    print("Halo CE ready-made DXBC", ready["dxbc_in"], "source files", ready["source_files_shipped"])
    print(f"Halo CE generic shader: {len(got)} maps, {len(need)} keys needed, {len(have)} shipped,")
    print(f"  missing: {missing or 0}")
    print("Halo 2 fixed text", h2)
    old = json.loads(out.read_text()) if out.exists() else {}
    out.write_text(json.dumps(old | {"compile_routes": result}, indent=1))
    return 1 if missing else 0


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    sys.exit(main(*map(Path, sys.argv[1:])))
