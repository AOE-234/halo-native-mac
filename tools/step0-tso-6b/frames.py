"""Two proofs about a function's own stack frame, on the original Intel code.

local[start]  every access that could reach the frame has a fixed offset, no address of it leaves the function (not even
              into a known callee) and there is no exception handler. Such a frame can live in C local variables.
track()       follows stack addresses with their offsets, also through frame slots, stack arguments and known callees.
              It proves more frames private than Job 1's rule, which gave up when an address was stored anywhere.
Both are closed: an instruction not listed as harmless keeps the old value of what it writes, carries an address on from
anything it reads, and ends the proof when it could put one anywhere else. test_frames.py holds a case for each way out.
Assumed, as in Job 1: the program does not guess stack addresses, and a callee does not use its caller's frame beyond
the arguments it was given.
"""
import re
from typing import Any

import waits

VOLATILE = ("rax", "rcx", "rdx", "r8", "r9", "r10", "r11")
STOPS = ("ret", "retn", "retf", "ud2", "int3", "hlt", "iretd", "iretq")
FLAGS_ONLY = ("cmp", "test", "bt", "comiss", "ucomiss", "comisd", "ucomisd", "vcomiss", "vucomiss", "vcomisd", "vucomisd", "ptest", "vptest")
NOTHING = ("nop", "pause", "ret", "retn", "int", "int3", "ud2", "hlt", "prefetchnta", "prefetcht0", "prefetcht1", "prefetcht2", "prefetchw", "mfence", "lfence", "sfence")
# These replace all of a 4 or 8 byte general register, or all of a vector register, whatever it held before.
FULL = re.compile(r"(mov|movabs|movzx|movsx|movsxd|lea|pop|xor|movd|movq|mov[au]p[sd]|movdq[au]|lddqu|popcnt|tzcnt|lzcnt|rdtsc|cpuid|movmskp[sd]|pmovmskb"
                  r"|cvtt?s[sd]2si|pextr[dq]|extractps|pshufd|cvtdq2p[sd]|cvtt?ps2dq|cvtps2pd|cvtpd2ps|v(?!fm|fnm|gather|pgather|mask|pmask).*)")
# Memory these use is not among their operands.
HIDDEN_MEMORY = ("xlatb", "maskmovq", "maskmovdqu", "vmaskmovdqu", "pushfq", "popfq", "pushf", "popf", "enter", "leave", "clzero", "monitor", "syscall")
Value = Any  # None: not a stack address. int: this offset from the outermost entry. "?": maybe a stack address.


class Leak(Exception):
    pass


def join(a: Value, b: Value) -> Value:
    return a if a == b else "?"


