"""Stack slots that no other thread can reach, decided function by function.

decanter treats the whole stack as private. Here a stack access is left unordered only when no
address of this function's frame gets out, and the access is
  * a push, a pop or the return address of a call, or
  * at an address certainly inside the frame.
An address gets out when it is stored to memory, enters any register that is not a general one, or is
passed to code that lets it out. Calls to known code are followed, including through functions that
call each other: the answers grow until nothing changes, so the order of asking does not matter. An
address a called function returns is still an address. Any other call counts as letting it out.
Frames of functions with exception handlers, and anything the walk cannot follow, stay ordered.
An indexed access counts as "in the frame" only when the index is a 32-bit number, because MSVC
also writes [difference of two pointers + pointer], which can be an address anywhere.
Taken from Windows' calling rules, not proven: a function with unwind data only saves its caller's
rbx, rbp, rsi, rdi and r12 to r15; it does not read an argument from them.
"""
import re
from typing import Any

# decanter writes a push, pop or return address as exactly this, and any other access at rsp with a bracket after the comma.
# registers.py has already renamed c->rsp to _g_rsp when the text gets here.
PUSH = re.compile(r"\bY0_(LD|ST)\(uint64_t,(c->|_g_)rsp(?=[,)])")
VOLATILE = frozenset(("rax", "rcx", "rdx", "r8", "r9", "r10", "r11"))
STOPS = ("ret", "retn", "retf", "ud2", "int3", "hlt", "iretd", "iretq")
QUIET = ("cmp", "test", "nop", "prefetchnta", "prefetcht0")
SMALL_WRITES = ("mov", "movzx", "movsxd", "cdqe", "and", "add", "sub", "inc", "dec", "lea", "imul", "shl", "shr", "sar", "xor", "or")
Key = tuple[int, frozenset[str]]


