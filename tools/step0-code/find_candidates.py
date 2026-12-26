"""Finds real functions in a DLL that can be timed on their own, by running them in Unicorn.

usage: find_candidates.py DECANTER_RECOMP DLL OUT.json [WORKERS]
A candidate calls only code inside the DLL, uses no imports, exceptions or thread block, and loops.
"""
import importlib
import json
import multiprocessing
import pathlib
import random
import struct
import sys
from typing import Any

import unicorn as U
from unicorn import x86_const as R

BUF, STACK, STOP = 0x10_0000_0000, 0x20_0000_0000, 0x30_0000_0000
ONE, COUNT = 0x20000, 6  # six 128 KB buffers
LIMIT = 1_500_000


def fill(kind: str) -> bytes:
    rng = random.Random(7)
    n = ONE * COUNT
    if kind == "floats":
        return struct.pack(f"<{n // 4}f", *(rng.uniform(-2, 2) for _ in range(n // 4)))
    if kind == "bytes":
        return rng.randbytes(n)
    if kind == "small":
        return struct.pack(f"<{n // 4}I", *(rng.randrange(1, 60) for _ in range(n // 4)))
    return struct.pack(f"<{n // 8}Q", *(BUF + rng.randrange(n // 32) * 16 for _ in range(n // 8)))


KINDS = ("floats", "bytes", "small", "pointers")
SHAPES = [tuple((m >> k) & 1 for k in range(4)) for m in range(16)]


def main(recomp: str, dll: str, out: str, workers: str = "8") -> None:
    sys.path.insert(0, recomp)
    y0pe: Any = importlib.import_module("y0pe")
    liftfn: Any = importlib.import_module("liftfn")
    X = liftfn.X
    img = y0pe.Image(dll)
    base = img.base
    lifter = liftfn.FnLifter(img)
    funcs = {f["start"]: f for f in img.functions()[0]}
    info: dict[int, Any] = {}

    def study(rva: int) -> Any:
        f = funcs.get(rva)
        if f is None or f["unwind"]["flags"] & 3:
            return None
        calls, loops, mem, vec, n, locks = set(), 0, 0, 0, 0, 0
        for b, e in [(f["start"], f["end"]), *f["chunks"]]:
            for i in lifter.disasm_range(b, e):
                n += 1
                m = i.mnemonic
                if m in ("call", "jmp") or m.startswith("j"):
                    op = i.operands[0]
                    if op.type != X.X86_OP_IMM:
                        return None
                    t = op.imm - base
                    if m == "call" or (m == "jmp" and t in funcs and t != rva):
                        calls.add(t)
                    elif t < i.address - base:
                        loops += 1
                    continue
                locks += 0xF0 in i.prefix
                for op in i.operands:
                    if op.type == X.X86_OP_MEM and m != "lea":
                        if op.mem.segment:
                            return None
                        mem += 1
                vec += "xmm" in i.op_str
        return [sorted(calls), loops, mem, vec, n, locks]

    for rva in funcs:
        info[rva] = study(rva)
    roots = []
    for rva, own in info.items():
        if not own:
            continue
        seen, todo, ok = {rva}, list(own[0]), True
        while todo and ok:
            t = todo.pop()
            if t in seen:
                continue
            got = info.get(t)
            ok = bool(got) and len(seen) < 40
            if ok and got:
                seen.add(t)
                todo += got[0]
        if ok:
            tot = [sum(info[r][k] for r in seen) for k in range(1, 6)]
            if tot[0] and tot[3] >= 24:
                roots.append((rva, sorted(seen), tot))
    print(f"{len(funcs)} functions, {len(roots)} self-contained with loops", flush=True)

    global one  # ty: ignore[unresolved-global]
    pages = {k: fill(k) for k in KINDS}
    image = bytes(img.mem) + bytes(-len(img.mem) % 4096)

    def one(root: Any) -> Any:
        rva, closure, tot = root
        uc = U.Uc(U.UC_ARCH_X86, U.UC_MODE_64)
        uc.mem_map(base, len(image))
        uc.mem_write(base, image)
        uc.mem_map(BUF, ONE * COUNT)
        uc.mem_map(STACK, 0x100000)
        uc.mem_map(STOP, 0x1000)
        count = [0]
        uc.hook_add(U.UC_HOOK_BLOCK, lambda _u, _a, size, _d: count.__setitem__(0, count[0] + size))
        best: list[Any] = []
        most = -1
        for kind in KINDS:
            for shape in SHAPES:
                uc.mem_write(BUF, pages[kind])
                sp = STACK + 0x80000 - 8
                args = [48 if s else BUF + k * ONE for k, s in enumerate(shape)]
                uc.mem_write(sp, struct.pack("<9Q", STOP, 0, 0, 0, 0, BUF + 4 * ONE, 48, BUF + 5 * ONE, 48))
                for reg, v in zip((R.UC_X86_REG_RCX, R.UC_X86_REG_RDX, R.UC_X86_REG_R8, R.UC_X86_REG_R9), args):
                    uc.reg_write(reg, v)
                for k in range(16):
                    uc.reg_write(R.UC_X86_REG_XMM0 + k, struct.unpack("<I", struct.pack("<f", 0.5 + k / 8))[0])
                uc.reg_write(R.UC_X86_REG_RSP, sp)
                uc.reg_write(R.UC_X86_REG_MXCSR, 0x1F80)
                count[0] = 0
                try:
                    uc.emu_start(base + rva, STOP, timeout=300_000)
                    done = uc.reg_read(R.UC_X86_REG_RIP) == STOP
                except U.UcError:
                    done = False
                if done and count[0] > most:
                    most = count[0]
                    best = [count[0], kind, shape]
        return {"rva": rva, "closure": closure, "loops": tot[0], "mem": tot[1], "vec": tot[2], "insns": tot[3],
                "locks": tot[4], "best": best} if best else None

    with multiprocessing.get_context("fork").Pool(int(workers)) as pool:
        rows = [r for r in pool.imap_unordered(_call, roots, chunksize=4) if r]
    rows.sort(key=lambda r: -r["best"][0])
    pathlib.Path(out).write_text(json.dumps(rows))
    print(f"{len(rows)} finished with some input")


def _call(root: Any) -> Any:
    return globals()["one"](root)


if __name__ == "__main__":
    main(*sys.argv[1:])
