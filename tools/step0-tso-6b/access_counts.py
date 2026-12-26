"""What each of Job 1's 14 functions touches in one call, from the original Intel code run by Unicorn.

usage: access_counts.py JOB1_BENCH_TOOLS DECANTER_RECOMP DLL
Regions: stack; constants (.rdata, which Windows maps read-only); the module's own data; the caller's buffers.
"""
import collections
import importlib
import multiprocessing
import pathlib
import struct
import sys
from typing import Any

import unicorn as U
from unicorn import x86_const as R


def one(job: Any) -> Any:
    image, fills, pick, (ro_lo, ro_hi) = job
    rva, name, kind, shape = pick
    mk = importlib.import_module("make_cases")
    uc = U.Uc(U.UC_ARCH_X86, U.UC_MODE_64)
    uc.mem_map(mk.IMAGE, len(image))
    uc.mem_write(mk.IMAGE, image)
    for at, size in ((mk.BUF, mk.ONE * mk.COUNT), (mk.STACK, mk.STACK_SIZE), (mk.STOP, 0x1000)):
        uc.mem_map(at, size)
    uc.mem_write(mk.BUF, fills[kind])
    n: Any = collections.Counter()
    seen: Any = {}

    now: Any = [None, None]  # Unicorn reports a 16-byte access as two of 8: join them by instruction

    def access(_u: Any, how: int, at: int, size: int, _v: int, _d: Any) -> None:
        if now[1] == (how, at - 8) and size == 8:
            now[1], size, at = None, 16, at - 8
            flush = [k for k in last if n[k]]
            for k in flush:
                n[k] -= 1
        else:
            now[1] = (how, at)
        before = +n
        count(how, at, size)
        last[:] = [k for k in n if n[k] != before[k]]

    def step(*_: Any) -> None:
        now[1] = None

    last: list[str] = []

    def count(how: int, at: int, size: int) -> None:
        load = "load" if how != U.UC_MEM_WRITE else "store"
        if mk.STACK <= at < mk.STACK + mk.STACK_SIZE:
            n[f"stack {load}"] += 1
            return
        if mk.IMAGE + ro_lo <= at < mk.IMAGE + ro_hi:
            n["constant load"] += 1
            return
        n[f"shared {load}{' 16' if size == 16 else ''}"] += 1
        if load == "load":
            n["shared load of a place already read or written in this call"] += at in seen
        seen[at] = 1

    uc.hook_add(U.UC_HOOK_CODE, step)
    uc.hook_add(U.UC_HOOK_MEM_READ | U.UC_HOOK_MEM_WRITE, access)
    for k in range(16):
        uc.reg_write(R.UC_X86_REG_XMM0 + k, mk.xmm(k))
    uc.mem_write(mk.SP, struct.pack("<9Q", mk.STOP, 0, 0, 0, 0, mk.BUF + 4 * mk.ONE, 48, mk.BUF + 5 * mk.ONE, 48))
    args = [48 if s else mk.BUF + k * mk.ONE for k, s in enumerate(shape)]
    for reg, v in zip((R.UC_X86_REG_RCX, R.UC_X86_REG_RDX, R.UC_X86_REG_R8, R.UC_X86_REG_R9), args):
        uc.reg_write(reg, v)
    uc.reg_write(R.UC_X86_REG_RSP, mk.SP)
    uc.emu_start(mk.IMAGE + rva, mk.STOP, count=3_000_000)
    return name, dict(n)


def main(tools: str, recomp: str, dll: str) -> None:
    sys.path[:0] = [tools, recomp]
    y0pe: Any = importlib.import_module("y0pe")
    mk: Any = importlib.import_module("make_cases")
    img = y0pe.Image(dll, base=mk.IMAGE)
    image = bytes(img.mem) + bytes(-len(img.mem) % 0x4000)
    ro = next((s[1], s[1] + s[2]) for s in img.sections if s[0] == ".rdata")
    fills = {k: mk.fill(k) for k in mk.KINDS}
    with multiprocessing.get_context("fork").Pool(7) as pool:
        rows = pool.map(one, [(image, fills, p, ro) for p in mk.PICKS], chunksize=1)
    keys = ["stack load", "stack store", "constant load", "shared load", "shared load 16", "shared store", "shared store 16",
            "shared load of a place already read or written in this call"]
    print(f"{'':20s}" + " ".join(f"{k[:18]:>18s}" for k in keys))
    for name, n in rows:
        print(f"{name:20s}" + " ".join(f"{n.get(k, 0):18d}" for k in keys))
    print(pathlib.Path(dll).name, "constants", [hex(x) for x in ro])


if __name__ == "__main__":
    main(*sys.argv[1:])
