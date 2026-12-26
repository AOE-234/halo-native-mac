"""Functions that handle exceptions or call setjmp (docs/plan.md, 1.2; crates/hn-eh does the rest while the game runs).

survey() reads the tables Windows' handlers would read and says, for each such function, where it can go on after a catch,
an __except or a longjmp. Those places become ways into the function. Clean-up and catch code are functions of their own.

The C of such a function is C++, because only C++ can stop an exception on its way:

    for (;;) {
        try { ...the function... }          // as in every other function, but for one record that says it is open
        catch (hn_unwind &) {}              // left at once: no game code ever runs inside a C++ catch
        hn_eh_land(...);                    // runs clean-up code and throws on, or comes back: then the function goes on
    }

Nothing is stored for a call: the return address on the game's own stack says where the function is.
"""
import bisect
import dataclasses
import re
import struct
from typing import Any

import facts
from capstone import x86_const as X

CXX, SEH, JUMP = 1, 2, 3  # hn_eh.h: tables of __CxxFrameHandler3, tables of __C_specific_handler, only setjmp
MAGIC = (0x19930520, 0x19930521, 0x19930522)
SETJMP = frozenset(["_setjmp", "setjmp", "_setjmpex", "__intrinsic_setjmp", "__intrinsic_setjmpex"])
FRAME_REGISTER = ("rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15")
MOST = 4096  # entries in one table of a function
PLACE = "_rs=c->rsp;"  # liftfn.call writes this right after it has pushed the return address


@dataclasses.dataclass
class Function:
    kind: int
    info: int  # offset of its table
    below: int  # bytes from the entry stack pointer down to the stack pointer after the prologue
    frame: int  # the same, down to what Windows calls the frame
    register: str = ""  # frame pointer
    pointer: int = 0  # where the frame pointer points, counted from the entry stack pointer
    moves: bool = False  # the stack pointer moves in the body, so every call notes where it is
    funclet: bool = False  # clean-up or catch code: works on the frame of another function
    catches: bool = False  # has catch code. That may go on nowhere, when it always throws
    resume: set[int] = dataclasses.field(default_factory=set)  # offsets it can go on at


@dataclasses.dataclass
class Survey:
    functions: dict[int, Function] = dataclasses.field(default_factory=dict)
    code: set[int] = dataclasses.field(default_factory=set)  # functions that only the tables name

    def count(self) -> dict[str, int]:
        kinds = [f.kind for f in self.functions.values()]
        return {"cxx": kinds.count(CXX), "seh": kinds.count(SEH), "setjmp": kinds.count(JUMP), "from_tables": len(self.code),
                "ways_back": sum(len(f.resume) for f in self.functions.values())}


def survey(lf: Any) -> Survey:
    img, out = lf.img, Survey()
    unwind = {b: u for b, _, u in img.runtime_functions()}
    spans = sorted((b, e, f["start"]) for f in lf.by_start.values() for b, e in ((f["start"], f["end"]), *f["chunks"]))

    def owner(rva: int) -> int | None:
        k = bisect.bisect_right(spans, (rva, 1 << 60, 0)) - 1
        return spans[k][2] if k >= 0 and rva < spans[k][1] else None

    parts: dict[int, set[int]] = {}  # table -> clean-up and catch code
    catches: dict[int, set[int]] = {}
    for rva, f in sorted(lf.by_start.items()):
        if not lf.handler(rva):
            continue
        data = f["unwind"]["hdata"]
        made = prologue(img, unwind[rva])
        info = img.u32(data)
        if 0 < info < img.size - 40 and img.u32(info) & 0x1FFFFFFF in MAGIC:
            made.kind, made.info = CXX, info
            if info not in parts:
                catches[info], cleanup = cxx_code(img, info)
                parts[info] = catches[info] | cleanup
                out.code |= parts[info]
            made.funclet, made.catches = rva in parts[info], bool(catches[info])
        else:
            made.kind, made.info = SEH, data
            code, ways = seh_code(img, data, rva, owner)
            out.code |= code
            made.resume |= ways
        out.functions[rva] = made
    out.code |= thrown_code(img)
    lf.known |= out.code
    for info, starts in sorted(catches.items()):
        for start in sorted(starts):
            for i in lf.code_of(start).by.values():  # it hands back, in rax, where to go on
                if i.mnemonic == "lea" and i.operands[1].mem.base == X.X86_REG_RIP:
                    to = i.address + i.size + i.operands[1].mem.disp - img.base
                    who = owner(to)
                    if who is not None and who != to and who in out.functions and out.functions[who].info == info:
                        out.functions[who].resume.add(to)
    for back in setjmp_calls(lf, owner):
        rva = owner(back)
        if rva is None:
            raise SystemExit(f"{img.name}: setjmp is called at {back:#x}, outside every function")
        out.functions.setdefault(rva, prologue(img, unwind[rva])).resume.add(back)
    for rva, f in out.functions.items():
        if f.register:  # only a function with a frame pointer may move its stack pointer
            code = lf.code_of(rva)
            at = facts.offsets(code, lf)
            f.moves = any(i.mnemonic == "call" and at.get(a, {}).get("rsp") is None for a, i in code.by.items())
    return out


