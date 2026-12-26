"""Finds places where a module waits for another thread by reading plain memory, on the original Intel code.

usage: wait_loops.py VENV_SITE_PACKAGES DECANTER_RECOMP DLL
A wait loop here is a loop of at most 24 instructions that tests a value loaded by an ordinary MOV or CMP from memory whose
address does not change in the loop, stores nothing, and either sleeps, gives way or reads the clock, or does nothing else at all.
On Intel the read also orders every later read. On Arm a plain read does not, so each such place needs an ordered read.
Loops written another way are missed: the count is a floor, not a total.
"""
import collections
import importlib
import sys
from typing import Any

QUIET = {"Sleep", "SwitchToThread", "SleepEx", "GetTickCount", "timeGetTime", "QueryPerformanceCounter", "GetTickCount64"}


def main(site: str, recomp: str, dll: str) -> None:
    sys.path[:0] = [recomp]
    sys.path.append(site)
    capstone: Any = importlib.import_module("capstone")
    X: Any = importlib.import_module("capstone.x86")
    pefile: Any = importlib.import_module("pefile")
    y0pe: Any = importlib.import_module("y0pe")
    img: Any = y0pe.Image(dll, base=0x180000000)
    mem = bytes(img.mem)
    pe = pefile.PE(dll, fast_load=True)
    pe.parse_data_directories([1])
    names = {i.address - pe.OPTIONAL_HEADER.ImageBase: (i.name or b"#").decode() for d in pe.DIRECTORY_ENTRY_IMPORT for i in d.imports}
    md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    md.detail = True
    found: Any = {}
    exchanges: Any = collections.Counter()
    for f in img.functions()[0]:
        for b, e in [(f["start"], f["end"]), *f["chunks"]]:
            code = list(md.disasm(mem[b:e], b))
            at = {i.address: k for k, i in enumerate(code)}
            for k, i in enumerate(code):
                if i.mnemonic == "xchg" and i.operands[0].type == X.X86_OP_MEM:
                    exchanges["with memory"] += 1
                if not i.mnemonic.startswith("j") or i.operands[0].type != X.X86_OP_IMM or i.operands[0].imm not in at:
                    continue
                first = at[i.operands[0].imm]
                if first > k or k - first > 24:
                    continue
                body = code[first : k + 1]
                written = {body_i.reg_name(r) for body_i in body for r in body_i.regs_access()[1]}
                wide = {w.replace("e", "r", 1) if w.startswith("e") else w for w in written}
                polls, ok, slept = [], True, []
                for x in body:
                    m = x.mnemonic
                    for n, o in enumerate(x.operands):
                        if o.type != X.X86_OP_MEM or m in ("lea", "nop"):
                            continue
                        if m == "call":
                            t = x.address + x.size + o.mem.disp if o.mem.base == X.X86_REG_RIP else 0
                            ok &= names.get(t) in QUIET
                            slept.append(names.get(t))
                            continue
                        if n == 0 and m not in ("cmp", "test") or m.startswith("lock"):
                            ok = False
                        regs = {x.reg_name(r) for r in (o.mem.base, o.mem.index) if r}
                        if regs & wide or "rsp" in regs or "rbp" in regs:
                            continue
                        polls.append(f"{x.address:x}: {m} {x.op_str}")
                    if m == "call" and x.operands[0].type != X.X86_OP_MEM or m in ("ret", "push", "pop") or m.startswith("rep"):
                        ok = False
                # Without a sleep in it, a wait loop does nothing but load, compare and jump: nothing changes from inside.
                bare = all(x.mnemonic in ("cmp", "test", "pause", "nop") or x.mnemonic.startswith("j")
                           or x.mnemonic == "mov" and x.operands[1].type == X.X86_OP_MEM for x in body)
                if ok and polls and (slept or bare):
                    found[f["start"], code[first].address] = (polls, slept)
    print(dll.rsplit("/", 1)[-1], "wait loops on plain reads:", len(found), "exchanges with memory:", exchanges["with memory"])
    for (fn, a), (polls, slept) in list(found.items())[:60]:
        print(f"  function {fn:x} loop {a:x}  {' | '.join(polls[:3])}  {slept}")


if __name__ == "__main__":
    main(*sys.argv[1:])
