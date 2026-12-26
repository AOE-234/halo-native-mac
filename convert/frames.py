"""Which stack frames can live in C variables, decided function by function. A mistake here is wrong code, so it is closed:
what this file does not know counts as unsafe.

A frame may be local when
  - every access that could reach it has a known distance from the entry stack pointer, and lies whole on one side of its top;
  - no address in it gets into memory, a vector register, or a register a called function reads;
  - no exception can be handled in the function, and every instruction is on the list in private_stack.py.

Stores also go to the real stack when the function calls anything, because a called function finds its arguments there. A
load takes the variable only when every byte was stored since the last thing that could have changed it. Otherwise it
reads the real stack: a slot a called function may write (its home space and stack arguments), the return address, a slot
stored on some ways only. So nothing depends on what a called function does with its arguments.

Assumed: a function reached through a pointer writes no stack argument beyond those that any function here writes by name.
"""
from typing import Any

import facts
import lift
import liftfn
import private_stack
from capstone import x86_const as X
from flow import JUMPS, Code, bare
from slots import Plan, only_stores, stores

TOP = 8 + facts.HOME  # the frame ends above the return address and the home space
DEEPEST = 4096
# Stack memory that is not among the operands, or read in a way this file does not follow.
HIDDEN = frozenset(["xlatb", "maskmovq", "maskmovdqu", "vmaskmovdqu", "pushfq", "popfq", "pushf", "popf", "pushfd", "popfd", "enter", "leave", "clzero", "monitor", "syscall"])


class FrameLifter(private_stack.SafeLifter):
    unknown_area = facts.HOME  # what a function reached through a pointer may write above the stack pointer; engine.py sets it

    def plan(self, code: Code, eh: bool) -> Plan | None:
        at = facts.offsets(code, self)
        if eh or any("rsp" not in at.get(a, {}) for a in code.by) or not self.contained(code, at):
            return None
        p = Plan(0, {}, {}, {}, set(), False)
        for a, i in code.by.items():
            m, rsp = bare(i), at[a]["rsp"]
            if m in ("push", "pop"):
                p.stack[a] = rsp - 8 if m == "push" else rsp
                if p.stack[a] >= TOP:
                    return None
                p.below = max(p.below, -p.stack[a])
            if m == "call":
                p.through = True
                p.below = max(p.below, 8 - rsp)
            p.through |= code.leaves(i) and m in JUMPS
            if m in ("lea", "nop") or m.startswith("prefetch"):
                continue
            for op in i.operands:
                if op.type == X.X86_OP_MEM and lift.R64.get(op.mem.base) in at[a]:
                    where = at[a][lift.R64[op.mem.base]] + op.mem.disp
                    if where >= TOP:
                        continue
                    if where + op.size > TOP or m == "pop" or a in p.memory:
                        return None
                    p.memory[a], p.size[a] = where, op.size
                    p.below = max(p.below, -where)
        if p.below > DEEPEST:
            return None
        p.below = (p.below + 15) & ~15
        self.settle_loads(code, p, at)
        return p

    def contained(self, code: Code, at: dict[int, dict[str, int]]) -> bool:
        """Whether every access has a known place and no address of the frame gets out."""
        state: dict[int, frozenset[str]] = {code.start: frozenset(("rsp",))}
        work = [code.start]
        while work:
            a = work.pop()
            i, held, m = code.by[a], state[a], bare(code.by[a])
            known = private_stack.UNDERSTOOD.fullmatch(m) or m in private_stack.UNDERSTOOD_X87 or m in JUMPS or m in ("call", "ret", "retn", "int3", "int", "int29", "ud2")
            if m in HIDDEN or not known and any(o.type == X.X86_OP_MEM for o in i.operands):
                return False
            for op in i.operands:
                if op.type == X.X86_OP_MEM and m not in ("lea", "nop"):
                    near = {g[0] for g in map(self.lift.gpr, (op.mem.base, op.mem.index)) if g} & held
                    if near and (op.mem.index or op.mem.segment or lift.R64.get(op.mem.base) not in at[a]):
                        return False
            if liftfn.REP_STR.get(m) and held & {"rsi", "rdi"} and not any(o.type == X.X86_OP_REG and not self.lift.gpr(o.reg) for o in i.operands):
                return False
            if m == "call":
                op = i.operands[0]
                direct = op.type == X.X86_OP_IMM
                f = self.fact(op.imm) if direct else None
                if held & private_stack.VOLATILE or (f.custom or held & f.inherits if f else held - {"rsp"}):
                    return False
                out: frozenset[str] | None = held
            elif m in JUMPS:
                if code.leaves(i) and (held - {"rsp"} or at[a]["rsp"] != 0):
                    return False
                out = held
            elif m in ("ret", "retn") or m in private_stack.QUIET:
                out = held
            else:
                out = self.moved(i, m, held)
                if out is None or code.leaves(i) and at[a]["rsp"] == 0:  # else it never gets there: see liftfn.body
                    return False
            for t in code.after(i):
                new = out | state.get(t, frozenset())
                if new != state.get(t):
                    state[t] = new
                    work.append(t)
        return True

    def settle_loads(self, code: Code, p: Plan, at: dict[int, dict[str, int]]) -> None:
        """Finds the loads that cannot take the variable. One bit per byte of the frame: stored on every way here.
        Bytes any called function may write are never trusted, not even after a store: it may have kept their address."""
        def bits(low: int, high: int) -> int:
            low, high = max(low, -p.below), min(high, TOP)
            return ((1 << high - low) - 1) << low + p.below if high > low else 0

        def after(a: int, i: Any, have: int) -> int:
            m, rsp = bare(i), at[a]["rsp"]
            if m == "push":
                return have | bits(p.stack[a], p.stack[a] + 8)
            if m == "call":
                return have & bits(rsp, TOP)
            if a in p.memory and stores(i, m):
                return have | bits(p.memory[a], p.memory[a] + p.size[a])
            return have

        theirs = 0
        for a, i in code.by.items():
            if bare(i) == "call":
                op = i.operands[0]
                area = self.fact(op.imm).area if op.type == X.X86_OP_IMM else self.unknown_area
                theirs |= bits(-p.below if area is None else at[a]["rsp"], TOP if area is None else at[a]["rsp"] + area)

        state, work = {code.start: 0}, [code.start]
        while work:
            a = work.pop()
            i = code.by[a]
            new = after(a, i, state[a])
            for t in code.after(i):
                merged = new if t not in state else state[t] & new
                if merged != state.get(t):
                    state[t] = merged
                    work.append(t)
        for a, have in state.items():
            need = 0
            if a in p.memory:
                need |= bits(p.memory[a], p.memory[a] + p.size[a])
            if bare(code.by[a]) == "pop":
                need |= bits(p.stack[a], p.stack[a] + 8)
            if need & (~have | theirs) and (a not in p.memory or not only_stores(code.by[a], bare(code.by[a]))):
                p.real.add(a)
        p.through |= bool(p.real)