def install(liftfn: Any) -> Any:
    X, R64, CFLOW = liftfn.X, liftfn.R64, liftfn.CFLOW

    class SafeLifter(liftfn.FnLifter):  # type: ignore[misc, name-defined]
        def __init__(self, img: Any) -> None:
            super().__init__(img)
            self.abi_flags = self.abi_calls = True
            self.stack_plain = False
            self.icache = False
            self.stats = {"functions": 0, "with_exceptions": 0, "address_gets_out": 0, "frame_accesses": 0, "plain": 0, "pushes_plain": 0}
            # (function, registers holding a stack address on entry) -> (gets out, registers holding one on return)
            self.answers: dict[Key, tuple[bool, frozenset[str]]] = {}
            self.askers: dict[Key, set[Key]] = {}
            self.waiting: list[Key] = []
            self.code: dict[int, dict[int, Any]] = {}
            self.frame_private = False
            self.by_start = {f["start"]: f for f in img.functions()[0]}

        def _emit(self, *a: Any, **k: Any) -> Any:
            self.frame_private = False
            body, gaps, n = super()._emit(*a, **k)
            if self.frame_private:
                body, changed = PUSH.subn(r"Y0_\1P(uint64_t,\2rsp", body)
                self.stats["pushes_plain"] += changed
            return body, gaps, n

        def private_insns(self, insns: Any, addrs: Any, entry: Any, eh: bool) -> set[int]:
            self.stats["functions"] += 1
            if eh:
                self.stats["with_exceptions"] += 1
                return set()
            by = {i.address: i for i in insns}
            start = entry if entry is not None else insns[0].address
            frame = self.certain(by, start)
            self.stats["frame_accesses"] += len(frame)
            if self.frame_gets_out(by, start):
                self.stats["address_gets_out"] += 1
                return set()
            self.frame_private = True
            self.stats["plain"] += len(frame)
            return frame

        # --- may any register that could hold a stack address let it out? ---
        def frame_gets_out(self, by: Any, start: int) -> bool:
            me: Key = (0, frozenset(("this function",)))  # asked with its own instructions; what it returns dies with the frame
            while True:
                out, _ = self.walk(by, start, frozenset(("rsp",)), me)
                if out or not self.settle(me):
                    return out

        def settle(self, me: Key) -> bool:
            """Works out every answer asked for. Returns whether anything grew, so the question must be put again."""
            grew = False
            while self.waiting:
                key = self.waiting.pop()
                if key == me:
                    continue
                target, held = key
                new = self.walk(self.code[target], target, held, key) if self.known(target) else (True, frozenset[str]())
                old = self.answers[key]
                new = (new[0] or old[0], new[1] | old[1])
                if new != old:
                    self.answers[key], grew = new, True
                    self.waiting += self.askers[key]
            return grew

        def known(self, target: int) -> bool:
            f = self.by_start.get(target - self.img.base)
            if f is None or f["unwind"]["flags"] & 3:
                return False
            if target not in self.code:
                insns = [i for b, e in [(f["start"], f["end"]), *f["chunks"]] for i in self.disasm_range(b, e)]
                self.code[target] = {i.address: i for i in insns}
            return target in self.code[target]

        def ask(self, key: Key, asker: Key) -> tuple[bool, frozenset[str]]:
            if key not in self.answers:
                self.answers[key] = (False, frozenset())  # the least answer; settle() raises it as far as it must go
                self.askers[key] = set()
                self.waiting.append(key)
            self.askers[key].add(asker)
            return self.answers[key]

        def walk(self, by: Any, start: int, held0: frozenset[str], me: Key) -> tuple[bool, frozenset[str]]:
            """Whether an address gets out, and which registers may hold one when the function returns."""
            state, work, returned = {start: held0 | {"rsp"}}, [start], frozenset[str]()
            while work:
                a = work.pop()
                i, held = by[a], state[a]
                out, back = self.flow(i, held, by, me)
                if out is None:
                    return True, frozenset()
                returned |= back - {"rsp"}
                falls_out = i.address + i.size not in by and i.mnemonic.split(" ")[-1] not in (*STOPS, "jmp")
                if falls_out and out - {"rsp"}:  # runs on into code this walk does not have
                    return True, frozenset()
                for t in self.after(i, by):
                    new = out | state.get(t, frozenset())
                    if new != state.get(t):
                        state[t] = new
                        work.append(t)
            return False, returned

        def flow(self, i: Any, held: frozenset[str], by: Any, me: Key) -> tuple[frozenset[str] | None, frozenset[str]]:
            """Registers that may hold a stack address afterwards (None when one got out), and those handed to the caller."""
            m, ops, nothing = i.mnemonic.split(" ")[-1], i.operands, frozenset[str]()
            if m in ("ret", "retn"):
                return held, held
            if m == "call" or m in CFLOW:
                direct = ops[0].type == X.X86_OP_IMM
                if m != "call" and direct and ops[0].imm in by:
                    return held, nothing
                passed = held - {"rsp"}
                if m == "call" and direct and self.known(ops[0].imm):
                    passed &= VOLATILE
                back = nothing
                if passed:
                    out, back = self.ask((ops[0].imm, passed), me) if direct else (True, nothing)
                    if out:
                        return None, nothing
                return ((held - VOLATILE) | back, nothing) if m == "call" else (held, back)
            return (held if m in QUIET else self.moved(i, m, held)), nothing

        def moved(self, i: Any, m: str, held: frozenset[str]) -> frozenset[str] | None:
            ops, gpr, reg = i.operands, self.lift.gpr, X.X86_OP_REG
            if m == "leave":  # rbp comes back from memory, where no address was allowed to go
                return (held - {"rbp"}) | {"rsp"}
            reads, writes = i.regs_access()
            wrote = {g[0] for g in map(gpr, writes) if g}
            read = {g[0] for g in map(gpr, reads) if g}
            address = {gpr(r)[0] for op in ops if op.type == X.X86_OP_MEM for r in (op.mem.base, op.mem.index) if r and gpr(r)}
            data = {gpr(op.reg)[0] for op in ops if op.type == reg and gpr(op.reg)}
            if m == "lea":
                return (held - wrote) | (wrote if address & held else set()) | {"rsp"}
            sources = (read - address | read & data) & held
            if m in ("mov", "movzx", "movsxd", "movabs") and ops[0].type == reg:
                sources = {gpr(ops[1].reg)[0]} & held if ops[1].type == reg and gpr(ops[1].reg) else set()
            if m == "xor" and len(ops) == 2 and ops[0].type == ops[1].type == reg and ops[0].reg == ops[1].reg:
                sources = set()
            if m in ("push", "pop"):  # rsp itself is only the place, unless it is the operand
                sources = {gpr(op.reg)[0] for op in ops if m == "push" and op.type == reg and gpr(op.reg)} & held
            if sources:
                # Allowed only when the result can go nowhere but general registers.
                memory = [k for k, op in enumerate(ops) if op.type == X.X86_OP_MEM]
                if m in ("push", "enter") or 0 in memory or memory and m.startswith(("xchg", "xadd", "cmpxchg")):
                    return None
                if any(op.type == reg and not gpr(op.reg) for op in ops):
                    return None
            if m.startswith("cmov") or ops and ops[0].type == reg and gpr(ops[0].reg) and gpr(ops[0].reg)[1] < 4:
                wrote -= held  # the old value may survive, whole or in part
            if liftfn.REP_STR.get(m):
                wrote -= held & {"rsi", "rdi"}  # moved along, still in the frame
            return (held - wrote) | (wrote if sources else set()) | {"rsp"}

        # --- which accesses are certainly inside this frame? ---
        def certain(self, by: Any, start: int) -> set[int]:
            state: dict[int, frozenset[str]] = {start: frozenset(("rsp",))}  # "rbx" = stack pointer, "#rax" = 32-bit number
            work, found = [start], {}
            while work:
                a = work.pop()
                i, known = by[a], state[a]
                found[a], out = self.exact(i, known)
                for t in self.after(i, by):
                    new = out if t not in state else state[t] & out
                    if new != state.get(t):
                        state[t] = new
                        work.append(t)
            return {a for a, yes in found.items() if yes}

        def exact(self, i: Any, known: frozenset[str]) -> tuple[bool, frozenset[str]]:
            m, ops, lf = i.mnemonic.split(" ")[-1], i.operands, self.lift

            def inside(op: Any) -> bool:
                b, x = R64.get(op.mem.base), op.mem.index
                return not op.mem.segment and b in known and (not x or x in R64 and "#" + R64[x] in known)

            memory = [op for op in ops if op.type == X.X86_OP_MEM]
            hit = bool(memory) and m not in ("lea", "nop") and all(map(inside, memory)) and not liftfn.REP_STR.get(m)
            if m == "call":
                return hit, frozenset(k for k in known if k.lstrip("#") not in VOLATILE)
            wrote = {g[0] for g in map(lf.gpr, i.regs_access()[1]) if g}
            out = {k for k in known if k.lstrip("#") not in wrote} | {"rsp"}
            if ops and ops[0].type == X.X86_OP_REG and lf.gpr(ops[0].reg) and wrote:
                name, size = lf.gpr(ops[0].reg)
                src = ops[1] if len(ops) > 1 else None
                same = src is not None and src.type == X.X86_OP_REG and R64.get(src.reg)
                if size == 4 and m in SMALL_WRITES or m in ("movsxd", "cdqe"):
                    out.add("#" + name)
                elif size == 8 and m == "lea" and inside(src):
                    out.add(name)
                elif size == 8 and m == "mov" and same:
                    out |= {p + name for p in ("", "#") if p + same in known}
                elif size == 8 and m in ("add", "sub") and name in known and src is not None \
                        and (src.type == X.X86_OP_IMM or (same and "#" + same in known)):
                    out.add(name)
            return hit, frozenset(out)

        def after(self, i: Any, by: Any) -> list[int]:
            m = i.mnemonic.split(" ")[-1]
            if m in STOPS:
                return []
            out = []
            if m in CFLOW:
                op = i.operands[0]
                if op.type != X.X86_OP_IMM:
                    return list(by) if m == "jmp" else []
                if op.imm in by:
                    out.append(op.imm)
                if m == "jmp":
                    return out
            if i.address + i.size in by:
                out.append(i.address + i.size)
            return out

    return SafeLifter