def install(base: Any, liftfn: Any) -> Any:
    X, R64, CFLOW = liftfn.X, liftfn.R64, liftfn.CFLOW
    liftfn_quiet = ("cmp", "test", "nop", "prefetchnta", "prefetcht0", *STOPS)

    class Frames(base):  # type: ignore[misc, valid-type]
        def __init__(self, img: Any) -> None:
            super().__init__(img)
            self.local: dict[int, bool] = {}
            self.exact_won = 0
            self.dropped = 0
            self.active: set[int] = set()
            self.waits: dict[int, set[int]] = {}

        def private_insns(self, insns: Any, addrs: Any, entry: Any, eh: bool) -> set[int]:
            plain = super().private_insns(insns, addrs, entry, eh)
            by = {i.address: i for i in insns}
            start = entry if entry is not None else insns[0].address
            self.local[start - self.img.base] = not eh and self.fixed(by, start, plain)
            if not eh:
                try:
                    more, _ = self.track(by, start, {"rsp": 0}, {}, 0)
                    if more - plain:
                        self.exact_won += 1
                    plain = plain | more
                    self.frame_private = True  # Job 1's rule then also leaves its pushes and pops plain
                except Leak:
                    pass
            return plain

        # --- leave out code that cannot be reached ---
        def _emit(self, name: str, insns: Any, addrs: Any, known: Any, eh: bool = False, ranges: Any = None, entry: Any = None) -> Any:
            """A function's listed range can end with a separate import jump. decanter took that jump to lead anywhere
            in the function, so every instruction became a jump target and nothing could be simplified across it."""
            if not eh and insns:
                kept = self.reached({i.address: i for i in insns}, entry if entry is not None else insns[0].address)
                if kept is not None and len(kept) < len(insns):
                    self.dropped += len(insns) - len(kept)
                    insns, addrs = [i for i in insns if i.address in kept], kept
            if insns:
                self.waits[(entry if entry is not None else insns[0].address) - self.img.base] = waits.heads(insns, self.lift.gpr, X)
            return super()._emit(name, insns, addrs, known, eh=eh, ranges=ranges, entry=entry)

        def reached(self, by: Any, start: int) -> set[int] | None:
            """Addresses the function can get to from its start, or None when it has a jump this cannot follow."""
            seen, work = {start}, [start]
            while work:
                i = by[work.pop()]
                m = i.mnemonic.split(" ")[-1]
                if m == "jmp" and i.operands[0].type != X.X86_OP_IMM:
                    return None
                if m not in ("ret", "retn", "retf", "ud2", "int3", "hlt", "iretd", "iretq") and not (m == "jmp" or m == "call") \
                        and i.address + i.size not in by:
                    return None
                for t in self.after(i, by):
                    if t not in seen:
                        seen.add(t)
                        work.append(t)
            return seen

        # --- may the frame become local variables? ---
        def fixed(self, by: Any, start: int, certain: set[int]) -> bool:
            state, work = {start: frozenset(("rsp",))}, [start]
            while work:
                a = work.pop()
                i, held = by[a], state[a]
                m, ops = i.mnemonic.split(" ")[-1], i.operands
                if m in HIDDEN_MEMORY:
                    return False
                for op in ops:
                    if op.type == X.X86_OP_MEM and m not in ("lea", "nop"):
                        near = {R64.get(op.mem.base), R64.get(op.mem.index)} & held
                        if near and (a not in certain or op.mem.index):
                            return False
                leaves = m == "call" or m in CFLOW and (ops[0].type != X.X86_OP_IMM or ops[0].imm not in by)
                if leaves and m not in ("ret", "retn"):
                    direct = m == "call" and ops[0].type == X.X86_OP_IMM and self.known(ops[0].imm)
                    if held & set(VOLATILE) if direct else held - {"rsp"}:
                        return False
                if i.address + i.size not in by and m not in (*STOPS, "jmp"):
                    return False
                out = held - set(VOLATILE) if m == "call" else held if m in CFLOW or m in liftfn_quiet else self.moved(i, m, held)
                if out is None:
                    return False
                for t in self.after(i, by):
                    new = out | state.get(t, frozenset())
                    if new != state.get(t):
                        state[t] = new
                        work.append(t)
            return True

        def moved(self, i: Any, m: str, held: frozenset[str]) -> frozenset[str] | None:
            """Job 1's rule, but a register keeps its old address unless the instruction surely replaces all of it."""
            out = super().moved(i, m, held)
            if out is None:
                return None
            if len(i.operands) == 1 and m in ("mul", "imul", "div", "idiv"):  # rax and rdx go in, also when one is the address
                seen, changed = ({g[0] for g in map(self.lift.gpr, regs) if g} for regs in i.regs_access())
                out |= changed if seen & held else set()
            return out | {r for r in held if not self.replaced(i, m, r)}

        def replaced(self, i: Any, m: str, reg: str) -> bool:
            wide = [g for g in map(self.lift.gpr, i.regs_access()[1]) if g and g[0] == reg]
            return bool(wide) and all(size >= 4 for _, size in wide) and FULL.fullmatch(m) is not None and "rep" not in i.mnemonic

        # --- follow stack addresses with their offsets ---
        def track(self, by: Any, start: int, regs0: Any, slots0: Any, depth: int) -> tuple[set[int], Any]:
            states: dict[int, Any] = {start: (dict(regs0), dict(slots0))}
            work, sure = [start], {}
            exits: Any = None
            steps = 0
            while work:
                steps += 1
                if steps > 40000:
                    raise Leak("too long")
                a = work.pop()
                regs, slots = dict(states[a][0]), dict(states[a][1])
                i = by[a]
                m = i.mnemonic.split(" ")[-1]
                if m in HIDDEN_MEMORY or i.address + i.size not in by and m not in (*STOPS, "jmp"):
                    raise Leak("runs on into code this walk does not have")
                sure[a] = self.step(i, regs, slots, depth)
                if m in CFLOW and (i.operands[0].type != X.X86_OP_IMM or i.operands[0].imm not in by):
                    if len(regs) > 1 or any(s >= regs["rsp"] for s in slots):  # also a jump through a register: it may be a table, or the way to another function
                        raise Leak("jump out")
                    left = regs["rsp"] == regs0["rsp"]  # the stack pointer is back: what is jumped to returns to the caller
                else:
                    left = m in ("ret", "retn")
                if left:
                    if regs["rsp"] != regs0["rsp"]:
                        raise Leak("returns with another stack pointer")
                    exits = (regs, slots) if exits is None else merge(exits, (regs, slots))
                for t in self.after(i, by):
                    new = (regs, slots) if t not in states else merge(states[t], (regs, slots))
                    if not isinstance(new[0]["rsp"], int):
                        raise Leak("stack pointer lost")
                    if t not in states or new != states[t]:
                        states[t] = new
                        work.append(t)
            return {a for a, yes in sure.items() if yes}, exits

        def reg(self, i: Any, r: int) -> tuple[str, int]:
            """A register's whole name and the size meant; every width of a vector register has one name."""
            return self.lift.gpr(r) or ("x" + str(i.reg_name(r)).lstrip("xyz"), 32)

        def address(self, i: Any, op: Any, regs: Any) -> Value:
            parts = [self.reg(i, r) for r in (op.mem.base, op.mem.index) if r]
            if op.mem.segment or not any(regs.get(n) is not None for n, _ in parts):
                return None
            b = regs.get(parts[0][0])
            return b + op.mem.disp if isinstance(b, int) and not op.mem.index and parts[0][1] == 8 else "?"

        def step(self, i: Any, regs: Any, slots: Any, depth: int) -> bool:
            """Applies one instruction. True when every memory operand has a known frame offset."""
            m, ops = i.mnemonic.split(" ")[-1], i.operands
            if m in NOTHING:
                return False
            places = {k: self.address(i, o, regs) for k, o in enumerate(ops) if o.type == X.X86_OP_MEM and m != "lea"}
            hit = bool(places) and all(isinstance(p, int) for p in places.values())

            def load(p: Value, size: int) -> Value:
                if p is None or not slots:
                    return None
                if isinstance(p, int):
                    if size == 8 and p in slots:
                        return slots[p]
                    return "?" if any(s < p + size and p < s + 8 for s in slots) else None
                return "?"

            def store(p: Value, size: int, v: Value) -> None:
                if v is not None and not (isinstance(p, int) and size == 8):
                    raise Leak(f"{i.address:x} {i.mnemonic} {i.op_str}")
                for s in list(slots):
                    if isinstance(p, int) and p <= s and s + 8 <= p + size:
                        del slots[s]
                    elif p == "?" or isinstance(p, int) and s < p + size and p < s + 8:
                        slots[s] = "?"  # perhaps overwritten, whole or in part
                if v is not None:
                    slots[p] = v

            def put(reg: str, v: Value) -> None:
                if v is None:
                    regs.pop(reg, None)
                else:
                    regs[reg] = v

            def value(k: int) -> Value:
                o = ops[k]
                if o.type == X.X86_OP_MEM:
                    return load(places[k], o.size)
                return regs.get(self.reg(i, o.reg)[0]) if o.type == X.X86_OP_REG else None

            if m in ("push", "pop", "call"):
                if m == "push":
                    v = value(0)
                    regs["rsp"] -= 8
                    store(regs["rsp"], 8, v)
                elif m == "pop":
                    v = load(regs["rsp"], 8)
                    regs["rsp"] += 8
                    if ops[0].type == X.X86_OP_REG:
                        put(self.reg(i, ops[0].reg)[0], v)
                    else:
                        store(places[0], 8, v)
                else:
                    self.call(ops[0], regs, slots, depth)
                return hit
            if m in CFLOW or m in FLAGS_ONLY:
                return hit
            if (liftfn.REP_STR.get(m) or m[:-1] in ("lods", "scas", "cmps")) and not any(o.type == X.X86_OP_REG and not self.lift.gpr(o.reg) for o in ops):
                if any(regs.get(r) is not None for r in ("rsi", "rdi", "rcx", *(("rax",) if m[:4] != "movs" else ()))):
                    raise Leak("string instruction")
                return False
            seen, changed = i.regs_access()
            places_regs = {r for o in ops if o.type == X.X86_OP_MEM for r in (o.mem.base, o.mem.index)}
            named = {o.reg for o in ops if o.type == X.X86_OP_REG}
            wrote = {self.reg(i, r)[0] for r in changed}
            implied = len(ops) == 1 or m.startswith(("cmpxchg", "mulx"))  # may use a register as data and in the address at once
            hidden = any(regs.get(self.reg(i, r)[0]) is not None for r in seen if implied or r not in places_regs | named)
            if m == "lea":
                (d, size), at = self.reg(i, ops[0].reg), self.address(i, ops[1], regs)
                put(d, at if size == 8 else "?" if at is not None or size != 4 and regs.get(d) is not None else None)
                self.stack_pointer(regs)
                return False
            into = [k for k, o in enumerate(ops) if o.type == X.X86_OP_MEM and (k == 0 or o.access & waits.WRITE or m.startswith(("xchg", "xadd", "cmpxchg")))]
            if into:
                if m.startswith("mov") and m != "movbe" and len(ops) == 2 and into == [0]:
                    store(places[0], ops[0].size, value(1))
                elif hidden or any(value(k) is not None for k in range(len(ops))):  # also: a stored address changed in place
                    raise Leak(f"{i.address:x} {i.mnemonic} {i.op_str}")
                for r in wrote:
                    put(r, None if regs.get(r) is None else "?")
                self.stack_pointer(regs)
                return hit
            if not ops:
                for r in wrote:
                    put(r, "?" if hidden or regs.get(r) is not None and not self.replaced(i, m, r) else None)
                return hit
            if ops[0].type != X.X86_OP_REG:
                raise Leak(f"{i.address:x} {i.mnemonic} {i.op_str}")
            d, size = self.reg(i, ops[0].reg)
            whole = self.lift.gpr(ops[0].reg) is not None and size == 8
            now, given = regs.get(d), [value(k) for k in range(1, len(ops))]
            twice = len(ops) >= 2 and all(o.type == X.X86_OP_REG and o.reg == ops[-1].reg for o in ops[-2:]) and size >= 4
            if twice and m in ("xor", "sub", "pxor", "xorps", "xorpd", "vpxor", "vxorps", "vxorpd") and (len(ops) == 2 or m[0] == "v"):
                put(d, None)
            elif whole and m in ("mov", "movabs") and len(ops) == 2:
                put(d, given[0])
            elif whole and m.startswith("cmov"):
                put(d, join(now, given[0]))
            elif whole and m in ("add", "sub") and ops[1].type == X.X86_OP_IMM:
                put(d, now + (ops[1].imm if m == "add" else -ops[1].imm) if isinstance(now, int) else now)
            elif whole and m == "sub" and isinstance(now, int) and isinstance(given[0], int):
                put(d, None)  # the distance between two stack addresses
            else:
                carried = hidden or any(v is not None for v in given)
                merges = m in ("movss", "movsd") and ops[1].type == X.X86_OP_REG
                full = size >= 4 and FULL.fullmatch(m) is not None or m in ("movss", "movsd") and not merges
                if full and m != "xor" and d not in {self.reg(i, r)[0] for r in seen if r in named}:
                    put(d, "?" if carried else None)
                elif carried or now is not None:
                    if not self.lift.gpr(ops[0].reg) and not re.fullmatch(r"x?mm\d+|ymm\d+", str(i.reg_name(ops[0].reg))):
                        raise Leak(f"{i.address:x} {i.mnemonic} {i.op_str}")
                    put(d, "?")
                for r in wrote - {d}:
                    if carried or now is not None or regs.get(r) is not None:
                        put(r, "?")
            self.stack_pointer(regs)
            return hit

        def stack_pointer(self, regs: Any) -> None:
            if not isinstance(regs.get("rsp"), int):
                raise Leak("stack pointer lost")

        def call(self, op: Any, regs: Any, slots: Any, depth: int) -> None:
            top = regs["rsp"]
            for s in [s for s in slots if s < top]:
                del slots[s]  # below the stack pointer: gone
            if len(regs) == 1 and not slots:
                return  # holds no address, so none comes back
            f = self.by_start.get(op.imm - self.img.base) if op.type == X.X86_OP_IMM else None
            if f is None or not self.known(op.imm) or depth >= 4 or f["start"] in self.active:
                raise Leak("call")
            self.active.add(f["start"])
            try:
                _, exits = self.track(self.code[op.imm], op.imm, regs | {"rsp": top - 8}, slots, depth + 1)
            finally:
                self.active.discard(f["start"])
            if exits is not None:  # else it never comes back
                regs.clear()
                regs.update(exits[0] | {"rsp": top})
                slots.clear()
                slots.update(exits[1])

    return Frames


def merge(a: Any, b: Any) -> Any:
    return tuple({k: join(x.get(k), y.get(k)) for k in x.keys() | y.keys()} for x, y in zip(a, b))
