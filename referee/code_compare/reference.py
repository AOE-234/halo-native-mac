"""Runs the original Intel instructions in Unicorn and applies the referee's rulings (RULINGS.md)."""

import importlib
import struct
from collections import deque
from dataclasses import dataclass, field
from typing import Any

from . import intel
from .reciprocals import Table

U: Any = importlib.import_module("unicorn")
R: Any = importlib.import_module("unicorn.x86_const")
C: Any = importlib.import_module("capstone")
X: Any = importlib.import_module("capstone.x86_const")
pefile: Any = importlib.import_module("pefile")

GPR: list[str] = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"]
GPR_ID = [getattr(R, f"UC_X86_REG_{n.upper()}") for n in GPR]
YMM_ID = [R.UC_X86_REG_YMM0 + i for i in range(16)]
LOW = (1 << 128) - 1
WORD = (1 << 64) - 1
STOP = 0x5A0F_0000_0000  # where a finished function returns to. Nothing is there in either program.
MXCSR = 0x1F80
STACK_FOR_FEX = 0xE000_0000
STATE = struct.Struct("<18Q")
RECIPROCAL = {"rcpps": 4, "rcpss": 1, "rsqrtps": 4, "rsqrtss": 1}

# The same operation without VEX, on xmm0 and xmm1. Each half of a ymm register is done on its own.
TWINS = {
    "addps": "0f58", "mulps": "0f59", "subps": "0f5c", "divps": "0f5e", "minps": "0f5d", "maxps": "0f5f",
    "addss": "f30f58", "mulss": "f30f59", "subss": "f30f5c", "divss": "f30f5e", "minss": "f30f5d", "maxss": "f30f5f",
    "xorps": "0f57", "orps": "0f56", "andps": "0f54", "andnps": "0f55", "pxor": "660fef", "packssdw": "660f6b",
    "unpcklps": "0f14", "unpckhps": "0f15", "shufps": "0fc6", "blendps": "660f3a0c",
    "cvtdq2ps": "0f5b", "cvtps2dq": "660f5b", "permilps": "0fc6",
}  # fmt: skip
ONE_SOURCE = {"cvtdq2ps", "cvtps2dq", "permilps"}


class Rejected(Exception):
    """This input is no test: the original faults on it, or does not finish."""


class Unsettled(Rejected):
    """Intel's manual does not say what the answer is for this input."""


class NoReference(Exception):
    """The referee has no trustworthy answer for this instruction."""


@dataclass
class Region:
    address: int
    size: int
    variants: list[bytes]
    file: str = ""  # one variant, mapped from a file instead


@dataclass
class Case:
    unit: int
    regs: list[int]
    flags: int
    ymm: list[int]
    variants: tuple[int, ...]
    pokes: list[tuple[int, int]] = field(default_factory=list)  # (address, 8 bytes)

    def pack(self) -> bytes:
        ymm = b"".join((v & LOW).to_bytes(16, "little") for v in self.ymm)
        ymm += b"".join((v >> 128).to_bytes(16, "little") for v in self.ymm)
        return STATE.pack(*self.regs, self.flags, MXCSR) + ymm


@dataclass
class Outcome:
    regs: list[int]
    flags: int
    undefined: int  # flags whose value the manual leaves open here
    ymm: list[int]
    mxcsr: int
    memory: dict[int, int]  # every 8 bytes that differ from the region's starting contents
    loose: dict[int, tuple[int, int]]  # words the manual leaves partly open: (which bits, what was there)


def decode(code: bytes, address: int, detail: bool = True) -> list[Any]:
    md = C.Cs(C.CS_ARCH_X86, C.CS_MODE_64)
    md.detail = detail
    return list(md.disasm(code, address))


def is_vex(insn: Any) -> bool:
    return insn.mnemonic[0] == "v" and insn.mnemonic not in ("verr", "verw")


def name_of(insn: Any) -> str:
    """Capstone calls the string instruction and the SSE one both cmpsd (and movsd)."""
    if insn.mnemonic == "cmpsd" and insn.operands and insn.operands[0].type == X.X86_OP_REG:
        return "cmpsd xmm"
    return insn.mnemonic


