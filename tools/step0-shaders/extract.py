"""Pick 20 hard + 200 random Halo 3 shaders from the read-only library.

Usage: uv run tools/step0-shaders/extract.py "GAME LIBRARY" OUT_DIR

Uses the same scan and the same identity (the 16-byte DXBC checksum) as
tools/measure/shaders.py, so the total must come out at 15,008.
"""

import collections
import hashlib
import json
import mmap
import os
import random
import struct
import sys

SEED = 20261224
HARD, RAND = 20, 200
STAGE = {0: "ps", 1: "vs", 2: "gs", 3: "hs", 4: "ds", 5: "cs"}
SKIP = (".bik", ".bk2", ".fsb", ".pck", ".wem")

# D3D11 token opcodes, checked against d3d12tokenizedprogramformat.hpp
CUSTOMDATA = 53
FLOW = {31, 48, 76, 3, 13, 63}  # if, loop, switch, breakc, discard, retc
SAMPLE = set(range(69, 75)) | {109, 126, 127, 128}  # sample*, gather4*
LOAD = {45, 46, 163, 165, 167}  # ld, ld_ms, ld_uav_typed, ld_raw, ld_structured
UAV_OPS = {164, 166, 168} | set(range(169, 190))  # stores and atomics
DECL = set(range(88, 107)) | set(range(143, 163)) | {206}


def stats(blob: bytes) -> dict:
    """Walk the SHEX tokens of one container."""
    n = struct.unpack_from("<I", blob, 28)[0]
    code = None
    for c in range(n):
        o = struct.unpack_from("<I", blob, 32 + 4 * c)[0]
        if blob[o : o + 4] in (b"SHEX", b"SHDR"):
            code = o + 8
    if code is None:
        raise ValueError("no shader code chunk")
    ver, length = struct.unpack_from("<II", blob, code)
    ops = collections.Counter()
    s = collections.Counter()
    i = 2
    while i < length:
        t = struct.unpack_from("<I", blob, code + 4 * i)[0]
        op = t & 0x7FF
        if op == CUSTOMDATA:
            ln = struct.unpack_from("<I", blob, code + 4 * i + 4)[0]
            s["constant_table_dwords"] += ln
        else:
            ln = (t >> 24) & 0x7F
        if ln == 0:
            raise ValueError(f"zero-length token {op} at {i}")
        if op == 104:  # dcl_temps
            s["temps"] = struct.unpack_from("<I", blob, code + 4 * i + 4)[0]
        elif op == 105:  # dcl_indexableTemp
            s["indexable_temps"] += struct.unpack_from("<I", blob, code + 4 * i + 8)[0]
        elif op in (88, 161, 162):
            s["textures"] += 1
        elif op == 90:
            s["samplers"] += 1
        elif op in (156, 157, 158):
            s["uavs"] += 1
        elif op == 89:
            s["cbuffers"] += 1
        if op not in DECL and op != CUSTOMDATA:
            ops[op] += 1
        i += ln
    if i != length:
        raise ValueError("token walk did not end on the program length")
    s["instructions"] = sum(ops.values())
    s["flow"] = sum(ops[o] for o in FLOW)
    s["loops"] = ops[48]
    s["samples"] = sum(ops[o] for o in SAMPLE)
    s["loads"] = sum(ops[o] for o in LOAD)
    s["uav_ops"] = sum(ops[o] for o in UAV_OPS)
    return {
        "stage": STAGE[ver >> 16],
        "model": f"{(ver >> 4) & 15}.{ver & 15}",
        "ops": dict(sorted(ops.items())),
        **{k: s[k] for k in KEYS},
    }


KEYS = [
    "instructions", "flow", "loops", "temps", "indexable_temps", "textures",
    "samplers", "samples", "loads", "uavs", "uav_ops", "cbuffers",
    "constant_table_dwords",
]  # fmt: skip


