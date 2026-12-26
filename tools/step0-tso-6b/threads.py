"""Threads, fences and atomic instructions in a module, from its Intel code. usage: threads.py VENV_SITE_PACKAGES DECANTER_RECOMP DLL

For halo3.dll it also prints the engine's own thread table (at 0x76a0b0: name, number, stack size, priority, start).
"""
import collections
import importlib
import struct
import sys
from typing import Any

THREADS = ("CreateThread", "_beginthreadex", "CreateFiberEx", "CreateFiber", "SwitchToFiber", "SetThreadAffinityMask", "SwitchToThread", "Sleep")
HALO3_TABLE = 0x76A0B0


def main(site: str, recomp: str, dll: str) -> None:
    sys.path[:0] = [recomp]
    sys.path.append(site)
    capstone: Any = importlib.import_module("capstone")
    X: Any = importlib.import_module("capstone.x86")
    pefile: Any = importlib.import_module("pefile")
    y0pe: Any = importlib.import_module("y0pe")
    base = 0x180000000
    img = y0pe.Image(dll, base=base)
    mem = bytes(img.mem)
    pe = pefile.PE(dll, fast_load=True)
    pe.parse_data_directories([1])
    names = {i.address - pe.OPTIONAL_HEADER.ImageBase: (i.name or b"#").decode() for d in pe.DIRECTORY_ENTRY_IMPORT for i in d.imports}
    md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    md.detail = True
    calls: Any = collections.Counter()
    atomics: Any = collections.Counter()
    fences: Any = collections.Counter()
    for f in img.functions()[0]:
        for b, e in [(f["start"], f["end"]), *f["chunks"]]:
            for i in md.disasm(mem[b:e], b):
                m, memory = i.mnemonic, [o for o in i.operands if o.type == X.X86_OP_MEM]
                if m in ("call", "jmp") and memory and memory[0].mem.base == X.X86_REG_RIP:
                    calls[names.get(i.address + i.size + memory[0].mem.disp, "")] += 1
                elif m.startswith("lock ") or m == "xchg" and memory:
                    own_stack = memory[0].mem.base == X.X86_REG_RSP
                    atomics[m] += 1
                    fences["lock or [rsp], the compiler's MemoryBarrier()"] += own_stack and m == "lock or"
                elif m in ("mfence", "lfence", "sfence"):
                    fences[m] += 1
    print(dll.rsplit("/", 1)[-1])
    print("  thread calls", {n: calls[n] for n in THREADS if calls[n]})
    print("  full fences", dict(+fences), " atomics", dict(atomics))
    if dll.endswith("halo3.dll"):
        for k in range(13):
            name, number, stack, priority, _, start, _ = struct.unpack_from("<QIIIIQQ", mem, HALO3_TABLE + 40 * k)
            text = mem[name - base : mem.index(b"\0", name - base)].decode()
            print(f"  {text:16s} number {number}  stack {stack:#8x}  priority {priority}  start {start - base if start else 0:#x}")


if __name__ == "__main__":
    main(*sys.argv[1:])
