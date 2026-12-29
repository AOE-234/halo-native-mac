"""One function of Intel code as C.

From decanter's recomp/liftfn.py (d248e55, MIT). What changed: flow.py finds the instructions and the targets of computed
jumps; no setjmp around functions with handlers (eh.py takes those); import calls use per-slot atomic caches (y0_imp_*) and
indirect calls use per-image inline direct tables (y0_direct_*); the referee's hooks.

The text goes through these steps, and each works on what the one before wrote:
  body()         one line or a few per instruction, every register in the register block `c`
  frames.py      decides which stack frames become C variables
  registers.py   registers become C variables and arguments; loops and function starts look whether another thread wants a turn
"""
import re
from typing import Any

import eh
import facts
import hooks
import idle
import lift
import slots
from capstone import x86_const as X
from flow import ENDS, JUMPS, Code, Flow, bare

CC, Lifter, Unsupported = lift.CC, lift.Lifter, lift.Unsupported
JCC = {"je": "e", "jz": "e", "jne": "ne", "jnz": "ne", "ja": "a", "jae": "ae", "jb": "b", "jbe": "be", "jg": "g", "jge": "ge",
       "jl": "l", "jle": "le", "js": "s", "jns": "ns", "jo": "o", "jno": "no", "jp": "p", "jnp": "np"}
REP_STR = {f"{op}{w}": n for op in ("movs", "stos", "lods", "cmps", "scas") for w, n in (("b", 1), ("w", 2), ("d", 4), ("q", 8))}
PLAIN_MARK = re.compile(r"Y0_(LD|ST)\((\w+),\(@P@")
ALL6 = ("CF", "PF", "AF", "ZF", "SF", "OF")
CC_READS = {"o": "OF", "no": "OF", "b": "CF", "c": "CF", "nae": "CF", "ae": "CF", "nb": "CF", "nc": "CF", "e": "ZF", "z": "ZF", "ne": "ZF",
            "nz": "ZF", "be": "CF ZF", "na": "CF ZF", "a": "CF ZF", "nbe": "CF ZF", "s": "SF", "ns": "SF", "p": "PF", "pe": "PF", "np": "PF",
            "po": "PF", "l": "SF OF", "nge": "SF OF", "ge": "SF OF", "nl": "SF OF", "le": "ZF SF OF", "ng": "ZF SF OF", "g": "ZF SF OF", "nle": "ZF SF OF"}
# Of the instructions on vector registers only these touch the status flags. Capstone 5.0.9 says so of cmpps and its like too.
VECTOR_FLAGS = re.compile(r"v?u?comis[sd]|v?ptest|vtestp[sd]|v?pcmp[ei]str[im]")
VECTORS = frozenset((*lift.XMM, *lift.YMM, *lift.MMX))
DEAD_OK = frozenset(["add", "sub", "and", "or", "xor", "cmp", "test", "adc", "sbb", "inc", "dec", "neg"])
SETJMP = eh.SETJMP | {"RtlUnwindEx"}

GS_HANDLER_CHECK = re.compile(rb"\x48\x83\xEC\x28\x4D\x8B\x41\x38\x48\x8B\xCA\x49\x8B\xD1\xE8....\xB8\x01\x00\x00\x00\x48\x83\xC4\x28\xC3", re.DOTALL)


