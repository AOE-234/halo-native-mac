"""Which loops only wait for another thread? Such a loop must hand over the turn at once (WAIT_AGAIN in converted.h).

A PAUSE hands it over right there (liftfn.py), and its loop does nothing more. The place matters: an engine's lock for readers
and writers counts itself in, sees a writer, counts itself out and pauses. Stopped where it jumps back, it would still be
counted in, and the writer would wait for ever.

A loop without a PAUSE counts when going round again can change nothing: it writes no memory, calls nothing, and every register
it reads was set in the same round or never changes in the loop. Then only another thread can end it, and it hands over where it
jumps back. That is asked of every instruction on any way round, wherever it lies: compilers put the work of a loop behind a
jump far away or behind a table of jumps. Loops around SwitchToThread or Sleep are not looked for here: those Windows calls hand
over themselves.
"""
from typing import Any

WRITE = 2  # capstone's CS_AC_WRITE
FLAGS_ONLY = ("cmp", "test", "bt", "comiss", "ucomiss", "comisd", "ucomisd", "vcomiss", "vucomiss", "ptest", "nop", "prefetchnta")


def waiting(code: Any, gpr: Any, X: Any) -> set[int]:
    """Start addresses of the loops in one function (flow.Code) that only wait and have no PAUSE."""
    back: dict[int, set[int]] = {}
    for a, i in code.by.items():
        if i.mnemonic[0] == "j" and i.operands[0].type == X.X86_OP_IMM and i.operands[0].imm <= a and i.operands[0].imm in code.by:
            back.setdefault(i.operands[0].imm, set()).add(a)
    if not back:
        return set()
    after = {a: code.after(i) for a, i in code.by.items()}
    before: dict[int, list[int]] = {}
    for a, to in after.items():
        for t in to:
            before.setdefault(t, []).append(a)
    return {h for h, ends in back.items() if idle([code.by[a] for a in around(h, ends, after, before)], gpr, X)}


def around(head: int, ends: set[int], after: dict[int, list[int]], before: dict[int, list[int]]) -> list[int]:
    """Every instruction on a way from the head to a jump back to it: the head first, then by address, those before it last."""
    ahead, work = {head}, [head]
    while work:
        new = set(after[work.pop()]) - ahead
        ahead |= new
        work += new
    loop = {head} | ends & ahead
    work = sorted(loop - {head})
    while work:
        new = {b for b in before.get(work.pop(), ()) if b in ahead} - loop
        loop |= new
        work += new
    return sorted(loop, key=lambda a: (a < head, a)) if ends & ahead else []


def idle(body: Any, gpr: Any, X: Any) -> bool:
    """body: a whole loop, its head first."""
    if not body or len(body) > 24 or any(i.mnemonic == "pause" for i in body):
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
