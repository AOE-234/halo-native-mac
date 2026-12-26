"""Turns one real instruction into a small function that can be called and returned from, and makes inputs for it."""

import random
import struct
from dataclasses import dataclass, field
from typing import Any

from . import intel
from .forms import PRIVILEGED, is_jump, whole
from .reference import GPR, STOP, WORD, Case, Region, X, decode, is_vex

BASE = 0x5A00_0000_0000  # the plan's range for images and game memory
CODE = BASE + 0x1000
SLOT = 64
SCRATCH, SCRATCH_SIZE = BASE + 0x1000_0000, 0x8000
STACK, STACK_SIZE = BASE + 0x2000_0000, 0x8000
GS, GS_SIZE = BASE + 0x3000_0000, 0x4000
MIDDLE = STACK + STACK_SIZE // 2
HELPER = bytes.fromhex("488d447001c3")  # lea rax, [rax+rsi*2+1]; ret
STEP = bytes.fromhex("488d4001")  # lea rax, [rax+1]
VARIANTS = 6

INT = [0, 1, 2, 3, 7, 8, 0xF, 0x10, 0x7F, 0x80, 0x81, 0xFF, 0x100, 0x7FFF, 0x8000, 0xFFFF, 0x10000]
INT += [0x7FFFFFFF, 0x80000000, 0x80000001, 0xFFFFFFFE, 0xFFFFFFFF, 0x100000000, 2**63 - 1, 2**63, 2**63 + 1, WORD - 1, WORD]
# Whole numbers that round differently on the way through another size.
ROUNDS = [(1 << 24) + 1, (1 << 24) + 3, (1 << 25) + 2, (1 << 53) + 1, (1 << 53) + 3, (1 << 62) + (1 << 38) + 1, (1 << 62) + (1 << 38) - 1, 0x7FFFFFBF, 0x7FFFFFC0, 0x7FFFFFFF]
COUNTS = [0, 1, 2, 3, 7, 8, 9, 15, 16, 17, 18, 24, 31, 32, 33, 34, 47, 63, 64, 65, 66, 128, 129, 255]
F32 = [0, 0x80000000, 0x3F800000, 0xBF800000, 0x7F800000, 0xFF800000, 0x7FC00000, 0xFFC00000, 0x7FC00001, 0xFFC00002, 0x7F800001]
F32 += [0xFFA00000, 1, 0x80000001, 0x7FFFFF, 0x800000, 0x807FFFFF, 0x7F7FFFFF, 0xFF7FFFFF, 0x3F000000, 0xBF000000, 0x3FC00000, 0x40200000]
F32 += [0xBFC00000, 0x3EFFFFFF, 0x4B000000, 0x4B000001, 0x4EFFFFFF, 0x4F000000, 0xCF000000, 0xCF000001, 0x5EFFFFFF, 0x5F000000, 0xDF000000, 0x4F800000]
F64 = [0, 2**63, 0x3FF << 52, 0xBFF << 52, 0x7FF << 52, 0xFFF << 52, 0x7FF8 << 48, 0xFFF8 << 48, (0x7FF8 << 48) + 1, (0xFFF8 << 48) + 2]
F64 += [(0x7FF0 << 48) + 1, (0xFFF4 << 48) + 1, 1, 2**63 + 1, (1 << 52) - 1, 1 << 52, 0x7FEFFFFFFFFFFFFF, 0x3FE << 52, 0xBFE << 52, 0x3FF8 << 48]
F64 += [0x4004 << 48, 0x41DFFFFFFFC00000, 0x41DFFFFFFFE00000, 0x41E0000000000000, 0xC1E0000000000000, 0xC1E0000000200000, 0xC1E0000000100000]
F64 += [0x43E0000000000000, 0xC3E0000000000000, 0x47EFFFFFE0000000, 0x47EFFFFFF0000000, 0x3810000000000000, 0x36A0000000000000, 0x3FF0000010000000]
F64 += [0x3FF0000030000000, 0x3FF0000010000001]
LOWER = 0x1000  # how far below the return address a snippet runs that uses the stack pointer
# Every meeting of special numbers that Intel's and Arm's rules treat differently, plus plain neighbours.
MEET32 = [(0x7FC00001, 0xFFC00002), (0xFFC00002, 0x7FA00001), (0x7F800003, 0xFFC00001), (0xFF800001, 0x7F800002), (0x7FC00005, 0x3F800000)]
MEET32 += [(0x3F800000, 0xFFC00006), (0x7F800007, 0xBF800000), (0x40000000, 0xFF800009), (0, 0x80000000), (0x80000000, 0), (0x7F800000, 0xFF800000)]
MEET32 += [(0x7F800000, 0), (0, 0x7F800000), (0, 0), (0x3F800000, 0x3F800000), (0x3F800000, 0x3F800001), (0xBF800000, 0x3F800000), (1, 0x80000002)]
MEET32 += [(0x7F800000, 0x7F800000), (0x7F7FFFFF, 0x7F7FFFFF), (0x3F800001, 0x3F800000), (0x00800000, 0x3F000000)]