def scan(root: str) -> dict:
    found = {}
    for dp, dirs, fs in os.walk(f"{root}/halo3"):
        dirs.sort()
        for f in sorted(fs):
            p = os.path.join(dp, f)
            sz = os.path.getsize(p)
            if sz < 64 or f.endswith(SKIP):
                continue
            with (
                open(p, "rb") as fh,
                mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ) as m,
            ):
                i = m.find(b"DXBC")
                while i >= 0:
                    if i + 32 <= sz:
                        one, size, cnt = struct.unpack_from("<III", m, i + 20)
                        ok = one == 1 and 32 < size < 4_000_000 and 0 < cnt < 20
                        if ok and i + size <= sz:
                            h = m[i + 4 : i + 20]
                            if h not in found:
                                rel = os.path.relpath(p, root)
                                found[h] = (m[i : i + size], rel, i)
                    i = m.find(b"DXBC", i + 4)
    return found


def main() -> None:
    root, out = sys.argv[1], sys.argv[2]
    found = scan(root)
    rows = {}
    for h, (blob, rel, off) in found.items():
        rows[h.hex()] = {"file": rel, "offset": off, "bytes": len(blob), **stats(blob)}
    ids = sorted(rows)

    # Hardest: for each stage, each measure is turned into a 0..1 rank within
    # that stage and the ranks are added, so no single unit dominates. Then
    # quotas keep all three stages in the set.
    score = {}
    for st in ("ps", "vs", "cs"):
        group = [h for h in ids if rows[h]["stage"] == st]
        for k in KEYS:
            vals = sorted({rows[h][k] for h in group})
            pos = {v: (i / (len(vals) - 1) if len(vals) > 1 else 0.0)
                   for i, v in enumerate(vals)}  # fmt: skip
            w = 3 if k == "instructions" else 1
            for h in group:
                score[h] = score.get(h, 0) + w * pos[rows[h][k]]
    # Many shaders are near-twins (same opcodes, other constants). Only one of
    # each opcode count is allowed in, or the 20 would be about 8 shaders.
    hard, used = [], set()

    def take(order: list, limit: int) -> None:
        for h in order:
            twin = (rows[h]["stage"], json.dumps(rows[h]["ops"]))
            if limit > 0 and h not in hard and twin not in used:
                used.add(twin)
                hard.append(h)
                limit -= 1

    for st, quota in (("ps", 10), ("vs", 5), ("cs", 5)):
        group = [h for h in ids if rows[h]["stage"] == st]
        # the longest three of each stage are always in, the rest by score
        take(sorted(group, key=lambda h: (-rows[h]["instructions"], h)), 3)
        take(sorted(group, key=lambda h: (-score[h], h)), quota - 3)
    if len(hard) != HARD:
        raise SystemExit(f"only {len(hard)} hard shaders found")
    rand = random.Random(SEED).sample([h for h in ids if h not in hard], RAND)

    os.makedirs(f"{out}/dxbc", exist_ok=True)
    # Every vertex shader too: the smoke test needs one that feeds each pixel shader.
    os.makedirs(f"{out}/dxbc-vertex", exist_ok=True)
    for h in ids:
        if rows[h]["stage"] == "vs":
            with open(f"{out}/dxbc-vertex/{h}.dxbc", "wb") as fh:
                fh.write(found[bytes.fromhex(h)][0])
    manifest = []
    for kind, group in (("hard", hard), ("random", rand)):
        for h in group:
            blob = found[bytes.fromhex(h)][0]
            with open(f"{out}/dxbc/{h}.dxbc", "wb") as fh:
                fh.write(blob)
            sha = hashlib.sha256(blob).hexdigest()
            manifest.append({"id": h, "set": kind, "sha256": sha, **rows[h]})
    with open(f"{out}/shaders.json", "w") as fh:
        json.dump(manifest, fh, indent=1)
    with open(f"{out}/all-stats.json", "w") as fh:
        json.dump(rows, fh)
    print(
        "distinct",
        len(rows),
        dict(collections.Counter(r["stage"] for r in rows.values())),
    )
    print("models", dict(collections.Counter(r["model"] for r in rows.values())))
    for r in manifest[:HARD]:
        print(r["id"], r["stage"], {k: r[k] for k in KEYS if r[k]})
    print("random", dict(collections.Counter(r["stage"] for r in manifest[HARD:])))


if __name__ == "__main__":
    main()
