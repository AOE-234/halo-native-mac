"""Which instructions a function really has, and where its computed jumps go.

A function is walked from its start along every way it can take, so data between instructions (jump tables above all) is
never read as code. For a computed jump the walk follows what each register can hold: constants, table contents, and
numbers a compare has bounded. Then the jump is one of

  table     every address it can go to is known;
  tail      it leaves the function: the stack pointer is back where it was on entry and the address was loaded or handed in;
  untraced  neither. The build stops and names it.

A mistake here shows in the game, not at conversion: a jump to an address that is not listed goes to the dispatcher, which
stops with exit code 70 if no function starts there. A table that a wrong limit made too short is not noticed before that.
"""
import bisect
import dataclasses
import heapq
from collections.abc import Iterable, Sequence
from typing import Any

import capstone
from capstone import x86_const as X

JUMPS = frozenset(["loop", "loope", "loopne", "jmp", "je", "jne", "jz", "jnz", "ja", "jae", "jb", "jbe", "jg", "jge", "jl", "jle", "js", "jns", "jo", "jno", "jp", "jnp", "jcxz", "jecxz", "jrcxz"])
ENDS = frozenset(["ret", "retn", "retf", "ud2", "int3", "int29", "hlt", "iretd", "iretq", "jmp"])
VOLATILE = ("rax", "rcx", "rdx", "r8", "r9", "r10", "r11")
MOST = 4096  # the longest table looked for
WIDEN = 16  # a number that grows more often than this at a meeting of two ways is a loop counter, not a table index


@dataclasses.dataclass
class Code:
    """The instructions of one function. Everything here is an address, not an offset."""
    start: int
    more: tuple[int, ...]  # other places it can be entered: where a handler sends it on
    by: dict[int, Any]  # address -> instruction, in order
    cases: dict[int, set[int]]  # computed jump -> where it goes; empty for one that leaves the function
    outside: set[int]  # addresses outside the function that it jumps or runs on to
    untraced: list[int]
    undecoded: list[int]  # reached, but no instruction
    tables: dict[int, tuple[str, int, tuple[int, ...]]] = dataclasses.field(default_factory=dict)  # jmp_addr -> (idx_gpr, width, targets)

    @property
    def insns(self) -> list[Any]:
        return list(self.by.values())

    def after(self, i: Any) -> list[int]:
        """Where the function can go on after an instruction, as far as that is inside it."""
        m = bare(i)
        to = []
        if m in JUMPS:
            if i.operands[0].type == X.X86_OP_IMM:
                to = [i.operands[0].imm]
            else:
                to = sorted(self.cases[i.address])
        if m not in ENDS:
            to.append(i.address + i.size)
        return [t for t in dict.fromkeys(to) if t in self.by]

    def leaves(self, i: Any) -> bool:
        """Whether it can end this function by going on somewhere else (not by a return)."""
        m = bare(i)
        if m in JUMPS:
            if i.operands[0].type != X.X86_OP_IMM:
                return not self.cases[i.address]
            if i.operands[0].imm not in self.by:
                return True
        return m not in ENDS and i.address + i.size not in self.by


def bare(i: Any) -> str:
    return i.mnemonic.split(" ")[-1]


def signed(v: int, size: int) -> int:
    return (v ^ 1 << size * 8 - 1) - (1 << size * 8 - 1) & 0xFFFF_FFFF_FFFF_FFFF


# What a register may hold: ("set", every value) or ("sp", distance from the entry stack pointer) or ("id", name, view).
# name = (where it was made, register, kind, size): an unknown number that is its own low `size` bytes, extended by `kind`.
# view = (kind, size): those low bytes of it, extended; None for all of it.
Value = tuple[Any, ...]


class State:
    __slots__ = ("bounds", "compare", "regs", "slots")

    def __init__(self, regs: dict[str, Value], slots: dict[int, tuple[Value, int]], bounds: dict[Any, tuple[int, frozenset[int]]], compare: Any) -> None:
        self.regs, self.slots, self.bounds, self.compare = regs, slots, bounds, compare

    def copy(self) -> "State":
        return State(dict(self.regs), dict(self.slots), dict(self.bounds), self.compare)

    def __eq__(self, other: object) -> bool:
        return isinstance(other, State) and (self.regs, self.slots, self.bounds, self.compare) == (other.regs, other.slots, other.bounds, other.compare)

    __hash__ = None