def widen(v: int) -> int:
    """The 32-bit special number's 64-bit relative, NaN bits included."""
    sign, exponent, fraction = v >> 31, v >> 23 & 255, v & 0x7FFFFF
    if exponent == 0:
        return sign << 63 | fraction
    return sign << 63 | (0x7FF if exponent == 255 else exponent + 896) << 52 | (fraction >> 22) << 51 | fraction & 0x3FFFFF


def meet(k: int, bits: int, count: int) -> tuple[int, int]:
    """The k-th pair of operands, each lane with another meeting."""
    pairs = [MEET32[(k + 5 * i) % len(MEET32)] for i in range(count)]
    if bits == 64:
        pairs = [(widen(a), widen(b)) for a, b in pairs]
    return sum(a << bits * i for i, (a, _) in enumerate(pairs)), sum(b << bits * i for i, (_, b) in enumerate(pairs))


CONTROL = {"int3", "int", "ud2"}  # meant to stop the program
BY_APP = {"cpuid", "rdtsc", "rdtscp", "xgetbv", "xsetbv", "syscall", "rdpmc"}  # answered by the app from recorded values


STRINGS = {f"{a}{b}" for a in ("movs", "stos", "lods", "cmps", "scas") for b in "bwdq"}


def is_string(insn: Any) -> bool:
    return intel.plain(insn.mnemonic) in STRINGS and all(o.type == X.X86_OP_MEM or whole(insn.reg_name(o.reg)) == "rax" for o in insn.operands)


class Unbuildable(Exception):
    """No snippet can be made of this instruction."""


@dataclass
class Unit:
    name: str
    code: bytes  # ends with a return
    insn: Any  # the instruction under test, decoded at its place in the snippet
    source: str  # DLL and place it was cut from
    text: str
    wrapped: bool = False
    stops: bool = False
    helper: str = ""  # "reg" or "mem": where the address of the helper goes
    address: int = 0
    known: list[int] = field(default_factory=list)


def patch(code: bytes, at: int, size: int, value: int) -> bytes:
    return code[:at] + (value & (1 << 8 * size) - 1).to_bytes(size, "little") + code[at + size :]


def spare(insn: Any) -> int | None:
    used = {whole(insn.reg_name(r)) for group in insn.regs_access() for r in group if insn.reg_name(r)[0] in "re" or insn.reg_name(r)[-1] in "lhxip"}
    return next((n for n in (11, 10, 9, 8, 15, 14) if GPR[n] not in used), None)