class FnLifter:
    def __init__(self, img: Any, places: "hooks.Hooks | None" = None) -> None:
        self.img = img
        self.lift = Lifter(img)
        self.flow = Flow(img, self.lift.md, self.lift.gpr)
        self.hooks = places or hooks.Hooks()
        self.known: set[int] = set()  # offsets of all functions
        self.keep_flags = False  # the referee's snippets are asked for every flag at the end; Windows' rules promise none
        self.eh = eh.Survey()  # functions with handlers, from engine.py
        self.idle = idle.places(img)  # jumps of a loop that has nothing to do
        self.twins: dict[int, Any] = {}  # functions with a second form for large groups, from coop.py
        self.by_start: dict[int, Any] = {}
        self.listed(img.functions()[0])

    def listed(self, functions: list[Any]) -> None:
        self.by_start = {f["start"]: f for f in functions}
        self.known |= self.by_start.keys()

    def name(self, rva: int) -> str:
        return f"{rva + self.img.name_off:x}"

    def code_of(self, rva: int) -> Code:
        """The instructions of the function that starts here."""
        f = self.by_start.get(rva)
        base = self.img.base
        ranges = [(f["start"], f["end"]), *f["chunks"]] if f else None
        self.flow.ways_back = self.ways_back(rva)
        return self.flow.explore(base + rva, ranges, self.known, sorted(self.flow.ways_back))

    def ways_back(self, rva: int) -> dict[int, dict[str, int]]:
        """Where a function goes on after a catch, and there the distance of its stack and frame pointer from the entry stack pointer."""
        f = self.eh.functions.get(rva)
        if f is None:
            return {}
        known = ({f.register: f.pointer} if f.register else {}) | ({} if f.moves else {"rsp": -f.below})
        return {self.img.base + r: dict(known) for r in f.resume}

    def handler(self, rva: int) -> int:
        """The function that handles exceptions in this one, or 0. __GSHandlerCheck only looks at a stack cookie and always
        lets the exception pass, so it does not count."""
        f = self.by_start.get(rva)
        h = f["unwind"]["handler"] if f and f["unwind"]["flags"] & 3 else 0
        return 0 if h and GS_HANDLER_CHECK.match(self.img.code(self.img.base + h, 40)) else h

    def calls_setjmp(self, code: Code) -> bool:
        return any(i.mnemonic in ("call", "jmp") and self.slot(i) is not None and self.img.imports.get(self.slot(i), ("", ""))[1] in SETJMP
                   for i in code.by.values())

    def slot(self, i: Any) -> int | None:
        """The fixed address a call or jump takes its target from."""
        op = i.operands[0]
        return i.address + i.size + op.mem.disp if op.type == X.X86_OP_MEM and op.mem.base == X.X86_REG_RIP else None

    # --- string instructions ---
    def str_op(self, insn: Any) -> tuple[str, str]:
        return bare(insn), "rep" if 0xF3 in insn.prefix else "repne" if 0xF2 in insn.prefix else ""

    def lift_string(self, m: str, w: int, rep: str) -> str:
        ut = {1: "uint8_t", 2: "uint16_t", 4: "uint32_t", 8: "uint64_t"}[w]
        step = f"(c->rflags&Y0_DF?-{w}:{w})"
        a = {1: "(c->rax&0xff)", 2: "(c->rax&0xffff)", 4: "(c->rax&0xffffffff)", 8: "c->rax"}[w]
        stop = ""
        if m.startswith("movs"):
            if rep == "rep":
                fast = (
                    f"uint64_t _bytes=_n*{w}ULL;"
                    f"if(__builtin_expect(c->rdi-c->rsi>=_bytes&&c->rsi-c->rdi>=_bytes,1))memcpy((void*)c->rdi,(const void*)c->rsi,_bytes);"
                    f"else for(uint64_t _i=0;_i<_n;_i++)Y0_ST({ut},c->rdi+_i*{w}ULL,Y0_LD({ut},c->rsi+_i*{w}ULL));"
                    f"c->rsi+=_bytes;c->rdi+=_bytes;c->rcx=0;"
                )
                guard = (
                    f"if(__builtin_expect(_n<=(~0ULL/{w}ULL),1)){{{fast}}}"
                    f"else while(c->rcx){{Y0_ST({ut},c->rdi,Y0_LD({ut},c->rsi));c->rsi+={w};c->rdi+={w};c->rcx--;}}"
                    if w > 1
                    else fast
                )
                return (
                    f"if(__builtin_expect(!(c->rflags&Y0_DF),1)){{uint64_t _n=c->rcx;if(_n){{{guard}}}}}"
                    f"else while(c->rcx){{Y0_ST({ut},c->rdi,Y0_LD({ut},c->rsi));c->rsi-={w};c->rdi-={w};c->rcx--;}}"
                )
            body = f"Y0_ST({ut},c->rdi,Y0_LD({ut},c->rsi));c->rsi+={step};c->rdi+={step};"
        elif m.startswith("stos"):
            if rep == "rep":
                fill = (
                    "memset((void*)c->rdi,(int)(c->rax&0xff),_n);"
                    if w == 1
                    else f"{{{ut} _v=({ut}){a};if(!_v)memset((void*)c->rdi,0,_n*{w}ULL);else for(uint64_t _i=0;_i<_n;_i++)Y0_ST({ut},c->rdi+_i*{w}ULL,_v);}}"
                )
                fast = f"{fill}c->rdi+=_n*{w}ULL;c->rcx=0;"
                guard = (
                    f"if(__builtin_expect(_n<=(~0ULL/{w}ULL),1)){{{fast}}}"
                    f"else while(c->rcx){{Y0_ST({ut},c->rdi,{a});c->rdi+={w};c->rcx--;}}"
                    if w > 1
                    else fast
                )
                return (
                    f"if(__builtin_expect(!(c->rflags&Y0_DF),1)){{uint64_t _n=c->rcx;if(_n){{{guard}}}}}"
                    f"else while(c->rcx){{Y0_ST({ut},c->rdi,{a});c->rdi-={w};c->rcx--;}}"
                )
            body = f"Y0_ST({ut},c->rdi,{a});c->rdi+={step};"
        elif m.startswith("lods"):
            reg = {1: X.X86_REG_AL, 2: X.X86_REG_AX, 4: X.X86_REG_EAX, 8: X.X86_REG_RAX}[w]
            body = f"{{{ut} _v=Y0_LD({ut},c->rsi);c->rsi+={step};{self.lift.wr_reg(reg, '_v')}}}"
        else:
            if m.startswith("scas"):
                body = self.lift.flags_sub(a, f"Y0_LD({ut},c->rdi)", w) + f"c->rdi+={step};"
            else:
                body = self.lift.flags_sub(f"Y0_LD({ut},c->rsi)", f"Y0_LD({ut},c->rdi)", w) + f"c->rsi+={step};c->rdi+={step};"
            stop = "if(!(c->rflags&Y0_ZF))break;" if rep == "rep" else "if(c->rflags&Y0_ZF)break;"
        return f"while(c->rcx){{{body}c->rcx--;{stop}}}" if rep else body

    # --- which status flags are read later? ---
    def flag_sets(self, i: Any) -> tuple[set[str], set[str]]:
        e, m = i.eflags, bare(i)
        if m.startswith("prefetch") or not VECTOR_FLAGS.fullmatch(m) and any(o.type == X.X86_OP_REG and o.reg in VECTORS for o in i.operands):
            return set(), set()
        w = {f for f in ALL6 if e & (getattr(X, "X86_EFLAGS_MODIFY_" + f) | getattr(X, "X86_EFLAGS_RESET_" + f)
                                    | getattr(X, "X86_EFLAGS_UNDEFINED_" + f) | getattr(X, "X86_EFLAGS_SET_" + f, 0))}
        r = {f for f in ALL6 if e & getattr(X, "X86_EFLAGS_TEST_" + f)}
        if m.startswith("f"):
            w, r = (set(ALL6) if m in ("fcomi", "fcomip", "fucomi", "fucomip", "fcompi", "fucompi") else set()), set()
        if m in ("test", "cmp"):
            w = set(ALL6)  # capstone forgets it for `test memory, register`
        if m in ("adcx", "adox"):
            w = r = {"CF" if m == "adcx" else "OF"}
        if m in ("shl", "sal", "shr", "sar", "rol", "ror", "rcl", "rcr", "shld", "shrd") and len(i.operands) >= 2 and i.operands[-1].type != X.X86_OP_IMM:
            w = set()  # by 0, they keep the flags: no reason to call the old ones used or gone
        if m in ("adc", "sbb", "rcl", "rcr"):
            r.add("CF")
        elif m in ("loope", "loopne"):
            r.add("ZF")
        elif m in ("pushf", "pushfq", "pushfd", "lahf") or m.startswith("fcmov"):
            r |= set(ALL6)
        else:
            for pre in ("cmov", "set", "j"):
                if m.startswith(pre) and m[len(pre):] in CC_READS:
                    r = set(CC_READS[m[len(pre):]].split())
        if self.str_op(i)[1]:  # with a count of 0 nothing is compared
            w = set()
        return w, r

    def flag_liveness(self, code: Code) -> tuple[set[int], dict[int, set[str]]]:
        """Instructions whose flags nobody reads, and the flags read later after each instruction. By Windows' rules no
        flag passes a call or a return."""
        bit = {f: 1 << k for k, f in enumerate(ALL6)}
        insns = code.insns
        at = {i.address: k for k, i in enumerate(insns)}
        writes, reads, ways = [], [], []
        for i in insns:
            w, r = self.flag_sets(i)
            writes.append(sum(bit[f] for f in w))
            reads.append(sum(bit[f] for f in r))
            ways.append([at[t] for t in code.after(i)])
        out, into = [0] * len(insns), [0] * len(insns)
        changed = True
        while changed:
            changed = False
            for k in range(len(insns) - 1, -1, -1):
                o = 63 if self.keep_flags and not ways[k] else 0
                for t in ways[k]:
                    o |= into[t]
                v = 0 if insns[k].mnemonic == "call" else o & ~writes[k] | reads[k]
                if o != out[k] or v != into[k]:
                    out[k], into[k], changed = o, v, True
        dead = {i.address for k, i in enumerate(insns) if bare(i) in DEAD_OK and writes[k] and not writes[k] & out[k]}
        self.flags_wanted = {f for f in ALL6 if into[at[code.start]] & bit[f]}
        self.flags_after_call = [i.address for k, i in enumerate(insns) if i.mnemonic == "call" and out[k]]
        return dead, {i.address: {f for f in ALL6 if out[k] & bit[f]} for k, i in enumerate(insns)}

    # --- the text ---
    def go(self, target: int) -> str:
        """Leaves this function for another, as a jump does."""
        rva = target - self.img.base
        if rva in self.known:
            return f"f_{self.name(rva)}(c);return;"
        return f"y0_dispatch(c,0x{target:x}ULL);return;"

    def body(self, name: str, code: Code, plan: "slots.Plan | None" = None) -> tuple[list[str], list[tuple[int, str, str]]]:
        """Lines of C, and the instructions there is no C for (each of those stops the game loudly, with its name).
        plan: how the stack frame goes into C variables, if it does."""
        insns, base, lf = code.insns, self.img.base, self.lift
        targets = set(code.more)
        for i in insns:
            if bare(i) in JUMPS:
                targets |= {i.operands[0].imm} if i.operands[0].type == X.X86_OP_IMM else code.cases[i.address]
        # Instructions can overlap (a jump over a lock prefix): then going on is a jump too.
        ahead = {i.address: insns[k + 1].address if k + 1 < len(insns) else 0 for k, i in enumerate(insns)}
        targets |= {i.address + i.size for i in insns if bare(i) not in ENDS and ahead[i.address] != i.address + i.size}
        dead, live_out = self.flag_liveness(code)
        lf.ro_plain, lf.local = True, plan.memory if plan else {}
        lines = [f"void f_{name}(y0_ctx* c){{"]
        if insns[0].address != code.start:
            targets.add(code.start)
            lines.append(f"goto L_{code.start:x};")
        gaps = []
        at = facts.offsets(code, self) if any(code.leaves(i) and bare(i) not in JUMPS for i in insns) else {}
        eh_fn = self.eh.functions.get(code.start - base)
        prune_ret = not (eh_fn and eh_fn.moves)
        for i in insns:
            if i.address in targets:
                lines.append(f"L_{i.address:x}:;")
            m = bare(i)
            first = len(lines)
            try:
                if m in JUMPS:
                    lines.append(self.jump(i, m, code))
                elif m == "pause":  # here and nowhere else in such a loop: see waits.py
                    lines.append("WAIT_AGAIN;")
                elif m == "call":
                    lines.append(self.call(i, prune_ret))
                elif m in REP_STR and not (m in ("movsd", "cmpsd") and any(o.type == X.X86_OP_REG for o in i.operands)):
                    lines.append(self.lift_string(m, REP_STR[m], self.str_op(i)[1]))
                else:
                    lf.dead_flags, lf.live_flags = i.address in dead, live_out[i.address]
                    try:
                        lines += lf.lift_insn(i, targets)
                    finally:
                        lf.dead_flags, lf.live_flags = False, None
            except Unsupported as ex:
                gaps.append((i.address - base, m, str(ex.what)))
                lines.append(f"y0_trap(c,0x{i.address:x}ULL,\"unsupported:{m}\");return;")
            if plan:
                lines[first:] = [slots.into_frame(x, i.address, m, plan) for x in lines[first:]]
                slots.check_stores(lines[first:], i, i.address, m, plan)
            onward = i.address + i.size
            if m not in ENDS and ahead[i.address] != onward:
                if onward in code.by:
                    lines.append(f"goto L_{onward:x};")
                elif facts.runs_away(code, i, at):
                    lines.append(f"y0_trap(c,0x{i.address:x}ULL,\"runs on after a call that does not come back\");return;")
                else:
                    lines.append(self.go(onward))
        lines.append("}")
        lf.local, lf.ro_plain = {}, False
        return [PLAIN_MARK.sub(r"Y0_\1P(\2,(", x).replace("@P@", "") for x in lines], gaps

    def jump(self, i: Any, m: str, code: Code) -> str:
        op = i.operands[0]
        if op.type != X.X86_OP_IMM:
            cases = sorted(code.cases[i.address])
            slot = self.slot(i)
            if not cases and (n := self.hooks.imports.get(slot)) is not None:
                return f"y0_hook_{n}(c,y0_import_{n});return;"
            if not cases and op.type == X.X86_OP_MEM and slot is not None and slot in self.img.imports:
                return f"y0_imp_{slot - self.img.base:x}(c);return;"
            to = f"Y0_LD(uint64_t,{self.lift.addr(op, i)})" if op.type == X.X86_OP_MEM else self.lift.rd_reg(op.reg)
            if not cases:
                return f"y0_dispatch(c,{to});return;"
            if i.address in code.tables:
                idx_reg, idx_w, entries = code.tables[i.address]
                ix_expr = f"(uint32_t)c->{idx_reg}" if idx_w == 4 else f"c->{idx_reg}"
                arms = "".join(f"case {k}:goto L_{a:x};" for k, a in enumerate(entries))
                return f"{{uint64_t _t={to};uint64_t _ix={ix_expr};if(__builtin_expect(_ix<{len(entries)}ULL,1)){{switch((uint32_t)_ix){{{arms}}}}}y0_dispatch(c,_t);return;}}"
            return f"{{uint64_t _t={to};switch(_t){{{''.join(f'case 0x{a:x}ULL:goto L_{a:x};' for a in cases)}default:y0_dispatch(c,_t);return;}}}}"
        to = f"goto L_{op.imm:x};" if op.imm in code.by else self.go(op.imm)
        if m == "jmp":
            return to
        if m in ("jrcxz", "jecxz", "jcxz"):
            reg = {"jrcxz": "c->rcx", "jecxz": "(c->rcx&0xffffffff)", "jcxz": "(c->rcx&0xffff)"}[m]
            return f"if(!({reg})){{{to}}}"
        if m in ("loop", "loope", "loopne"):
            also = {"loop": "", "loope": "&&(c->rflags&Y0_ZF)", "loopne": "&&!(c->rflags&Y0_ZF)"}[m]
            return f"c->rcx--;if(c->rcx{also}){{{to}}}"
        if i.address - self.img.base in self.idle:
            to = f"WAIT_AGAIN;{to}"
        return f"{{uint64_t F=c->rflags;if({CC[JCC[m]]}){{{to}}}}}"

    def call(self, i: Any, prune_ret: bool = True) -> str:
        op, back = i.operands[0], i.address + i.size
        push = f"c->rsp-=8;Y0_ST(uint64_t,c->rsp,0x{back:x}ULL);_rs=c->rsp;"
        check = f"Y0_RETCHECK(c,_rs,0x{back:x}ULL);"
        if op.type == X.X86_OP_IMM:
            rva = op.imm - self.img.base
            to = f"f_{self.name(rva)}" if rva in self.known else None
            n = self.hooks.calls.get(i.address - self.img.base)
            if n is not None:
                return f"{{uint64_t _rs;{push}y0_hook_{n}(c,{to});{check}}}"
            if prune_ret and to and rva not in self.hooks.functions:
                f = getattr(self, "facts", {}).get(rva)
                if f is not None and f.keeps_return and not f.custom and f.sound:
                    return f"{{c->rsp-=8;Y0_ST(uint64_t,c->rsp,0x{back:x}ULL);{to}(c);}}"
            return f"{{uint64_t _rs;{push}{f'{to}(c);' if to else f'y0_dispatch(c,0x{op.imm:x}ULL);'}{check}}}"
        slot = self.slot(i)
        n = self.hooks.imports.get(slot)
        if n is not None:
            return f"{{uint64_t _rs;{push}y0_hook_{n}(c,y0_import_{n});{check}}}"
        if op.type == X.X86_OP_MEM and slot is not None and slot in self.img.imports:
            return f"{{uint64_t _rs;{push}y0_imp_{slot - self.img.base:x}(c);{check}}}"
        to = self.lift.rd_reg(op.reg) if op.type == X.X86_OP_REG else f"Y0_LD(uint64_t,{self.lift.addr(op, i)})"
        return f"{{uint64_t _ct={to};uint64_t _rs;{push}y0_dispatch(c,_ct);{check}}}"