def prologue(img: Any, at: int) -> Function:
    _, _, count, fp = struct.unpack_from("<BBBB", img.mem, at)
    codes = struct.unpack_from(f"<{count}H", img.mem, at + 4)
    steps, k = [], 0
    while k < count:
        op, more = codes[k] >> 8 & 15, codes[k] >> 12
        size = {0: 1, 1: 3 if more else 2, 2: 1, 3: 1, 4: 2, 5: 3, 8: 2, 9: 3}.get(op)
        if size is None:
            raise SystemExit(f"{img.name}: unwind data at {at:#x} has step {op}")
        big = codes[k + 1] * 8 if op == 1 and not more else codes[k + 1] | codes[k + 2] << 16 if op == 1 else 0
        steps.append((op, {0: 8, 1: big, 2: more * 8 + 8}.get(op, 0)))
        k += size
    below, frame = 0, None
    for op, size in reversed(steps):  # they are listed last first
        below += size
        if op == 3:
            frame = below
    out = Function(JUMP, 0, below, below if frame is None else frame)
    if frame is not None:
        out.register, out.pointer = FRAME_REGISTER[fp & 15], 16 * (fp >> 4) - frame
    return out


def cxx_code(img: Any, info: int) -> tuple[set[int], set[int]]:
    """Catch code and clean-up code of one description."""
    _, states, unwinds, tries, blocks = struct.unpack_from("<IiIiI", img.mem, info)
    if not (0 <= states < MOST and 0 <= tries < MOST):
        raise SystemExit(f"{img.name}: the exception description at {info:#x} makes no sense")
    cleanup = {img.u32(unwinds + 8 * k + 4) for k in range(states)} - {0}
    catches = set()
    for k in range(tries):
        count, handlers = struct.unpack_from("<iI", img.mem, blocks + 20 * k + 12)
        catches |= {img.u32(handlers + 20 * j + 12) for j in range(count)}
    for c in cleanup | catches:
        if not img.in_text(img.base + c):
            raise SystemExit(f"{img.name}: the exception description at {info:#x} names {c:#x}, which is not code")
    return catches, cleanup


def seh_code(img: Any, at: int, rva: int, owner: Any) -> tuple[set[int], set[int]]:
    """Filters and __finally code, and the places behind __except."""
    code, ways, count = set(), set(), img.u32(at)
    for k in range(count if 0 < count < MOST else 0):
        begin, end, handler, onward = struct.unpack_from("<IIII", img.mem, at + 4 + 16 * k)
        if owner(begin) != rva or end <= begin or onward and owner(onward) != rva or handler > 1 and not img.in_text(img.base + handler):
            raise SystemExit(f"{img.name}: {rva:#x} has a handler whose table at {at:#x} is not known")
        code |= {handler} - {0, 1}
        ways |= {onward} - {0}
    if not 0 < count < MOST:
        raise SystemExit(f"{img.name}: {rva:#x} has a handler whose table at {at:#x} is not known")
    return code, ways