def build(name: str, raw: bytes, source: str, slot: int, helper: int) -> Unit:
    """The snippet at its place in the test image. Only distances are changed, so that they stay inside the test's memory."""
    at = CODE + slot * SLOT
    insn = decode(raw, at)[0]
    m = insn.mnemonic.removeprefix("bnd ").removeprefix("notrack ")
    text = f"{insn.mnemonic} {insn.op_str}".strip()
    e, ops = insn.encoding, insn.operands
    if m in BY_APP:
        raise Unbuildable("answered by the app")
    old = [insn.reg_name(r) for g in insn.regs_access() for r in g]
    if m[0] == "f" and m != "fxsave" or any(n.startswith(("st", "mm", "fp")) for n in old) and m != "fxsave":
        raise Unbuildable("x87 or MMX, whose registers are not compared")
    if m in PRIVILEGED:
        raise Unbuildable("not allowed in a program")
    if m in CONTROL:
        return Unit(name, raw + b"\xc3", insn, source, text, stops=True, address=at)
    kind = ""
    if m == "call" or is_jump(m):
        if ops[0].type == X.X86_OP_IMM:
            size = e.imm_size
            to_helper = size == 4 and (m == "call" or name.endswith("away"))
            place = e.imm_offset
            to = helper - (at + len(raw)) if to_helper else len(STEP)
            raw = patch(raw, place, size, to)
        else:
            kind = "mem" if ops[0].type == X.X86_OP_MEM else "reg"
        code = raw + b"\xc3" if m == "call" else raw if kind else raw + STEP + b"\xc3"
        code = _fix_rip(code, insn, at)
        return Unit(name, code, decode(code, at)[0], source, text, helper=kind, address=at)
    if m in ("ret", "repz ret"):
        return Unit(name, raw, insn, source, text, address=at)
    raw = _fix_rip(raw, insn, at)
    touches = {whole(insn.reg_name(r)) for g in insn.regs_access() for r in g if insn.reg_name(r) not in ("rflags", "rip")}
    if "rsp" not in touches:
        return Unit(name, raw + b"\xc3", decode(raw, at)[0], source, text, address=at)
    # Anything that uses the stack pointer runs lower, away from the return address. The new stack pointer is kept in a free register.
    t = spare(insn)
    if t is None:
        raise Unbuildable("no free register")
    for op in ops:
        if op.type == X.X86_OP_MEM and op.mem.base == X.X86_REG_RSP and abs(op.mem.disp) > 0x800:
            raw = patch(raw, e.disp_offset, 4, op.mem.disp & 0x7FF)
    b = 0x48 | t >> 3
    before = bytes([b, 0x89, 0xE0 | t & 7]) + bytes.fromhex("488da42400f0ffff")
    code = before + raw + bytes([b, 0x87, 0xE0 | t & 7, 0xC3])
    return Unit(name, code, decode(code, at)[2], source, text, wrapped=True, address=at)


