"""Stack slots that nothing but the function itself can reach, decided function by function.

An access is private when no address of this function's frame gets out and the access is a push, a pop, the return address
of a call, or certainly inside the frame. An address gets out when it is stored to memory, enters a register that is not a
general one, or is passed to code that lets it out. Calls to known functions are followed, also around rings of functions;
the answers grow until nothing changes, so the order of asking does not matter. An address a called function returns is
still an address. Any other call counts as letting it out. Frames of functions with handlers are never private.

**Closed by construction:** an instruction this file does not list (UNDERSTOOD) lets out every address held in a register at
that moment, and a register keeps its old address unless the instruction surely replaces all of it (REPLACES).

What a called function does beyond Windows' calling rules comes from facts.py, which looks at every function first: one that
reads a register it should leave alone gets the address held there, and one that hands out the address of its own stack
arguments hands out a piece of its caller's frame.

Taken from Windows' calling rules and not proven: a function reached through a pointer or an import keeps those rules too.
An indexed access counts as inside the frame only when the index is a 32-bit number, because MSVC also writes [difference of
two pointers + pointer], which can be an address anywhere.
"""
import re
from typing import Any

import facts
import lift
import liftfn
from capstone import x86_const as X
from flow import JUMPS, Code, bare

VOLATILE = frozenset(("rax", "rcx", "rdx", "r8", "r9", "r10", "r11"))
KEPT = frozenset(("rbx", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15"))
QUIET = frozenset(("cmp", "test", "nop", "prefetchnta", "prefetcht0"))
SMALL_WRITES = ("mov", "movzx", "movsxd", "cdqe", "and", "add", "sub", "inc", "dec", "lea", "imul", "shl", "shr", "sar", "xor", "or")
# Capstone names every general register these read and write, and they touch no memory but their operands.
UNDERSTOOD = re.compile(
    r"mov|movabs|movzx|movsx|movsxd|lea|push|pop|leave|add|sub|adc|sbb|and|or|xor|not|neg|inc|dec|imul|mul|div|idiv|sh[lr]|sal|sar|ro[lr]|rc[lr]|sh[lr]d"
    r"|bt[src]?|bs[fr]|tzcnt|lzcnt|popcnt|bswap|xchg|xadd|cmpxchg|cmpxchg(8|16)b|cmov\w+|set\w+|cdq|cqo|cdqe|cwde|cbw|cwd|test|cmp|nop|andn|bextr|bls(i|r|msk)|bzhi"
    r"|pdep|pext|shlx|shrx|sarx|rorx|mulx|adcx|adox|movbe|movnti|crc32|lahf|sahf|prefetch\w+|pause|lfence|sfence|cld|std|clc|stc|cmc"
    r"|(movs|stos|lods|cmps|scas)[bwdq]|emms|v?(ld|st)mxcsr"
    # Vector instructions with nothing implied. Not here: maskmov, gathers, pcmpistr and its like, fxsave and xsave.
    r"|v?(add|sub|mul|div|sqrt|min|max|andn?|x?or|cmp\w*|hadd|hsub|addsub|round|rcp|rsqrt|blendv?|shuf|unpck[lh]|dp|test)(p|s)[sd]|v?u?comis[sd]|v?cvt\w+"
    r"|v?mov(d|q|[au]p[sd]|dq[au]|s[sd]|[lh]p[sd]|lhps|hlps|s[lh]dup|ddup|nt\w+|mskp[sd]|q2dq|dq2q)|v?lddqu|v?insertps|v?extractps"
    r"|v?p(add|sub|mul|madd|cmpeq|cmpgt|max|min|avg|sad|abs|sign|hadd|hsub|and|or|xor|sll|srl|sra|shuf|unpck|ack|blend|insr|extr|mov|test|align|broadcast|erm)\w*"
    r"|v(broadcast|insert|extract|perm|zero|fn?m(add|sub))\w*")
UNDERSTOOD_X87 = lift.X87_OPS | {"fldcw", "fnstcw", "fstcw"}
# These replace all of a 4 or 8 byte general register, or all of a vector register, whatever it held before.
REPLACES = re.compile(
    r"mov|movabs|movzx|movsx|movsxd|lea|pop|xor|movd|movq|popcnt|tzcnt|lzcnt|movmskp[sd]|pmovmskb|cvtt?s[sd]2si|pextr[dq]|extractps"
    r"|vmov[dq]|vmovmskp[sd]|vpmovmskb|vcvtt?s[sd]2si|vpextr[dq]|vextractps")
Key = tuple[int, frozenset[str]]


class SafeLifter(liftfn.FnLifter):
    def __init__(self, img: Any, places: Any = None, known: "dict[int, facts.Facts] | None" = None) -> None:
        super().__init__(img, places)
        self.facts: dict[int, facts.Facts] = known if known is not None else {}
        self.stats = {"functions": 0, "with_handlers": 0, "address_gets_out": 0, "frame_accesses": 0, "private": 0}
        # (function, registers holding a stack address on entry) -> (gets out, registers holding one on return)
        self.answers: dict[Key, tuple[bool, frozenset[str]]] = {}
        self.askers: dict[Key, set[Key]] = {}
        self.waiting: list[Key] = []
        self.codes: dict[int, Code] = {}

    def private_insns(self, code: Code, eh: bool) -> set[int]:
        self.stats["functions"] += 1
        if eh:
            self.stats["with_handlers"] += 1
            return set()
        frame = self.certain(code)
        self.stats["frame_accesses"] += len(frame)
        if self.frame_gets_out(code):
            self.stats["address_gets_out"] += 1
            return set()
        self.stats["private"] += len(frame)
        return frame

    # --- may any register that could hold a stack address let it out? ---
    def frame_gets_out(self, code: Code) -> bool:
        for i in code.by.values():
            if i.mnemonic == "call" and i.operands[0].type == X.X86_OP_IMM and self.fact(i.operands[0].imm).publishes:
                return True
        me: Key = (0, frozenset(("this function",)))  # asked with its own instructions; what it returns dies with the frame
        return self.decide(code, frozenset(("rsp",)), me)

    def decide(self, code: Code, held: frozenset[str], me: Key) -> bool:
        while True:
            out, _ = self.walk(code, held, me)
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
            new = self.walk(self.callee(target), held | {"rsp"}, key) if self.followed(target) else (True, frozenset[str]())
            old = self.answers[key]
            new = (new[0] or old[0], new[1] | old[1])
            if new != old:
                self.answers[key], grew = new, True
                self.waiting += sorted(self.askers[key], key=repr)
        return grew

    def fact(self, target: int) -> "facts.Facts":
        return self.facts.get(target - self.img.base, facts.UNKNOWN)

    def followed(self, target: int) -> bool:
        """Whether a call to this address can be followed. Not into a function with a handler, nor one with a hook."""
        rva = target - self.img.base
        return rva in self.known and not self.handler(rva) and rva not in self.hooks.functions and self.fact(target).sound

    def callee(self, target: int) -> Code:
        if target not in self.codes:
            if len(self.codes) > 1500:  # instructions are big objects
                self.codes.clear()
            self.codes[target] = self.code_of(target - self.img.base)
        return self.codes[target]

    def ask(self, key: Key, asker: Key) -> tuple[bool, frozenset[str]]:
        if key not in self.answers:
            self.answers[key] = (False, frozenset())  # the least answer; settle() raises it as far as it must go
            self.askers[key] = set()
            self.waiting.append(key)
        self.askers[key].add(asker)
        return self.answers[key]

    def walk(self, code: Code, held0: frozenset[str], me: Key) -> tuple[bool, frozenset[str]]:
        """Whether an address gets out, and which registers may hold one when the function returns."""
        state, work, returned = {code.start: held0}, [code.start], frozenset[str]()
        while work:
            a = work.pop()
            i, held = code.by[a], state[a]
            out, back = self.flow_of(i, held, code, me)
            if out is None:
                return True, frozenset()
            returned |= back - {"rsp"}
            if i.mnemonic != "jmp" and bare(i) not in JUMPS and code.leaves(i) and out - {"rsp"}:  # runs on into another function
                return True, frozenset()
            for t in code.after(i):
                new = out | state.get(t, frozenset())
                if new != state.get(t):
                    state[t] = new
                    work.append(t)
        return False, returned

    def flow_of(self, i: Any, held: frozenset[str], code: Code, me: Key) -> tuple[frozenset[str] | None, frozenset[str]]:
        """Registers that may hold a stack address afterwards (None when one got out), and those handed to the caller."""
        m, ops, nothing = bare(i), i.operands, frozenset[str]()
        if m in ("ret", "retn"):
            return held, held
        if m == "call" or m in JUMPS:
            direct = ops[0].type == X.X86_OP_IMM
            if m != "call" and not code.leaves(i):
                return held, nothing
            passed = held - {"rsp"}
            if m == "call" and direct and self.followed(ops[0].imm):
                if passed & KEPT & self.fact(ops[0].imm).inherits:
                    return None, nothing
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
        if not UNDERSTOOD.fullmatch(m) and m not in UNDERSTOOD_X87:
            return held if held <= {"rsp"} else None
        if m == "leave":  # rbp comes back from memory, where no address was allowed to go
            return (held - {"rbp"}) | ({"rsp"} & held)
        reads, writes = i.regs_access()
        wrote = {g[0] for g in map(gpr, writes) if g}
        read = {g[0] for g in map(gpr, reads) if g}
        address = {gpr(r)[0] for op in ops if op.type == X.X86_OP_MEM for r in (op.mem.base, op.mem.index) if r and gpr(r)}
        data = {gpr(op.reg)[0] for op in ops if op.type == reg and gpr(op.reg)}
        stays = {r for r in held if not self.replaced(i, m, r)}
        if m == "lea":
            return frozenset((held - wrote) | stays | (wrote if address & held else set()))
        sources = (read - address | read & data) & held
        if len(ops) == 1 and m in ("mul", "imul", "div", "idiv"):  # rax and rdx go in, also when one of them is the address
            sources = read & held
        if m in ("mov", "movzx", "movsxd", "movabs") and ops[0].type == reg:
            sources = {gpr(ops[1].reg)[0]} & held if ops[1].type == reg and gpr(ops[1].reg) else set()
        if m == "xor" and len(ops) == 2 and ops[0].type == ops[1].type == reg and ops[0].reg == ops[1].reg:
            sources = set()
        if m in ("push", "pop"):  # rsp itself is only the place, unless it is the operand
            sources = {gpr(op.reg)[0] for op in ops if m == "push" and op.type == reg and gpr(op.reg)} & held
        if liftfn.REP_STR.get(m) and not any(op.type == reg and not gpr(op.reg) for op in ops):
            if sources & {"rax"} and m[:4] == "stos":
                return None
            return frozenset((held - (wrote - {"rsi", "rdi"})) | stays)  # rsi and rdi move along, still in the frame
        if sources:
            # Allowed only when the result can go nowhere but general registers.
            memory = [k for k, op in enumerate(ops) if op.type == X.X86_OP_MEM]
            if m == "push" or 0 in memory or memory and m.startswith(("xchg", "xadd", "cmpxchg")):
                return None
            if any(op.type == reg and not gpr(op.reg) for op in ops):
                return None
        return frozenset((held - wrote) | stays | (wrote if sources else set()))

    def replaced(self, i: Any, m: str, reg: str) -> bool:
        """Whether the instruction surely replaces everything a register held."""
        wide = [g for g in map(self.lift.gpr, i.regs_access()[1]) if g and g[0] == reg]
        return reg != "rsp" and bool(wide) and all(size >= 4 for _, size in wide) and REPLACES.fullmatch(m) is not None

    # --- which accesses are certainly inside this frame? ---
    def certain(self, code: Code) -> set[int]:
        state: dict[int, frozenset[str]] = {code.start: frozenset(("rsp",))}  # "rbx" = stack pointer, "#rax" = 32-bit number
        work, found = [code.start], {}
        while work:
            a = work.pop()
            i, known = code.by[a], state[a]
            found[a], out = self.exact(i, known)
            for t in code.after(i):
                new = out if t not in state else state[t] & out
                if new != state.get(t):
                    state[t] = new
                    work.append(t)
        return {a for a, yes in found.items() if yes}

    def exact(self, i: Any, known: frozenset[str]) -> tuple[bool, frozenset[str]]:
        m, ops, lf = bare(i), i.operands, self.lift

        def inside(op: Any) -> bool:
            b, x = lift.R64.get(op.mem.base), op.mem.index
            return not op.mem.segment and b in known and (not x or x in lift.R64 and "#" + lift.R64[x] in known)

        memory = [op for op in ops if op.type == X.X86_OP_MEM]
        hit = bool(memory) and m not in ("lea", "nop") and all(map(inside, memory)) and not liftfn.REP_STR.get(m)
        if m == "call":
            return hit, frozenset(k for k in known if k.lstrip("#") not in VOLATILE)
        wrote = {g[0] for g in map(lf.gpr, i.regs_access()[1]) if g}
        out = {k for k in known if k.lstrip("#") not in wrote} | {"rsp"}
        if ops and ops[0].type == X.X86_OP_REG and lf.gpr(ops[0].reg) and wrote:
            name, size = lf.gpr(ops[0].reg)
            src = ops[1] if len(ops) > 1 else None
            same = src is not None and src.type == X.X86_OP_REG and lift.R64.get(src.reg)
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