def thrown_code(img: Any) -> set[int]:
    """Destructors and copy constructors of thrown objects. Only the ThrowInfo handed to _CxxThrowException names them, so
    every address the code takes is looked at. One that fits by chance costs a function too many, never a wrong one."""
    low, high = img.text[1], img.text[1] + img.text[2]
    text, size = bytes(img.mem[low:high]), img.size
    places = {m.start() + low + 7 + struct.unpack("<i", m[1])[0] for m in re.finditer(rb"(?=[\x48\x4c]\x8d[\x05\x0d\x15\x1d\x25\x2d\x35\x3d](....))", text, re.DOTALL)}
    out: set[int] = set()

    def code(rva: int) -> bool:
        return not rva or low <= rva < high

    for at in sorted(places):
        if at & 3 or not 0 < at <= size - 16 or not img.is_ro(at):
            continue
        flags, destructor, compat, kinds = struct.unpack_from("<IIII", img.mem, at)
        if flags > 0x1F or not code(destructor) or compat or kinds & 3 or not 0 < kinds <= size - 8:
            continue
        count = img.u32(kinds)
        if not 0 < count <= 64 or kinds + 4 + 4 * count > size:
            continue
        copies = {destructor}
        for kind in struct.unpack_from(f"<{count}I", img.mem, kinds + 4):
            name = img.u32(kind + 4) if not kind & 3 and 0 < kind <= size - 28 else 0
            if not 0 < name <= size - 24 or img.mem[name + 16] != ord(".") or not code(copy := img.u32(kind + 24)):
                break
            copies.add(copy)
        else:
            out |= copies - {0}
    return out


def setjmp_calls(lf: Any, owner: Any) -> list[int]:
    """Where the calls of setjmp come back to, also of those that go through a jump to the import."""
    img = lf.img
    slots = {a for a, (_, name) in img.imports.items() if name in SETJMP}
    if not slots:
        return []
    low, high = img.text[1], img.text[1] + img.text[2]
    text = bytes(img.mem[low:high])

    def leading_to(pattern: bytes, size: int, targets: set[int]) -> list[tuple[int, int]]:
        return [(m.start() + low, m.start() + low + size) for m in re.finditer(pattern, text, re.DOTALL)
                if m.start() + low + size + struct.unpack("<i", m[1])[0] in targets]

    direct = leading_to(rb"(?=\xff\x15(....))", 6, {s - img.base for s in slots})
    doors = {a for a, _ in leading_to(rb"(?=\xff\x25(....))", 6, {s - img.base for s in slots})}
    found = direct + leading_to(rb"(?=\xe8(....))", 5, doors)
    # The same bytes can also be a part of something else.
    return sorted(back for at, back in found if (f := owner(at)) is not None and img.base + at in lf.code_of(f).by)


# --- the C++ ---
def marked(lines: list[str], f: Function, base: int) -> list[str]:
    """Adds the ways in, and where the stack pointer moves, where it is at every call."""
    if f.moves:
        lines = [x.replace(PLACE, PLACE + "e_.rsp=c->rsp+8;") for x in lines]
    if not f.resume and not f.catches:
        return lines
    ways = "".join(f"case 0x{base + r:x}ULL:goto L_{base + r:x};" for r in sorted(f.resume)) or "default:break;"
    return [lines[0], f"if(e_.resume){{switch(e_.resume){{{ways}}}hn_eh_lost(&e_);}}", *lines[1:]]


def wrapped(body: str, tails: list[str], f: Function, start: int, base: int, vectors: list[int], registers: tuple[str, ...]) -> str:
    """The function around its body. tails: the ways it leaves by jumping to another function. The record is closed first."""
    frame = "_g_rdx" if f.funclet else f"_g_rsp-{f.frame}"
    head = f"static const hn_eh_function E_={{0x{base:x}ULL,0x{start:x},0x{f.info:x},{f.kind},{int(f.funclet)}}};EH_OPEN(E_,_g_rsp-{f.below},{frame});"
    if tails:
        head += "uint64_t t_=0;(void)t_;"
    keep = "".join(f"c->{g}=_g_{g};" for g in registers) + "".join(f"c->xmm[{n}]=_x_{n};" for n in vectors if n > 5)
    again = "".join(f"_g_{g}=c->{g};" for g in registers) + "".join(f"_x_{n}=c->xmm[{n}];" for n in vectors if n > 5) + "_g_rsp=e_.rsp;"
    if f.resume or f.catches:
        head += "EH_KEEP_VECTORS;"
        way_in, after = "EH_GO_ON;", again
    else:
        way_in, after = "", "hn_eh_lost(&e_);"
    out = f"{head}\nfor(;;){{hn_eh_flight*o_;try{{{way_in}\n{body}\n}}catch(hn_unwind&u_){{o_=u_.flight;}}\n{keep}hn_eh_land(&e_,(hn_guest_ctx*)c,o_);{after}}}"
    return out + "".join(f"\nT_{k}:{{EH_CLOSE;{t}}}" for k, t in enumerate(tails))
