"""Which loops only wait for another thread? Such a loop must hand over the turn at once (WAIT_AGAIN in order2.h).

A loop counts when it holds a PAUSE (the innermost loop around it), or when going round again can change nothing: it writes
no memory, calls nothing, and every register it reads was set in the same round or never changes in the loop. Then only another
thread can end it. Loops around SwitchToThread or Sleep are not looked for here: those Windows calls hand over themselves.
usage: waits.py DECANTER_RECOMP DLL     (lists every such loop of a module)
"""
import importlib
import sys
from typing import Any

WRITE = 2  # capstone's CS_AC_WRITE
FLAGS_ONLY = ("cmp", "test", "bt", "comiss", "ucomiss", "comisd", "ucomisd", "vcomiss", "vucomiss", "ptest", "nop", "pause", "prefetchnta")


def heads(insns: Any, gpr: Any, X: Any) -> set[int]:
    """Start addresses of the loops in one function that only wait."""
    code = sorted(insns, key=lambda i: i.address)
    at = {i.address: k for k, i in enumerate(code)}
    back: dict[int, list[int]] = {}
    for k, i in enumerate(code):
        if i.mnemonic[0] == "j" and i.operands[0].type == X.X86_OP_IMM and at.get(i.operands[0].imm, k + 1) <= k:
            back.setdefault(at[i.operands[0].imm], []).append(k)
    rests = set()
    for p in (k for k, i in enumerate(code) if i.mnemonic == "pause"):
        loops = [(end - start, start) for start, ends in back.items() for end in ends if start <= p <= end]
        if loops:
            rests.add(min(loops)[1])
    return {code[s].address for s, ends in back.items() if s in rests or all(idle(around(code[s:e + 1], X), gpr, X) for e in ends)}


def around(body: Any, X: Any) -> Any:
    """The instructions that are really on a way from the first to the last, which jumps back; none when there is no such way."""
    at = {i.address: k for k, i in enumerate(body)}
    ways: list[set[int]] = []
    for k, i in enumerate(body):
        jump = i.mnemonic[0] == "j"
        to = {at.get(i.operands[0].imm, 0)} if jump and i.operands[0].type == X.X86_OP_IMM else set()
        ways.append((to if i.mnemonic == "jmp" or i.mnemonic in ("ret", "int3", "ud2") else to | {k + 1}) - {0, len(body)})
    ahead, behind = {0}, {len(body) - 1}
    for _ in body:
        ahead |= {t for k in ahead for t in ways[k]}
        behind |= {k for k, to in enumerate(ways) if to & behind}
    return [body[k] for k in sorted(ahead & behind)] if len(body) - 1 in ahead else []


def idle(body: Any, gpr: Any, X: Any) -> bool:
    if not body or len(body) > 24:
        return False
    inner = {i.address for i in body[1:]}

    def names(i: Any, regs: Any) -> list[tuple[str, int]]:
        return [gpr(r) or (i.reg_name(r).lstrip("xyz"), 32) for r in regs]

    steps = [(i, *(names(i, regs) for regs in i.regs_access())) for i in body]
    changes = {n for _, _, w in steps for n, _ in w} - {"rip", "eip"}
    fresh: dict[str, int] = {}  # registers certainly set earlier in this round, and how wide
    certain = True
    for i, reads, writes in steps:
        m = i.mnemonic
        if any(o.type == X.X86_OP_MEM and (o.access & WRITE or k == 0 and m not in FLAGS_ONLY) for k, o in enumerate(i.operands)):
            return False
        if m[0] == "j":
            if i.operands[0].type != X.X86_OP_IMM:
                return False
            certain = certain and i.operands[0].imm not in inner  # a jump that skips a part of the round
        elif m in ("call", "ret", "push", "pop", "leave", "syscall", "cpuid", "rdtsc", "rdtscp", "int3", "ud2") or " " in m or m[:3] in ("sto", "lod", "sca"):
            return False
        for n, size in reads:
            if n in changes and not 0 < size <= fresh.get(n, 0):
                return False
        if certain:
            fresh.update({n: size for n, size in writes if size > 0})
    return any(o.type == X.X86_OP_MEM and i.mnemonic not in ("lea", "nop") for i in body for o in i.operands)


def main(recomp: str, dll: str) -> None:
    sys.path[:0] = [recomp]
    y0pe: Any = importlib.import_module("y0pe")
    liftfn: Any = importlib.import_module("liftfn")
    img = y0pe.Image(dll, base=0x80_0000_0000)
    lf = liftfn.FnLifter(img)
    found = []
    for f in img.functions()[0]:
        insns = [i for b, e in [(f["start"], f["end"]), *f["chunks"]] for i in lf.disasm_range(b, e)]
        found += [(f["start"], a - img.base) for a in heads(insns, lf.lift.gpr, liftfn.X)]
    print(dll.rsplit("/", 1)[-1], "loops that only wait:", len(found), " ".join(f"{f:x}:{a:x}" for f, a in found))


if __name__ == "__main__":
    main(*sys.argv[1:])