class Flow:
    def __init__(self, img: Any, md: Any, gpr: Any) -> None:
        self.img, self.md, self.gpr = img, md, gpr
        self.low, self.high = img.base + img.text[1], img.base + img.text[1] + img.text[2]
        self.ways_back: dict[int, dict[str, int]] = {}  # liftfn.ways_back of the function being explored

    def decode(self, a: int) -> Any:
        got = next(iter(self.md.disasm(self.img.code(a, 16), a, count=1)), None)
        if got is not None:
            for hint in (b"bnd ", b"notrack "):
                got._raw.mnemonic = got._raw.mnemonic.removeprefix(hint)
            if got.bytes == b"\xcd\x29":  # "fail fast": Windows ends the program here, and data may follow
                got._raw.mnemonic = b"int29"
        return got

    def explore(self, start: int, ranges: list[tuple[int, int]] | None, known: Any, more: Sequence[int] = ()) -> Code:
        """start and more are addresses, ranges and known are offsets. ranges: what the function's unwind data covers, or
        None for a function without any, which ends where another begins."""
        base = self.img.base
        spans = sorted(ranges or ())
        lows = [b for b, _ in spans]

        def own(a: int) -> bool:
            k = bisect.bisect_right(lows, a - base) - 1
            return k >= 0 and a - base < spans[k][1]

        def jump_stays(a: int) -> bool:
            return own(a) if ranges else self.low <= a < self.high and (a == start or a - base not in known)

        def next_stays(a: int) -> bool:
            return own(a) or self.low <= a < self.high and a - base not in known

        by: dict[int, Any] = {}
        untraced: list[int] = []
        cases: dict[int, set[int]] = {}
        outside: set[int] = set()
        undecoded: list[int] = []
        work, computed = [start, *more], []
        self.with_slots = False  # following the stack as well is slow in functions with huge frames, and rarely needed
        while True:
            while work:
                a = work.pop()
                while a not in by:
                    i = self.decode(a)
                    if i is None:
                        undecoded.append(a)
                        break
                    by[a] = i
                    m = bare(i)
                    if m in JUMPS:
                        if i.operands[0].type == X.X86_OP_IMM:
                            t = i.operands[0].imm
                            (work.append if jump_stays(t) else outside.add)(t)
                        else:
                            computed.append(a)
                    if m in ENDS:
                        break
                    a += i.size
                    if a not in by and not next_stays(a):
                        outside.add(a)
                        break
            if not computed:
                break
            found = self.follow(by, start, more, cases)
            changed = False
            for a in computed:
                got = found.get(a)
                there = {t for t in got if jump_stays(t)} if got else set()
                if got and there == got and there - cases.get(a, set()):
                    work += sorted(there - by.keys())
                    cases[a], changed = cases.get(a, set()) | there, True
            if changed:
                continue
            untraced = [a for a in sorted(set(computed) - cases.keys()) if a not in self.states or not self.leaves(by[a], self.states[a])]
            if not untraced or self.with_slots:
                break
            self.with_slots = True
        cases |= {a: set() for a in computed if a not in cases}
        ordered = {a: by[a] for a in sorted(by)}
        tables = self.detect_tables(ordered, start, more, cases) if computed else {}
        return Code(start, tuple(more), ordered, cases, outside, untraced, sorted(undecoded), tables)

    def detect_tables(
        self,
        by: dict[int, Any],
        start: int,
        more: Sequence[int],
        cases: dict[int, set[int]],
    ) -> dict[int, tuple[str, int, tuple[int, ...]]]:
        """Recognises MSVC x64 jump-table switches so liftfn.py can emit switch((uint32_t)_ix)."""
        tables: dict[int, tuple[str, int, tuple[int, ...]]] = {}
        if not hasattr(self, "states"):
            return tables
        order = list(by)
        pos = {a: k for k, a in enumerate(order)}
        branch_targets = {start, *more}
        for i in by.values():
            if bare(i) in JUMPS and i.operands[0].type == X.X86_OP_IMM:
                branch_targets.add(i.operands[0].imm)
        for ts in cases.values():
            branch_targets.update(ts)

        def writes_gpr(insn: Any) -> set[str]:
            out: set[str] = set()
            for r in insn.regs_access()[1]:
                g = self.gpr(r)
                if g:
                    out.add(g[0])
            return out

        for ja, targets in cases.items():
            if len(targets) < 4 or ja not in self.states:
                continue
            jmp = by[ja]
            if bare(jmp) != "jmp" or jmp.operands[0].type != X.X86_OP_REG:
                continue
            rg = self.gpr(jmp.operands[0].reg)
            if not rg or rg[1] != 8:
                continue
            target_reg = rg[0]
            # Walk strictly backwards within the same straight-line basic block (at most 6 instructions).
            block: list[Any] = []
            cur_k = pos[ja]
            while len(block) < 6 and cur_k > 0:
                cur_a = order[cur_k]
                if cur_a in branch_targets:
                    break
                prev = by[order[cur_k - 1]]
                if prev.address + prev.size != cur_a or bare(prev) in ENDS or bare(prev) == "call":
                    break
                block.append(prev)
                cur_k -= 1
            # Match: load R32/R <- [B + IDX*4 + disp] ... add R, B ... jmp R
            add_pos = -1
            base_reg = ""
            base_val = 0
            for k, insn in enumerate(block):
                m = bare(insn)
                ops = insn.operands
                if m == "add" and len(ops) == 2 and ops[0].type == X.X86_OP_REG and ops[1].type == X.X86_OP_REG:
                    g0, g1 = self.gpr(ops[0].reg), self.gpr(ops[1].reg)
                    if g0 == (target_reg, 8) and g1 and g1[1] == 8 and g1[0] != target_reg:
                        st = self.states.get(insn.address)
                        bv = st.regs.get(g1[0]) if st else None
                        if bv and bv[0] == "set" and len(bv[1]) == 1:
                            add_pos, base_reg, base_val = k, g1[0], next(iter(bv[1]))
                            break
                if target_reg in writes_gpr(insn):
                    break
            if add_pos < 0:
                continue
            after_add_writes = {r for insn in block[:add_pos] for r in writes_gpr(insn)}
            load_insn = None
            idx_reg = ""
            mid_writes: set[str] = set()
            for insn in block[add_pos + 1:]:
                m = bare(insn)
                ops = insn.operands
                if m in ("mov", "movsxd") and len(ops) == 2 and ops[0].type == X.X86_OP_REG and ops[1].type == X.X86_OP_MEM:
                    g0 = self.gpr(ops[0].reg)
                    want_sz = 4 if m == "mov" else 8
                    mem = ops[1].mem
                    gb = self.gpr(mem.base) if mem.base else None
                    gi = self.gpr(mem.index) if mem.index else None
                    if (
                        g0 == (target_reg, want_sz)
                        and ops[1].size == 4
                        and not mem.segment
                        and mem.scale == 4
                        and gb == (base_reg, 8)
                        and gi
                        and gi[1] == 8
                        and gi[0] not in (target_reg, base_reg)
                        and gi[0] not in after_add_writes
                        and gi[0] not in mid_writes
                    ):
                        st = self.states.get(insn.address)
                        bv = st.regs.get(base_reg) if st else None
                        if bv == ("set", frozenset({base_val})):
                            load_insn, idx_reg = insn, gi[0]
                            break
                w = writes_gpr(insn)
                if target_reg in w or base_reg in w:
                    break
                mid_writes |= w
            if load_insn is None:
                continue
            table_va = (base_val + load_insn.operands[1].mem.disp) & 0xFFFF_FFFF_FFFF_FFFF
            table_rva = table_va - self.img.base
            is_signed = bare(load_insn) == "movsxd"
            entries: list[int] = []
            for k in range(MOST):
                rva = table_rva + 4 * k
                if not (0 <= rva <= self.img.size - 4 and self.img.is_ro(rva)):
                    break
                raw = self.img.u32(rva)
                off = signed(raw, 4) if is_signed else raw
                t = (base_val + off) & 0xFFFF_FFFF_FFFF_FFFF
                if t not in targets:
                    break
                entries.append(t)
            if len(entries) >= 4 and set(entries) == targets:
                tables[ja] = (idx_reg, 8, tuple(entries))
        return tables

    # --- what registers can hold ---
    def follow(self, by: dict[int, Any], start: int, more: Iterable[int], cases: dict[int, set[int]]) -> dict[int, set[int] | None]:
        self.states: dict[int, State] = {}
        self.grown: dict[Any, int] = {}
        coming: dict[int, dict[tuple[int, int], State]] = {}  # the state each way brings to a place
        for a in (*more, start):
            at = {"rsp": 0} if a == start else self.ways_back.get(a, {})
            self.states[a] = State({r: ("sp", d) for r, d in at.items()}, {}, {}, None)
            coming[a] = {(-1, 0): self.states[a]}
        work = sorted({start, *more})  # a heap: lower addresses first, so that ways mostly meet before going on
        out: dict[int, set[int] | None] = {}
        while work:
            a = heapq.heappop(work)
            while work and work[0] == a:
                heapq.heappop(work)
            i, s = by.get(a), self.states[a].copy()
            if i is None:
                continue
            m = bare(i)
            if m in JUMPS and i.operands[0].type != X.X86_OP_IMM:
                got = self.resolve(self.operand(i, 0, s), s)
                out[a] = set(got) if got else None
                ways = [(t, s) for t in sorted(cases.get(a, ()))]
            elif m in JUMPS:
                t = i.operands[0].imm
                yes, no = self.split(m, s)
                ways = [(t, yes)] if m == "jmp" else [(t, yes), (a + i.size, no)]
            elif m in ENDS:
                ways = []
            else:
                self.step(i, m, s)
                ways = [(a + i.size, s)]
            for k, (t, state) in enumerate(ways):
                if t not in by:
                    continue
                if len(state.bounds) > 8:  # keep them only for numbers still held somewhere
                    held = {v[1] for v in (*state.regs.values(), *(v for v, _ in state.slots.values()), state.compare[0] if state.compare else None) if v and v[0] == "id"}
                    state.bounds = {name: b for name, b in state.bounds.items() if name in held}
                edges = coming.setdefault(t, {})
                before, edges[a, k] = edges.get((a, k)), state
                if before == state:
                    continue
                old = self.states.get(t)
                if before is None and old is not None:  # one more way in: no need to look at the others again
                    new = self.meet(t, old, state)
                else:
                    new = None
                    for edge in sorted(edges):
                        new = edges[edge] if new is None else self.meet(t, new, edges[edge])
                if new is not None and new != old:
                    if old is not None and len(edges) > 1:
                        self.widen(t, old, new)
                    if new != old:
                        self.states[t] = new
                        heapq.heappush(work, t)
        return out

    def meet(self, at: int, a: State, b: State) -> State:
        bounds = {}
        for name in a.bounds.keys() & b.bounds.keys():
            (w, x), (v, y) = a.bounds[name], b.bounds[name]
            if w == v and len(x | y) <= MOST:
                bounds[name] = (w, x | y)

        same: dict[tuple[Value, Value], Any] = {}

        def value(name: Any, x: Value, y: Value) -> Value | None:
            if x == y:
                return x
            if x[0] == "sp" or y[0] == "sp":
                return None
            # Two places that hold the same number on both ways still do: they get one name.
            new = ("meet", at, same.setdefault((x, y), name), "z", max(width(x), width(y)))
            one, two = self.resolve(x, a), self.resolve(y, b)
            bounds.pop(new, None)
            if one is not None and two is not None and len(one | two) <= MOST and self.grown.get(new, 0) <= WIDEN:
                bounds[new] = (new[-1], one | two)
            return "id", new, None

        regs = {r: v for r in sorted(a.regs.keys() & b.regs.keys()) if (v := value(r, a.regs[r], b.regs[r])) is not None}
        slots = {d: (v, a.slots[d][1]) for d in sorted(a.slots.keys() & b.slots.keys())
                 if a.slots[d][1] == b.slots[d][1] and (v := value(d, a.slots[d][0], b.slots[d][0])) is not None}
        return State(regs, slots, bounds, a.compare if a.compare == b.compare else None)

    def widen(self, at: int, old: State, new: State) -> None:
        for name in [n for n in new.bounds if n[:2] == ("meet", at)]:
            had = old.bounds.get(name)
            if had is not None and not new.bounds[name][1] <= had[1]:
                self.grown[name] = self.grown.get(name, 0) + 1
                if self.grown[name] > WIDEN:
                    del new.bounds[name]

    def resolve(self, v: Value | None, s: State) -> frozenset[int] | None:
        if v is None or v[0] == "sp":
            return None
        if v[0] == "set":
            return v[1]
        name, view = v[1], v[2]
        if name not in s.bounds:
            return None
        width, low = s.bounds[name]
        kind, size = view or name[-2:]
        if width < size:
            return None
        mask = (1 << size * 8) - 1
        return frozenset(signed(x & mask, size) if kind == "s" else x & mask for x in low)

    def extend(self, v: Value | None, kind: str, size: int, fresh: Value) -> Value:
        if v is None or v[0] == "sp":
            return v if v and size == 8 else fresh
        if size == 8 or kind == "z" and width(v) <= size:
            return v
        mask = (1 << size * 8) - 1
        if v[0] == "set":
            return "set", frozenset(signed(x & mask, size) if kind == "s" else x & mask for x in v[1])
        if v[2] is None or v[2][1] >= size:
            return "id", v[1], (kind, size)
        return v if v[2][0] == "z" else fresh

    def place(self, i: Any, op: Any, s: State) -> Value | None:
        """The address of a memory operand."""
        mem = op.mem
        if mem.segment:
            return None
        if mem.base == X.X86_REG_RIP:
            return "set", frozenset(((i.address + i.size + mem.disp) & 0xFFFF_FFFF_FFFF_FFFF,))
        total: Value | None = ("set", frozenset((mem.disp & 0xFFFF_FFFF_FFFF_FFFF,)))
        for reg, scale in ((mem.base, 1), (mem.index, mem.scale)):
            if reg:
                g = self.gpr(reg)
                part = s.regs.get(g[0]) if g and g[1] == 8 else None
                if part is not None and part[0] == "sp" and scale == 1 and total is not None and total[0] == "set" and len(total[1]) == 1:
                    total = ("sp", signed_small(part[1] + next(iter(total[1]))))
                    continue
                got = self.resolve(part, s)
                if got is None or total is None or total[0] != "set" or len(got) * len(total[1]) > MOST:
                    return None
                total = ("set", frozenset((x * scale + y) & 0xFFFF_FFFF_FFFF_FFFF for x in got for y in total[1]))
        return total

    def load(self, i: Any, op: Any, size: int, s: State) -> Value | None:
        at = self.place(i, op, s)
        if at is None:
            return None
        if at[0] == "sp":
            if at[1] not in s.slots and self.with_slots:
                s.slots[at[1]] = (("id", (i.address, "slot", "z", size), None), size)
            v, had = s.slots.get(at[1], (None, 0))
            return self.extend(v, "z", size, ("id", (i.address, "part", "z", size), None)) if had >= size and v else None
        rvas = [a - self.img.base for a in at[1]]
        if any(a in self.img.imports for a in at[1]):  # filled in when the program starts
            return None
        if not all(0 <= r <= self.img.size - size and self.img.is_ro(r) for r in rvas):
            return None
        return "set", frozenset(int.from_bytes(self.img.mem[r:r + size], "little") for r in rvas)

    def operand(self, i: Any, k: int, s: State) -> Value | None:
        """An operand's value, extended with zeros to 8 bytes."""
        op = i.operands[k]
        if op.type == X.X86_OP_IMM:
            return "set", frozenset((op.imm & 0xFFFF_FFFF_FFFF_FFFF,))
        if op.type == X.X86_OP_MEM:
            return self.load(i, op, op.size, s)
        g = self.gpr(op.reg)
        if not g or g[1] < 0:
            return None
        v = s.regs.get(g[0])
        if v is None:
            v = s.regs[g[0]] = ("id", ("entry" if i.address in self.states else i.address, g[0], "z", 8), None)
        return self.extend(v, "z", g[1], ("id", (i.address, "view", "z", g[1]), None))

    def step(self, i: Any, m: str, s: State) -> None:
        ops = i.operands
        if m == "call":
            for r in VOLATILE:
                # The stack probe keeps rax, the size of a big frame, for the `sub rsp, rax` right behind its call.
                if r != "rax" or self.img.code(i.address + i.size, 3) != b"\x48\x2b\xe0":
                    s.regs.pop(r, None)
            # The called function may have been given the address of a local. The room for this function's own arguments
            # (above the entry stack pointer) it only reaches with an address in there, and none may be held now.
            held = [v[1] for r, v in s.regs.items() if r != "rsp" and v[0] == "sp" and v[1] > 0]
            s.slots = {d: v for d, v in s.slots.items() if 0 < d < min(held, default=1 << 62)}
            s.compare = None
            return
        if m in ("test", "nop") or m == "cmp" and ops[1].type != X.X86_OP_IMM:
            s.compare = None if m != "nop" else s.compare
            return
        if m == "cmp":
            s.compare = (self.operand(i, 0, s), ops[0].size, ops[1].imm)
            return
        if i.eflags and m not in ("push", "pop"):
            s.compare = None
        if m in ("cdqe", "cwde"):
            half = ("id", (i.address, "rax", "z", 8), None)
            v = self.extend(s.regs.get("rax"), "s", 4 if m == "cdqe" else 2, half)
            s.regs["rax"] = v if m == "cdqe" else self.extend(v, "z", 4, half)
            return
        if m in ("push", "pop"):
            self.stack(i, m, s)
            return
        to = self.gpr(ops[0].reg) if ops and ops[0].type == X.X86_OP_REG else None
        if to is None:
            if m == "mov" and ops[0].type == X.X86_OP_MEM:
                self.store(i, s)
            else:
                self.forget(i, s)
            return
        reg, size = to
        fresh: Value = ("id", (i.address, reg, "z", 4 if size == 4 else 8), None)
        v: Value | None = None
        if size >= 4:
            if m in ("mov", "movabs", "movzx"):
                v = self.operand(i, 1, s)
                if v is None and m == "movzx":
                    v = ("id", (i.address, reg, "z", ops[1].size), None)
            elif m in ("movsx", "movsxd"):
                v = self.operand(i, 1, s)
                v = self.extend(v, "s", ops[1].size, fresh) if v else ("id", (i.address, reg, "s", ops[1].size), None)
            elif m == "lea":
                v = self.place(i, ops[1], s)
            elif m in ("add", "sub", "and", "xor", "shl", "sal", "inc", "dec") and len(ops) <= 2:
                v = self.sum(i, m, s)
            if v is not None and size == 4:
                v = self.extend(v, "z", 4, fresh)
        self.forget(i, s)
        # This name now means the new number: an older one still held elsewhere, from the last time round a loop, is let go.
        for name in {fresh[1], v[1] if v is not None and v[0] == "id" and v[1][0] == i.address else fresh[1]}:
            s.bounds.pop(name, None)
            for r in [r for r, x in s.regs.items() if x[0] == "id" and x[1] == name]:
                del s.regs[r]
            for d in [d for d, (x, _) in s.slots.items() if x[0] == "id" and x[1] == name]:
                del s.slots[d]
        if v is not None and v[0] == "set" and len(v[1]) > 1:  # by name, so that a compare can still narrow it
            v, s.bounds[fresh[1]] = fresh, (fresh[1][3], v[1])
        s.regs[reg] = v if v is not None else fresh

    def sum(self, i: Any, m: str, s: State) -> Value | None:
        ops, a = i.operands, self.operand(i, 0, s)
        if m == "xor":
            return ("set", frozenset((0,))) if ops[1].type == X.X86_OP_REG and ops[0].reg == ops[1].reg else None
        b = self.resolve(self.operand(i, 1, s), s) if len(ops) == 2 else frozenset((1,))
        if a is not None and a[0] == "sp" and m in ("add", "sub") and b and len(b) == 1:
            return "sp", signed_small(a[1] + (next(iter(b)) if m == "add" else -next(iter(b))))
        got = self.resolve(a, s)
        if b is None:
            return None
        if m == "and" and got is None and len(b) == 1 and 0 < (mask := next(iter(b))) < MOST:
            return "set", frozenset(x for x in range(mask + 1) if not x & ~mask)
        if got is None or len(got) * len(b) > MOST or m in ("shl", "sal") and max(b) > 63:
            return None
        do = {"add": lambda x, y: x + y, "inc": lambda x, y: x + y, "sub": lambda x, y: x - y, "dec": lambda x, y: x - y,
              "and": lambda x, y: x & y, "shl": lambda x, y: x << y, "sal": lambda x, y: x << y}[m]
        return "set", frozenset(do(x, y) & 0xFFFF_FFFF_FFFF_FFFF for x in got for y in b)

    def stack(self, i: Any, m: str, s: State) -> None:
        sp = s.regs.get("rsp")
        g = self.gpr(i.operands[0].reg) if i.operands[0].type == X.X86_OP_REG else None
        if sp is None or sp[0] != "sp":
            self.forget(i, s)
        elif m == "push":
            v = self.operand(i, 0, s)
            s.regs["rsp"] = ("sp", sp[1] - 8)
            self.put(sp[1] - 8, 8, v, s)
        else:
            v, size = s.slots.get(sp[1], (None, 0))
            s.regs["rsp"] = ("sp", sp[1] + 8)
            if g:
                s.regs[g[0]] = v if v is not None and size == 8 else ("id", (i.address, g[0], "z", 8), None)

    def store(self, i: Any, s: State) -> None:
        at = self.place(i, i.operands[0], s)
        if at is not None and at[0] == "sp":
            size = i.operands[0].size
            self.put(at[1], size, self.operand(i, 1, s) if size >= 4 else None, s)

    def put(self, at: int, size: int, v: Value | None, s: State) -> None:
        for d in [d for d, (_, n) in s.slots.items() if d < at + size and at < d + n]:
            del s.slots[d]
        if v is not None and self.with_slots:
            s.slots[at] = (v, size)

    def forget(self, i: Any, s: State) -> None:
        for r in i.regs_access()[1]:
            g = self.gpr(r)
            if g:
                s.regs.pop(g[0], None)

    def split(self, m: str, s: State) -> tuple[State, State]:
        """The state when a conditional jump is taken, and when it is not."""
        yes, no = s, s.copy()
        if s.compare is not None and s.compare[0] is not None and m in ("ja", "jbe", "jae", "jb", "je", "jne"):
            v, size, n = s.compare
            n &= (1 << size * 8) - 1
            least = {"ja": ("no", n + 1), "jbe": ("yes", n + 1), "jae": ("no", n), "jb": ("yes", n)}.get(m)
            if least and least[1] <= MOST:
                self.bound(yes if least[0] == "yes" else no, v, size, range(least[1]))
            elif m in ("je", "jne"):
                self.bound(yes if m == "je" else no, v, size, (n,))
        return yes, no

    def bound(self, s: State, v: Value, size: int, values: Iterable[int]) -> None:
        if v[0] == "id":
            width = min(size, v[2][1]) if v[2] else size
            if v[2] is None or v[2][0] == "z" or width == v[2][1]:
                new, mask = frozenset(values), (1 << width * 8) - 1
                old = s.bounds.get(v[1])
                s.bounds[v[1]] = (old[0], frozenset(x for x in old[1] if x & mask in new)) if old and old[0] >= width else (width, new)

    def leaves(self, i: Any, s: State) -> bool:
        """An unresolved jump that hands over to another function: the stack is as on entry, and it is not a sum."""
        op = i.operands[0]
        if s.regs.get("rsp") != ("sp", 0) or op.type == X.X86_OP_MEM and op.mem.index:
            return False
        if op.type == X.X86_OP_REG:
            v = s.regs.get(self.gpr(op.reg)[0])
            if v is not None and v[0] == "id" and isinstance(v[1][0], int):
                made = self.decode(v[1][0])
                return bare(made) in ("mov", "pop", "cmove", "cmovne")
        return True


def width(v: Value) -> int:
    """How many low bytes a number needs; the ones above are certainly 0."""
    if v[0] == "set":
        return 4 if max(v[1], default=0) < 1 << 32 else 8
    kind, size = v[2] or v[1][-2:]
    return size if kind == "z" else 8


def signed_small(v: int) -> int:
    """A distance on the stack, from its 64 bits."""
    v &= 0xFFFF_FFFF_FFFF_FFFF
    return v - (1 << 64) if v >> 63 else v


def disassembler() -> Any:
    md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    md.detail = True
    return md