def _fix_rip(code: bytes, insn: Any, at: int) -> bytes:
    """Fixed addresses, and addresses relative to the code point at other memory of the DLL. Here they point into the test's memory."""
    if any(o.type == X.X86_OP_MEM and o.mem.base == X.X86_REG_RIP for o in insn.operands):
        return patch(code, insn.encoding.disp_offset, 4, SCRATCH + SCRATCH_SIZE // 2 + 0x40 - (at + insn.size))
    if insn.mnemonic == "movabs" and any(o.type == X.X86_OP_MEM for o in insn.operands):
        return patch(code, insn.encoding.disp_offset, 8, SCRATCH + SCRATCH_SIZE // 2 + 0x40)
    if any(o.type == X.X86_OP_MEM and not (o.mem.base or o.mem.index or o.mem.segment) for o in insn.operands):
        raise Unbuildable("a fixed address below 2 GB, where nothing may be on a Mac")
    return code


# --- inputs


def number(rng: random.Random, kind: str) -> int:
    """16 bytes: numbers of one kind, a good part of them special values."""
    bits, special = (32, F32) if kind == "f32" else (64, F64)
    out = 0
    for i in range(128 // bits):
        k = rng.random()
        if k < 0.45:
            v = rng.choice(special)
        elif k < 0.9:
            f = rng.choice((1.0, 10.0, 1000.0, 1e9)) * rng.uniform(-1, 1)
            v = int.from_bytes(struct.pack("<f" if bits == 32 else "<d", f), "little")
        else:
            v = rng.getrandbits(bits)
        out |= v << bits * i
    return out


def packed(rng: random.Random) -> int:
    bits = rng.choice((8, 16, 32, 64))
    edge = [0, 1, 2, (1 << bits - 1) - 1, 1 << bits - 1, (1 << bits - 1) + 1, (1 << bits) - 1, (1 << bits) - 2]
    return sum((rng.choice(edge) if rng.random() < 0.5 else rng.getrandbits(bits)) << bits * i for i in range(128 // bits))


def float_source(name: str) -> int:
    """32 or 64 when the instruction works on numbers of that size, otherwise 0."""
    m = intel.plain(name).split()[0].removeprefix("v")
    if m.startswith("cvt"):
        kind = m.removeprefix("cvtt").removeprefix("cvt")[:2]
        return {"ss": 32, "ps": 32, "sd": 64, "pd": 64}.get(kind, 0)
    return 32 if m.endswith(("ss", "ps")) else 64 if m.endswith(("sd", "pd")) else 0


def vector(rng: random.Random, name: str) -> int:
    k = rng.random()
    if k < 0.9 and (bits := float_source(name)):
        return number(rng, f"f{bits}")
    return packed(rng) if k < 0.7 else number(rng, rng.choice(("f32", "f64")))


def integer(rng: random.Random) -> int:
    k = rng.random()
    if k < 0.45:
        return rng.choice(INT)
    if k < 0.6:
        return -rng.choice(INT) & WORD
    if k < 0.75:
        return rng.randrange(1024)
    return rng.getrandbits(64)


def related(rng: random.Random, v: int, size: int) -> int:
    """A second operand that meets the first one at the places where flags change."""
    top = (1 << 8 * size) - 1
    low = rng.choice((v, v, v + 1, v - 1, -v, ~v, -v - 1, v ^ 1 << 8 * size - 1, 1 << 8 * size - 1, top, 1, 0)) & top
    if size > 1 and rng.random() < 0.25:  # the same, but only in the lower half
        half = (1 << 4 * size) - 1
        low = rng.getrandbits(8 * size) & ~half | low & half
    return rng.getrandbits(64) & ~top & WORD | low


WALK = 56  # the first inputs of every integer instruction step through these instead of being drawn


def edges(n: int, size: int) -> tuple[int, int]:
    """The n-th pair of values where flags change, for operands of this many bytes. Carry takes turns with n."""
    top, low = (1 << 8 * size) - 1, 1 << 8 * size - 1
    k = n // 2
    v = (0, 1, 2, 0xF, 0x10, low - 1, low, low + 1, top - 1, top, 0x80, 0x7F, low | 1, top >> 4)[k % 14]
    return v & top, (1, top, v, -v, low, 0, low - 1)[(k + k // 14) % 7] & top


def near(rng: random.Random, v: int) -> int:
    """Lanes equal to another operand's, of the other sign, or one step away."""
    out = 0
    for i in range(4):
        x = v >> 32 * i & 0xFFFFFFFF
        out |= rng.choice((x, x, x ^ 0x80000000, x + 1 & 0xFFFFFFFF, rng.choice(F32))) << 32 * i
    return out


def regions(rng: random.Random, image: bytes) -> list[Region]:
    def fill(size: int) -> bytes:
        words = []
        for _ in range(size // 16):
            k = rng.random()
            v = packed(rng) if k < 0.4 else number(rng, rng.choice(("f32", "f64")))
            words.append(v.to_bytes(16, "little"))
        return b"".join(words)

    return [
        Region(BASE, len(image), [image]),
        Region(SCRATCH, SCRATCH_SIZE, [fill(SCRATCH_SIZE) for _ in range(VARIANTS)]),
        Region(STACK, STACK_SIZE, [fill(STACK_SIZE) for _ in range(2)]),
        Region(GS, GS_SIZE, [fill(GS_SIZE)]),
    ]


def make(unit: Unit, number_of: int, n: int, rng: random.Random, helper: int) -> Case:
    """Input n for a unit. Addresses are aimed at the test's memory by choosing the registers in them."""
    i = unit.insn
    name, ops = i.mnemonic, i.operands
    m = intel.plain(name)
    regs = [integer(rng) for _ in GPR]
    ymm = [vector(rng, name) | vector(rng, name) << 128 for _ in range(16)]
    flags = 0x202 | rng.getrandbits(16) & intel.STATUS
    pokes: list[tuple[int, int]] = []

    def index(r: int) -> int:
        return GPR.index(whole(i.reg_name(r)))

    first = next((o for o in ops if o.type == X.X86_OP_REG and i.reg_name(o.reg)[0] not in "xy"), None)
    if rng.random() < 0.5 and first is not None:
        for o in ops[1:]:
            if o.type == X.X86_OP_REG and i.reg_name(o.reg)[0] not in "xy":
                shift = 8 if i.reg_name(ops[0].reg) in ("ah", "bh", "ch", "dh") else 0
                regs[index(o.reg)] = related(rng, regs[index(first.reg)] >> shift, o.size)
            elif o.type == X.X86_OP_IMM and rng.random() < 0.5:
                regs[index(first.reg)] = related(rng, o.imm, first.size)
    vectors = [int(i.reg_name(o.reg)[3:]) for o in ops if o.type == X.X86_OP_REG and i.reg_name(o.reg)[0] in "xy"]
    if len(vectors) > 1 and rng.random() < 0.35:
        ymm[vectors[-1]] = near(rng, ymm[vectors[-2]]) | near(rng, ymm[vectors[-2]] >> 128) << 128
    second, bits = 0, float_source(name)
    special = F32 if bits == 32 else F64
    floats = bool(bits and any(o.type != X.X86_OP_IMM and (o.type == X.X86_OP_MEM or i.reg_name(o.reg)[0] in "xy") for o in ops)) and n < len(MEET32) + len(special)
    if floats:
        if n < len(MEET32):
            one, second = meet(n, bits, 256 // bits)
        else:  # then every special number once in every lane
            one, second = ymm[0], sum(special[(n + k) % len(special)] << bits * k for k in range(256 // bits))
        sources = [o for o in ops if o.type != X.X86_OP_IMM]
        if not vectors:
            pass
        elif sources[-1].type == X.X86_OP_MEM:
            ymm[vectors[-1]] = one
        elif i.reg_name(sources[-1].reg)[0] in "xy":
            ymm[vectors[max(0, len(vectors) - 2)]] = one
            ymm[vectors[-1]] = second
    whole_numbers = [o for o in ops if o.type == X.X86_OP_MEM or o.type == X.X86_OP_REG and i.reg_name(o.reg)[0] not in "xy"]
    walks = n < WALK and not bits and whole_numbers and m not in ("lea", "div", "idiv", "ldmxcsr") and not is_string(i) and not unit.helper
    pair = edges(n, whole_numbers[0].size) if walks and 0 < whole_numbers[0].size <= 8 else None
    if pair:
        flags = flags & ~1 | n & 1
        for o, v in zip(whole_numbers, pair):
            if o.type == X.X86_OP_REG:
                shift = 8 if i.reg_name(o.reg) in ("ah", "bh", "ch", "dh") else 0
                r, keep = index(o.reg), (1 << 8 * min(o.size, 8)) - 1 << shift
                regs[r] = regs[r] & ~keep & WORD | v << shift & keep
    if m == "cmpxchg" and pair:
        regs[0] = regs[0] & ~((1 << 8 * whole_numbers[0].size) - 1) & WORD | pair[1]
    if intel.counted(m) and ops[-1].type == X.X86_OP_REG:
        regs[1] = regs[1] & ~0xFF | (1 if n % 4 == 0 else COUNTS[(n // 4 * 3 + n % 4 - 1) % len(COUNTS)] if n < 96 else rng.getrandbits(8))
    if "cvtsi2" in m and ops[-1].type == X.X86_OP_REG and n < 2 * len(ROUNDS):
        regs[index(ops[-1].reg)] = ROUNDS[n // 2] * (-1 if n % 2 else 1) & WORD
    if m in ("loop", "loope", "loopne", "jrcxz", "jecxz"):
        regs[1] = rng.choice((0, 1, 2, 0x100000000, 0x100000001, WORD))
    if m in ("div", "idiv"):
        _divide(unit, regs, rng, n)
    if m == "xlatb":
        regs[3] = SCRATCH + 0x1000
    if m == "leave":
        regs[5] = MIDDLE - LOWER - 0x100 + 8 * rng.randrange(16)
    text = is_string(i)
    if text:
        wide = max(o.size for o in ops)
        regs[6] = SCRATCH + 0x1000 + rng.randrange(0x400)
        regs[7] = SCRATCH + 0x3000 + rng.randrange(0x400)
        if m[:4] == "cmps" and rng.random() < 0.6:
            regs[7] = regs[6]
        if "rep" in name:
            regs[1] = rng.choice((0, 1, 2, 3, 5, 8, 17, 40))
        if rng.random() < 0.2:
            flags |= intel.DF
            regs[6], regs[7] = regs[6] & -wide, regs[7] & -wide
    for o in ops:
        if o.type != X.X86_OP_MEM or text:
            continue
        q = o.mem
        size = max(o.size, 1)
        locked = name.startswith("lock") or m == "xchg"
        step = min(size, 16) if locked else 1 if m in ("movups", "movdqu", "movupd", "lddqu") or size < 16 and rng.random() < 0.3 or is_vex(i) and rng.random() < 0.5 else min(size, 16)
        target = SCRATCH + SCRATCH_SIZE // 2 + rng.randrange(-0x800, 0x800) // step * step
        other = next((p for p in ops if p.type == X.X86_OP_REG), None)
        if m in ("bt", "bts", "btr", "btc") and other is not None:
            r = index(other.reg)
            regs[r] = (rng.randrange(-0x800, 0x800) & (1 << 8 * other.size) - 1) | (rng.getrandbits(64) & ~((1 << 8 * other.size) - 1) & WORD)
        if q.base == X.X86_REG_RIP or q.segment in (X.X86_REG_GS, X.X86_REG_FS) and not q.base and not q.index:
            target = i.address + i.size + q.disp if q.base else GS + q.disp
        elif q.base == X.X86_REG_RSP:
            target = MIDDLE - LOWER * unit.wrapped + q.disp
            if q.index:
                k = rng.randrange(-0x40, 0x40)
                regs[index(q.index)] = k & WORD
                target += k * q.scale
        elif q.base and q.index and index(q.base) == index(q.index):
            regs[index(q.base)] = (target - q.disp) // (q.scale + 1)
            target = regs[index(q.base)] * (q.scale + 1) + q.disp
        elif q.base:
            if q.index:
                # Often a full 64-bit index, so that a converter that cuts it short is caught.
                small = rng.choice((0, 1, 2, 3, 7, -1, -2, 100, -100))
                if index(q.index) in [index(p.reg) for p in ops if p.type == X.X86_OP_REG and i.reg_name(p.reg)[0] not in "xy"] and rng.random() < 0.5:
                    small = 0
                regs[index(q.index)] = small & WORD
                regs[index(q.base)] = target - q.disp - small * q.scale & WORD
            else:
                regs[index(q.base)] = target - q.disp & WORD
        elif q.index:
            regs[index(q.index)] = (target - q.disp) // q.scale
            target = regs[index(q.index)] * q.scale + q.disp
        if unit.helper == "mem":
            pokes.append((target, helper))
        elif "cvtsi2" in m and n < 2 * len(ROUNDS):
            pokes.append((target, ROUNDS[n // 2] * (-1 if n % 2 else 1) & WORD))
        elif floats and o is not ops[0]:
            pokes += [(target + 8 * k, second >> 64 * k & WORD) for k in range(size // 8)] or [(target, second & 0xFFFFFFFF)]
        elif pair and size <= 8 and m not in ("bt", "bts", "btr", "btc"):
            pokes.append((target, pair[whole_numbers.index(o)] | (rng.getrandbits(64) & ~((1 << 8 * size) - 1) & WORD)))
        elif first is not None and size <= 8 and rng.random() < 0.5 and (o is not ops[0] or len(ops) > 1):
            mates = [p for p in ops if p.type == X.X86_OP_REG and i.reg_name(p.reg)[0] not in "xy"]
            if m == "cmpxchg" and rng.random() < 0.7:
                pokes.append((target, regs[0]))
            elif mates:
                pokes.append((target, related(rng, regs[index(mates[0].reg)], size)))
        elif vectors and rng.random() < 0.35:
            v = near(rng, ymm[vectors[-1]])
            pokes += [(target + 8 * k, v >> 64 * k & WORD) for k in range(max(1, min(size, 16) // 8))]
        elif m in ("div", "idiv") and size:
            pokes.append((target, rng.choice((1, 2, 3, 7, -1 & WORD, -5 & WORD, rng.getrandbits(64) | 1))))
        elif m == "ldmxcsr":
            pokes.append((target, rng.choice((0x1F80, 0x9FC0, 0x1FC0, 0x7F80, 0x3F80, 0x5F80))))
        elif rng.random() < 0.4 and size <= 8:
            pokes.append((target, integer(rng)))
    if unit.helper == "reg":
        regs[index(ops[0].reg)] = helper
    regs[4] = MIDDLE
    pokes = [(a, v) for a, v in pokes if STACK <= a < STACK + STACK_SIZE - 8 or SCRATCH <= a < SCRATCH + SCRATCH_SIZE - 8 or GS <= a < GS + GS_SIZE - 8]
    pokes.append((MIDDLE, STOP))
    return Case(number_of, regs, flags, ymm, (0, rng.randrange(VARIANTS), rng.randrange(2), 0), pokes)


def _divide(unit: Unit, regs: list[int], rng: random.Random, n: int) -> None:
    """Most random divisions do not fit and would raise an exception, so most inputs here are made to fit."""
    signed = unit.insn.mnemonic == "idiv"
    op = unit.insn.operands[0]
    bits = op.size * 8
    top = (1 << bits) - 1
    small = rng.choice((1, 2, 3, 5, 10, 60, 1000, top, top - 1, 1 << bits - 1, rng.getrandbits(bits) | 1)) & top
    if op.type == X.X86_OP_REG:
        r = GPR.index(whole(unit.insn.reg_name(op.reg)))
        if r not in (0, 2):
            regs[r] = regs[r] & ~top & WORD | small
    low = regs[0] & top
    high = top if signed and low >> bits - 1 else 0
    if n % 4 == 0:
        high = rng.randrange(max(1, min(small, 1 << bits - 2) // 2)) if not signed else high
    if bits == 8:
        regs[0] = regs[0] & ~0xFFFF | high << 8 | low
    else:
        regs[2] = regs[2] & ~top & WORD | high