def effect(insn: Any, count: int) -> tuple[int, int]:
    size = insn.operands[0].size if insn.operands else 0
    known = intel.flag_effect(name_of(insn), size, count)
    if known is None:
        written = any(insn.reg_name(r) == "rflags" for r in insn.regs_access()[1])
        if written and insn.mnemonic not in ("cld", "std", "cli", "sti"):
            raise NoReference(f"no flag rule for {insn.mnemonic}")
        return 0, 0
    return known


class Lane:
    """A second small Unicorn that does one operation on two 16-byte values."""

    def __init__(self) -> None:
        self.uc, self.at = U.Uc(U.UC_ARCH_X86, U.UC_MODE_64), {}
        self.uc.mem_map(0x1000, 0x10000)
        self.uc.reg_write(R.UC_X86_REG_MXCSR, MXCSR)

    def do(self, name: str, first: int, second: int, imm: int | None = None) -> int:
        if name == "dpps":
            return self._dot(first, second, imm or 0)
        if name not in TWINS:
            raise NoReference(f"no model for v{name}")
        code = bytes.fromhex(TWINS[name]) + b"\xc1" + (b"" if imm is None else bytes([imm & 255]))
        if code not in self.at:
            self.at[code] = 0x1000 + 16 * len(self.at)
            self.uc.mem_write(self.at[code], code)
        self.uc.reg_write(R.UC_X86_REG_XMM0, first)
        self.uc.reg_write(R.UC_X86_REG_XMM1, second)
        self.uc.emu_start(self.at[code], self.at[code] + len(code))
        out = self.uc.reg_read(R.UC_X86_REG_XMM0)
        if name in intel.ARITHMETIC:
            for lane, v in intel.two_nans(name, first, second).items():
                out = intel.put(out, lane, intel.lanes(name)[0], v)
        return out

    def _dot(self, first: int, second: int, imm: int) -> int:
        """Intel adds (1st + 2nd) + (3rd + 4th). Unicorn adds them one after another, which rounds differently."""
        if intel.across_unsettled("dpps", first, second):
            raise Unsettled("dpps")
        products = self.do("mulps", first, second)
        for i in range(4):
            if not imm >> 4 + i & 1:
                products = intel.put(products, i, 32, 0)
        pairs = self.do("addps", products & 0xFFFFFFFF | (products >> 64 & 0xFFFFFFFF) << 32, products >> 32 & 0xFFFFFFFF | products >> 96 << 32)
        total = self.do("addss", pairs & 0xFFFFFFFF, pairs >> 32 & 0xFFFFFFFF) & 0xFFFFFFFF
        return sum(total << 32 * i for i in range(4) if imm >> i & 1)


