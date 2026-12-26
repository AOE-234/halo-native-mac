"""What each function does that Windows' calling rules do not promise. Every function is looked at before any is converted.

The rules say a function keeps rbx, rbp, rsi, rdi, r12 to r15 and xmm6 to xmm15, reads nothing from them, gives back the stack
pointer, and may use the 32 bytes above its return address and its own stack arguments. Functions that MSVC compiled knowing
all their callers, and hand-written ones, may do otherwise. gather() finds out which.
"""
import dataclasses
from collections.abc import Iterable
from typing import Any

import lift
from capstone import x86_const as X
from flow import JUMPS, Code, bare, signed_small

KEPT = frozenset(("rbx", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15", *(f"xmm{n}" for n in range(6, 16))))
HOME = 0x20  # the space above the return address that every function may use
ARGUMENTS = 8 + HOME  # distance from the entry stack pointer to the fifth argument
PROBE = b"\x48\x2b\xe0"  # sub rsp, rax


@dataclasses.dataclass
class Facts:
    inherits: frozenset[str] = frozenset()  # registers it should leave alone but reads
    clobbers: frozenset[str] = frozenset()  # registers it should keep but changes without saving them
    returns_level: bool = True  # the stack pointer is right at every return
    publishes: bool = False  # hands out the address of its own stack arguments
    area: int | None = HOME  # how far above the stack pointer at the call it may write: home space and stack arguments. None: any
    saved: frozenset[str] = frozenset()  # registers of KEPT it puts away on the stack
    sound: bool = True  # known well enough to follow
    calls: tuple[tuple[int, frozenset[str]], ...] = ()  # direct calls: offset, registers of KEPT still as the caller left them
    onward: tuple[int, ...] = ()  # functions it goes on in, with the same stack arguments
    keeps_return: bool = True  # never writes or takes an address overlapping [entry_rsp .. entry_rsp+8)
    call_room: tuple[tuple[int, int], ...] = ()  # direct calls: offset, minimum (-rsp) below entry_rsp at call sites

    @property
    def custom(self) -> bool:
        """Its registers have to go through the register block, all of them, both ways."""
        return bool(self.clobbers) or not self.returns_level


UNKNOWN = Facts(publishes=True, area=None, sound=False, keeps_return=False)


def offsets(code: Code, lifter: Any) -> dict[int, dict[str, int]]:
    """Before each instruction: registers that surely hold (entry stack pointer + this)."""
    state: dict[int, dict[str, int]] = {code.start: {"rsp": 0}}
    if code.more:
        state |= lifter.ways_back(code.start - lifter.img.base)
    work = list(state)
    while work:
        a = work.pop()
        i = code.by[a]
        out = step(i, dict(state[a]), code, lifter)
        for t in code.after(i):
            old = state.get(t)
            new = out if old is None else {r: v for r, v in old.items() if out.get(r) == v}
            if new != old:
                state[t] = new
                work.append(t)
    return state


def step(i: Any, s: dict[str, int], code: Code, lifter: Any) -> dict[str, int]:
    m, ops, gpr = bare(i), i.operands, lifter.lift.gpr
    if m == "call":
        return {r: v for r, v in s.items() if r not in ("rax", "rcx", "rdx", "r8", "r9", "r10", "r11")}
    if m in ("push", "pushfq", "popfq"):
        if "rsp" in s:
            s["rsp"] += 8 if m == "popfq" else -8
        return s
    if m == "pop":
        s.pop(gpr(ops[0].reg)[0], None) if ops[0].type == X.X86_OP_REG else None
        if "rsp" in s:
            s["rsp"] += 8
        return s
    if m == "leave":
        top = s.pop("rbp", None)
        s.pop("rsp", None)
        return s | ({"rsp": top + 8} if top is not None else {})
    to = ops[0].reg if ops and ops[0].type == X.X86_OP_REG and ops[0].size == 8 and gpr(ops[0].reg) else None
    v = None
    if to is not None and len(ops) == 2:
        name, src = gpr(to)[0], ops[1]
        if m == "mov" and src.type == X.X86_OP_REG and gpr(src.reg):
            v = s.get(gpr(src.reg)[0])
        elif m == "lea" and not src.mem.index and not src.mem.segment and src.mem.base in lift.R64:
            base = s.get(lift.R64[src.mem.base])
            v = None if base is None else base + src.mem.disp
        elif m in ("add", "sub") and name in s:
            by = signed_small(src.imm) if src.type == X.X86_OP_IMM else frame_size(i, code) if m == "sub" and name == "rsp" else None
            v = None if by is None else s[name] + (by if m == "add" else -by)
    for r in i.regs_access()[1]:
        g = gpr(r)
        if g:
            s.pop(g[0], None)
    if v is not None and to is not None:
        s[gpr(to)[0]] = v
    return s


def runs_away(code: Code, i: Any, at: dict[int, dict[str, int]]) -> bool:
    """Whether the code after this instruction belongs to another function while the frame is still there. That is what
    stands behind a call that never comes back. The converted code stops loudly there."""
    m = bare(i)
    return m not in JUMPS and code.leaves(i) and at.get(i.address, {}).get("rsp", 0) != 0


def frame_size(i: Any, code: Code) -> int | None:
    """`mov eax, SIZE; call probe; sub rsp, rax`: how MSVC opens a big frame."""
    if bytes(i.bytes) != PROBE:
        return None
    before = [code.by[a] for a in code.by if i.address - 48 <= a < i.address]
    for p in reversed(before):
        if p.mnemonic == "mov" and p.operands[0].type == X.X86_OP_REG and p.operands[0].reg in (X.X86_REG_EAX, X.X86_REG_RAX):
            return p.operands[1].imm if p.operands[1].type == X.X86_OP_IMM else None
        if p.mnemonic != "call" and any(r in (X.X86_REG_EAX, X.X86_REG_RAX) for r in p.regs_access()[1]):
            return None
    return None


def look(code: Code, lifter: Any, escapes: bool = True) -> Facts:
    """The facts of one function on its own. finish() adds what comes from the functions it calls. escapes: also find out
    whether it hands out the address of its arguments, which only the rule for shared memory asks (private_stack.py)."""
    at = offsets(code, lifter)
    names = Names(lifter)
    fresh: dict[int, frozenset[str]] = {code.start: KEPT}  # still as the caller left them
    inherits: set[str] = set()
    written: set[str] = set()
    saved: set[str] = set()
    calls: dict[int, frozenset[str]] = {}
    onward: set[int] = set()
    level = True
    fresh |= dict.fromkeys(code.more, frozenset[str]())
    work = list(fresh)
    while work:
        a = work.pop()
        i, now, m = code.by[a], fresh[a], bare(code.by[a])
        reads, changes = names.of(i)
        store = saves(i, m, at.get(a, {}), names)
        if store:
            saved.add(store)
        inherits |= (reads & now) - ({store} if store else set())
        written |= changes & KEPT
        out = now - changes
        if m == "call" and i.operands[0].type == X.X86_OP_IMM:
            rva = i.operands[0].imm - lifter.img.base
            calls[rva] = calls.get(rva, frozenset()) | now
        if runs_away(code, i, at):
            continue
        if (m in ("ret", "retn") or code.leaves(i)) and (at.get(a, {}).get("rsp") != 0 or m in ("ret", "retn") and i.operands and i.operands[0].imm):
            level = False
        if code.leaves(i) and i.operands and i.operands[0].type == X.X86_OP_IMM and m in JUMPS:
            onward.add(i.operands[0].imm - lifter.img.base)
        elif code.leaves(i) and m not in JUMPS:
            onward.add(i.address + i.size - lifter.img.base)
        for t in code.after(i):
            new = out | fresh.get(t, frozenset())
            if new != fresh.get(t):
                fresh[t] = new
                work.append(t)
    # Its own stack arguments: written directly, or through an address? Also check [0, 8) for keeps_return.
    made, area = False, HOME
    far = False
    keeps_ret = level
    call_room: dict[int, int] = {}
    for a, i in code.by.items():
        m = bare(i)
        regs = at.get(a, {})
        rsp = regs.get("rsp")
        if rsp is None or m in ("push", "pushfq") and rsp > 0:
            keeps_ret = False
        elif m == "call":
            if i.operands[0].type == X.X86_OP_IMM:
                rva = i.operands[0].imm - lifter.img.base
                room = -rsp
                call_room[rva] = min(call_room.get(rva, room), room)
            elif rsp > -HOME:
                keeps_ret = False
        if code.leaves(i) and m in JUMPS and i.operands[0].type != X.X86_OP_IMM and not code.cases[i.address]:
            keeps_ret = False
        if m.startswith(("stos", "movs")) and "rdi" in regs:
            keeps_ret = False
        for k, op in enumerate(i.operands):
            if op.type == X.X86_OP_MEM and op.mem.base in lift.R64 and (base := regs.get(lift.R64[op.mem.base])) is not None:
                where = base + op.mem.disp
                if where >= 8 and (m == "lea" or op.mem.index):
                    made = True
                    far |= where >= ARGUMENTS
                elif where + op.size > ARGUMENTS and k == 0 and m not in ("cmp", "test", "push", "call", "jmp"):
                    area = max(area, where + op.size - 8)
                if m == "lea":
                    if -8 < where < 8 or (op.mem.index and where < 8):
                        keeps_ret = False
                elif m not in ("cmp", "test", "push", "call", "jmp") and not m.startswith("prefetch") and (k == 0 or m == "xchg") and (op.mem.index or (where < 8 and where + op.size > 0)):
                    keeps_ret = False
    return Facts(frozenset(inherits), frozenset(written - saved), level, escapes and made and hands_out(code, lifter, at), None if far else area,
                 frozenset(saved), calls=tuple(sorted(calls.items())), onward=tuple(sorted(onward)), keeps_return=keeps_ret, call_room=tuple(sorted(call_room.items())))


def saves(i: Any, m: str, at: dict[str, int], names: "Names") -> str | None:
    """The register an instruction puts away on the stack, if that is all it does."""
    ops = i.operands
    if m == "push" and ops[0].type == X.X86_OP_REG:
        return names.one(i, ops[0].reg)
    if m in ("mov", "movaps", "movups", "movapd", "movdqa", "movdqu", "vmovaps", "vmovups", "vmovdqa", "vmovdqu") and ops[0].type == X.X86_OP_MEM \
            and ops[1].type == X.X86_OP_REG and lift.R64.get(ops[0].mem.base) in at and not ops[0].mem.index:
        return names.one(i, ops[1].reg)
    return None


class Names:
    """Registers by one name each: rbx for ebx, xmm6 for ymm6."""

    def __init__(self, lifter: Any) -> None:
        self.gpr = lifter.lift.gpr

    def one(self, i: Any, r: int) -> str:
        g = self.gpr(r)
        return g[0] if g else str(i.reg_name(r)).replace("ymm", "xmm")

    def of(self, i: Any) -> tuple[set[str], set[str]]:
        ops = i.operands
        reads, writes = ({self.one(i, r) for r in regs} for regs in i.regs_access())
        if bare(i) == "vzeroupper":  # only the upper halves, which no function has to keep
            return set(), set()
        # Clearing a register with itself reads nothing.
        if len(ops) >= 2 and all(o.type == X.X86_OP_REG and o.reg == ops[0].reg for o in ops) and bare(i).lstrip("v").startswith(("xor", "pxor", "sub")):
            reads = set()
        return reads, writes


def hands_out(code: Code, lifter: Any, at: dict[int, dict[str, int]]) -> bool:
    """Whether an address in the function's own stack arguments gets out of it."""
    state: dict[int, frozenset[str]] = {code.start: frozenset()}
    while True:
        work, out = [code.start], False
        state = {code.start: frozenset()}
        while work and not out:
            a = work.pop()
            i, held, m = code.by[a], state[a], bare(code.by[a])
            now, _ = lifter.flow_of(i, held, code, (0, frozenset(("its arguments",))))
            if now is None or code.leaves(i) and held and m not in JUMPS:
                return True
            now -= {"rsp"}
            if m in ("lea", "mov", "add", "sub") and i.operands[0].type == X.X86_OP_REG and lifter.lift.gpr(i.operands[0].reg):
                name = lifter.lift.gpr(i.operands[0].reg)[0]
                after = step(i, dict(at.get(a, {})), code, lifter).get(name)
                src = i.operands[1]
                base = at.get(a, {}).get(lift.R64.get(src.mem.base, "")) if m == "lea" else None
                if name != "rsp" and (after is not None and after >= 8 or base is not None and src.mem.index and base + src.mem.disp >= 8):
                    now |= {name}
            for t in code.after(i):
                new = now | state.get(t, frozenset())
                if new != state.get(t):
                    state[t] = new
                    work.append(t)
        if not lifter.settle((0, frozenset(("its arguments",)))):
            return False


def finish(known: dict[int, Facts], hooked: Iterable[int] = ()) -> dict[int, Facts]:
    """Passes on what a function takes over from the ones it calls and the ones it goes on in."""
    for rva in hooked:
        if rva in known and known[rva].keeps_return:
            known[rva] = dataclasses.replace(known[rva], keeps_return=False)
    callers: dict[int, set[int]] = {}
    for rva, f in known.items():
        for t in (*(t for t, _ in f.calls), *f.onward):
            callers.setdefault(t, set()).add(rva)
    work = sorted(known)
    while work:
        rva = work.pop()
        f = known[rva]
        inherits, clobbers, publishes, area, keeps_ret = set(f.inherits), set(f.clobbers), f.publishes, f.area, f.keeps_return and not f.custom and f.sound
        for t, fresh in f.calls:
            if t in known:
                inherits |= known[t].inherits & fresh
                clobbers |= known[t].clobbers - f.saved
        for t, room in f.call_room:
            other = known.get(t, UNKNOWN)
            if not other.sound or other.area is None or other.area > room:
                keeps_ret = False
        for t in f.onward:
            other = known.get(t, UNKNOWN)
            inherits |= other.inherits
            clobbers |= other.clobbers - f.saved
            publishes |= other.publishes
            area = None if area is None or other.area is None else max(area, other.area)
            keeps_ret = keeps_ret and other.keeps_return and not other.custom and other.sound
        new = dataclasses.replace(f, inherits=frozenset(inherits), clobbers=frozenset(clobbers), publishes=publishes, area=area, keeps_return=keeps_ret)
        if new != f:
            known[rva] = new
            work += sorted(callers.get(rva, ()))
    return known


def gather(lifter: Any) -> dict[int, Facts]:
    """All functions of a small image, one after the other. engine.py does the same with several processes."""
    lifter.facts = finish({r: look(lifter.code_of(r), lifter) for r in sorted(lifter.known)}, hooked=lifter.hooks.functions)
    return lifter.facts