class Machine:
    """One address space with the original code in it."""

    def __init__(self, regions: list[Region], gs: int, table: Table | None = None) -> None:
        self.uc, self.regions, self.gs, self.table, self.lane = U.Uc(U.UC_ARCH_X86, U.UC_MODE_64), regions, gs, table, Lane()
        self.now = [0] * len(regions)
        self.start: list[bytes] = []
        for r in regions:
            if r.file:
                with open(r.file, "rb") as f:
                    r.variants = [f.read().ljust(r.size, b"\0")]
            self.uc.mem_map(r.address, r.size)
            self.uc.mem_write(r.address, r.variants[0])
        self.uc.reg_write(R.UC_X86_REG_FPCW, 0x27F)  # as Windows starts a program: empty x87 stack, 53-bit results
        self.uc.reg_write(R.UC_X86_REG_FPTAG, 0xFFFF)
        self.writes: list[tuple[int, int]] = []
        self.blocks: deque[tuple[int, int]] = deque(maxlen=64)
        self.reached: set[tuple[int, int]] = set()
        self.insns: dict[int, Any] = {}
        self.counts: dict[int, int] = {}
        self.sources: dict[int, int] = {}  # what each reciprocal last worked on
        self.after: dict[int, Any] = {}
        self.trouble: list[Exception] = []
        self.loose: dict[int, tuple[int, int]] = {}
        self.allowed: list[tuple[int, int]] = []
        self.hooks: list[int] = []
        self.uc.hook_add(U.UC_HOOK_MEM_WRITE, self._wrote)
        self.uc.hook_add(U.UC_HOOK_BLOCK, self._block)

    # --- what Unicorn tells us
    def _wrote(self, _uc: Any, _kind: int, address: int, size: int, _value: int, _data: Any) -> None:
        self.writes.append((address, size))
        if any(a <= address < b for a, b in self.allowed):
            self._stop(Rejected("writes to its own code"))

    def _block(self, _uc: Any, address: int, size: int, _data: Any) -> None:
        if not any(a <= address < b for a, b in self.allowed):
            return self._stop(Rejected(f"leaves the code under test, to {address:#x}"))
        self.blocks.append((address, size))
        self.reached.add((address, size))

    def _stop(self, why: Exception) -> None:
        self.trouble.append(why)
        self.uc.emu_stop()

    # --- code
    def allow(self, parts: list[tuple[int, bytes]], insns: list[Any] | None = None) -> None:
        """Name the only code that may run, and take over the instructions Unicorn gets wrong."""
        for h in self.hooks:
            self.uc.hook_del(h)
        self.hooks, self.after, self.insns = [], {}, {}
        self.allowed = [(a, a + len(code)) for a, code in parts]
        for i in insns if insns is not None else [i for address, code in parts for i in decode(code, address)]:
            if i.address not in self.insns:
                self.insns[i.address] = i
                m = intel.plain(i.mnemonic)
                if is_vex(i):
                    self._replace(i, self._vex)
                elif m in RECIPROCAL:
                    self._replace(i, self._reciprocal)
                elif m in ("dpps", "dppd"):
                    self._replace(i, self._dpps)
                elif (m in intel.ARITHMETIC or m in intel.ACROSS) and len(i.operands) >= 2:
                    self._watch(i, self._nans)
                elif m == "cmpxchg" and i.operands[0].size == 4:
                    self._watch(i, self._exchange)
                elif m == "fxsave":
                    self._watch(i, self._fxsave)
                elif m in ("bsf", "bsr"):
                    self._watch(i, self._scan)
                elif intel.counted(m) and i.operands[-1].type == X.X86_OP_REG:
                    self._watch(i, self._count)

    def _hook(self, at: int, call: Any) -> None:
        def run(_uc: Any, _address: int, _size: int, _data: Any) -> None:
            try:
                call()
            except (Rejected, NoReference, U.UcError) as e:
                self._stop(e if isinstance(e, (Rejected, NoReference)) else Rejected(str(e)))

        self.hooks.append(self.uc.hook_add(U.UC_HOOK_CODE, run, begin=at, end=at))

    def _watch(self, insn: Any, call: Any) -> None:
        self._hook(insn.address, lambda: call(insn))
        following = insn.address + insn.size
        if call != self._count and following not in self.after:
            self.after[following] = None
            self._hook(following, lambda: self._finish(following))

    def _finish(self, at: int) -> None:
        late, self.after[at] = self.after[at], None
        if late:
            late()

    def _replace(self, insn: Any, call: Any) -> None:
        """Unicorn sees "do nothing" of the same length, and the referee's own answer is written instead."""
        self.uc.mem_write(insn.address, b"\x90" * insn.size)
        self._hook(insn.address, lambda: call(insn))

    # --- operands
    def _reg(self, insn: Any, reg: int) -> int:
        return getattr(R, "UC_X86_REG_" + insn.reg_name(reg).upper())

    def _where(self, insn: Any, op: Any) -> int:
        m = op.mem
        at = m.disp
        if m.base == X.X86_REG_RIP:
            at += insn.address + insn.size
        elif m.base:
            at += self.uc.reg_read(self._reg(insn, m.base))
        if m.index:
            at += self.uc.reg_read(self._reg(insn, m.index)) * m.scale
        if m.segment in (X.X86_REG_GS, X.X86_REG_FS):
            at += self.gs
        return at & WORD

    def read(self, insn: Any, op: Any, size: int | None = None) -> int:
        if op.type == X.X86_OP_IMM:
            return op.imm
        size = size or op.size
        if op.type == X.X86_OP_MEM:
            return int.from_bytes(self.uc.mem_read(self._where(insn, op), size), "little")
        return self.uc.reg_read(self._reg(insn, op.reg)) & (1 << 8 * size) - 1

    def write(self, insn: Any, op: Any, value: int, size: int | None = None) -> None:
        size = size or op.size
        if op.type == X.X86_OP_MEM:
            at = self._where(insn, op)
            self.uc.mem_write(at, (value & (1 << 8 * size) - 1).to_bytes(size, "little"))
            self.writes.append((at, size))
        else:
            self.uc.reg_write(self._reg(insn, op.reg), value)

    def _wide(self, insn: Any, op: Any, value: int) -> None:
        """A VEX instruction clears the part of a ymm register it does not write."""
        self.uc.reg_write(YMM_ID[int(insn.reg_name(op.reg)[3:])], value & (1 << 8 * op.size) - 1)

    # --- rulings
    def _count(self, insn: Any) -> None:
        self.counts[insn.address] = self.uc.reg_read(R.UC_X86_REG_CL)
        n = self.counts[insn.address] & 31
        if insn.mnemonic in intel.DOUBLE and insn.operands[0].size == 2 and n > 16:
            raise Unsettled(insn.mnemonic)

    def _scan(self, insn: Any) -> None:
        """bsf and bsr of zero keep the old value. Whether 32-bit forms clear the upper half is not settled."""
        if self.read(insn, insn.operands[1]) == 0 and insn.operands[0].size == 4:
            whole = self.uc.reg_read(GPR_ID[self._index(insn, insn.operands[0].reg)])
            if whole >> 32:
                raise Unsettled(insn.mnemonic)

    def _index(self, insn: Any, reg: int) -> int:
        name = insn.reg_name(reg).rstrip("dwb")
        return GPR.index(name if name in GPR else "r" + name[1:] if name[0] == "e" else f"r{name}")

    def _nans(self, insn: Any) -> None:
        m, (to, by) = insn.mnemonic, insn.operands[:2]
        first, second = self.read(insn, to), self.read(insn, by)
        if m in intel.ACROSS:
            if intel.across_unsettled(m, first, second):
                raise Unsettled(m)
            return
        found = intel.two_nans(m, first, second)
        if found:

            def late() -> None:
                value = self.read(insn, to)
                for lane, v in found.items():
                    value = intel.put(value, lane, intel.lanes(m)[0], v)
                self.write(insn, to, value)

            self.after[insn.address + insn.size] = late

    def _dpps(self, insn: Any) -> None:
        if insn.mnemonic != "dpps":
            raise NoReference(f"no model for {insn.mnemonic}")
        to, by, imm = insn.operands
        self.write(insn, to, self.lane.do("dpps", self.read(insn, to), self.read(insn, by), imm.imm))

    def _fxsave(self, insn: Any) -> None:
        """Bytes 6 to 23 name the last x87 instruction: none has run, so 0. Unicorn skips the first two (the opcode)
        and writes the present place in the others. Byte 5, the six bytes after each x87 register and the last 96 bytes are reserved. The manual gives them no value."""
        at = self._where(insn, insn.operands[0])
        self._open_word(at, 0xFF << 40)
        for i in range(8):
            self._open_word(at + 40 + 16 * i, WORD & ~0xFFFF)
        for i in range(416, 512, 8):
            self._open_word(at + i, WORD)
        self.after[insn.address + insn.size] = lambda: self.uc.mem_write(at + 6, bytes(18))

    def _open_word(self, at: int, bits: int) -> None:
        self.loose[at] = (bits, int.from_bytes(self.uc.mem_read(at, 8), "little"))

    def _exchange(self, insn: Any) -> None:
        """cmpxchg writes the accumulator only when it fails. Unicorn also clears RAX's upper half on success."""
        rax = self.uc.reg_read(R.UC_X86_REG_RAX)
        if self.read(insn, insn.operands[0]) == rax & 0xFFFFFFFF:
            self.after[insn.address + insn.size] = lambda: self.uc.reg_write(R.UC_X86_REG_RAX, rax)

    def _reciprocal(self, insn: Any) -> None:
        m, (to, by) = intel.plain(insn.mnemonic), insn.operands
        if self.table is None:
            raise NoReference(f"{m} needs the recorded table")
        source, value = self.read(insn, by), self.read(insn, to)
        self.sources[insn.address] = source
        for i in range(RECIPROCAL[m]):
            value = intel.put(value, i, 32, self.table.answer(m[:-2], source >> 32 * i & 0xFFFFFFFF))
        self.write(insn, to, value)

    def _vex(self, insn: Any) -> None:
        m, ops, read = insn.mnemonic[1:], insn.operands, self.read
        half = lambda v, i: v >> 128 * i & LOW
        if m == "zeroupper":
            for y in YMM_ID:
                self.uc.reg_write(y, self.uc.reg_read(y) & LOW)
        elif m.startswith("mov"):
            if m in ("movss", "movsd") and len(ops) == 3:
                bits = 32 if m == "movss" else 64
                self._wide(insn, ops[0], intel.put(read(insn, ops[1]), 0, bits, read(insn, ops[2])))
            elif ops[0].type == X.X86_OP_MEM or insn.reg_name(ops[0].reg)[0] not in "xy":
                self.write(insn, ops[0], read(insn, ops[1]))
            elif m in ("movups", "movaps", "movdqu", "movdqa", "movupd", "movapd", "movss", "movsd", "movd", "movq"):
                value = read(insn, ops[1])
                self._wide(insn, ops[0], value & WORD if m == "movq" else value)
            else:
                raise NoReference(f"no model for {insn.mnemonic}")
        elif m == "broadcastss":
            self._wide(insn, ops[0], (read(insn, ops[1]) & 0xFFFFFFFF) * sum(1 << 32 * i for i in range(8)))
        elif m == "perm2f128":
            a, b, imm = read(insn, ops[1]), read(insn, ops[2]), ops[3].imm
            parts = [half(a, 0), half(a, 1), half(b, 0), half(b, 1)]
            pick = [0 if imm >> 4 * i & 8 else parts[imm >> 4 * i & 3] for i in range(2)]
            self._wide(insn, ops[0], pick[0] | pick[1] << 128)
        elif m == "permq":
            value, imm = read(insn, ops[1]), ops[2].imm
            self._wide(insn, ops[0], sum((value >> 64 * (imm >> 2 * i & 3) & WORD) << 64 * i for i in range(4)))
        elif m == "insertf128":
            self._wide(insn, ops[0], intel.put(read(insn, ops[1]), ops[3].imm & 1, 128, read(insn, ops[2])))
        elif m == "extractf128":
            value = half(read(insn, ops[1]), ops[2].imm & 1)
            self.write(insn, ops[0], value) if ops[0].type == X.X86_OP_MEM else self._wide(insn, ops[0], value)
        elif m == "maskmovps":
            mask, count = read(insn, ops[1]), ops[1].size // 4
            chosen = [i for i in range(count) if mask >> 32 * i + 31 & 1]
            if ops[0].type == X.X86_OP_MEM:
                value, at = read(insn, ops[2]), self._where(insn, ops[0])
                for i in chosen:
                    self.uc.mem_write(at + 4 * i, (value >> 32 * i & 0xFFFFFFFF).to_bytes(4, "little"))
                    self.writes.append((at + 4 * i, 4))
            else:
                value = read(insn, ops[2])
                self._wide(insn, ops[0], sum(value & 0xFFFFFFFF << 32 * i for i in chosen))
        else:
            imm = ops[-1].imm & 255 if ops[-1].type == X.X86_OP_IMM else None
            sources = [o for o in ops[1:] if o.type != X.X86_OP_IMM]
            if len(sources) != (1 if m in ONE_SOURCE else 2):
                raise NoReference(f"no model for {insn.mnemonic} with {len(ops)} operands")
            a, b = read(insn, sources[0]), read(insn, sources[-1])
            shift = 4 if m == "blendps" else 0  # each half has its own four bits
            do = [self.lane.do(m, half(a, i), half(b, i), None if imm is None else imm >> shift * i) for i in range(ops[0].size // 16)]
            self._wide(insn, ops[0], sum(v << 128 * i for i, v in enumerate(do)))

    # --- running
    def _reset(self, case: Case) -> None:
        for at, size in self.writes:
            for r, n in zip(self.regions, self.now):
                if r.address <= at < r.address + r.size:
                    o = at - r.address
                    self.uc.mem_write(at, r.variants[n][o : o + size])
        self.writes = []
        for i, (r, n) in enumerate(zip(self.regions, case.variants)):
            if n != self.now[i]:
                self.uc.mem_write(r.address, r.variants[n])
                self.now[i] = n

    def run(self, case: Case, start: int, limit: int = 200_000) -> Outcome:
        uc = self.uc
        self._reset(case)
        for at, value in case.pokes:
            uc.mem_write(at, struct.pack("<Q", value))
            self.writes.append((at, 8))
        uc.reg_write_batch([*zip(GPR_ID, case.regs), (R.UC_X86_REG_EFLAGS, case.flags | 2)])
        for y, v in zip(YMM_ID, case.ymm):
            uc.reg_write(y, v)
        uc.reg_write(R.UC_X86_REG_MXCSR, MXCSR)
        uc.reg_write(R.UC_X86_REG_GS_BASE, self.gs)
        self.blocks.clear()
        self.trouble = []
        self.loose = {}
        for k in self.after:
            self.after[k] = None
        try:
            uc.emu_start(start, STOP, count=limit)
        except U.UcError as e:
            raise [*self.trouble, Rejected(str(e))][0] from None
        if self.trouble:
            raise self.trouble[0]
        if uc.reg_read(R.UC_X86_REG_RIP) != STOP:
            raise Rejected("does not finish")
        regs = list(uc.reg_read_batch(GPR_ID))
        flags = uc.reg_read(R.UC_X86_REG_EFLAGS) & (intel.STATUS | intel.DF)
        return Outcome(regs, flags, self._undefined(), [uc.reg_read(y) for y in YMM_ID], uc.reg_read(R.UC_X86_REG_MXCSR), self._changed(), self.loose)

    def _changed(self) -> dict[int, int]:
        words = sorted({w for at, size in self.writes for w in range(at & ~7, at + size, 8)})
        out = {}
        for w in words:
            for r, n in zip(self.regions, self.now):
                if r.address <= w < r.address + r.size:
                    now = bytes(self.uc.mem_read(w, 8))
                    if now != r.variants[n][w - r.address : w - r.address + 8]:
                        out[w] = int.from_bytes(now, "little")
        return out

    def _undefined(self) -> int:
        """Walk back over what ran: the last instruction to touch a flag decides whether it has a value."""
        open_flags, undefined = intel.STATUS, 0
        for address, size in reversed(self.blocks):
            inside = self._inside(address, size)
            for i in reversed(inside):
                defined, unknown = effect(i, self._count_of(i))
                undefined |= unknown & open_flags
                open_flags &= ~(defined | unknown)
                if not open_flags:
                    return undefined
        return undefined

    def _inside(self, address: int, size: int) -> list[Any]:
        out, at = [], address
        while at < address + size and at in self.insns:
            out.append(self.insns[at])
            at += self.insns[at].size
        return out

    def _count_of(self, insn: Any) -> int:
        if not intel.counted(insn.mnemonic):
            return 1
        last = insn.operands[-1]
        if last.type == X.X86_OP_IMM:
            return last.imm if len(insn.operands) > 1 else 1
        if len(insn.operands) == 1 or insn.reg_name(last.reg) != "cl":
            return 1
        return self.counts.get(insn.address, 1)
