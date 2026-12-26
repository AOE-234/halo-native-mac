"""Whole functions out of a DLL: which ones can be compared alone, their inputs, and states saved from play."""

import itertools
import json
import random
import struct
from dataclasses import dataclass
from functools import cache
from pathlib import Path
from typing import Any

from . import intel, units
from .forms import Ranges, load, walk
from .reference import GPR, STOP, WORD, C, Case, Region, X, pefile

PAGE = 0x4000
BUFFERS, BUFFER = 8, 0x4000
SCRATCH = units.SCRATCH
RSP = units.MIDDLE - 8  # as after a call: 8 past a multiple of 16


@dataclass
class Function:
    start: int  # place in the DLL
    ranges: Ranges
    insns: dict[int, Any]
    calls: set[int]
    alone: bool  # nothing in it needs the app or an exception


class Library:
    def __init__(self, path: str, base: int) -> None:
        self.path, self.base, self.image = path, base, load(path)
        self.md = C.Cs(C.CS_ARCH_X86, C.CS_MODE_64)
        self.md.detail = True
        self.pieces: dict[int, Ranges] = dict(self.image["functions"])

    def relocated(self) -> bytes:
        """The image as Windows would load it at the test's address, without imports."""
        pe = pefile.PE(self.path, fast_load=True)
        mem = bytearray(self.image["mem"])
        move = self.base - pe.OPTIONAL_HEADER.ImageBase
        d = pe.OPTIONAL_HEADER.DATA_DIRECTORY[5]
        at = d.VirtualAddress
        while at < d.VirtualAddress + d.Size:
            page, size = struct.unpack_from("<2I", mem, at)
            if size < 8:
                break
            for e in struct.unpack_from(f"<{(size - 8) // 2}H", mem, at + 8):
                if e >> 12 == 10:
                    p = page + (e & 0xFFF)
                    struct.pack_into("<Q", mem, p, struct.unpack_from("<Q", mem, p)[0] + move & WORD)
            at += size
        return bytes(mem).ljust(-(-len(mem) // PAGE) * PAGE, b"\0")

    def sections(self) -> list[list]:
        pe = pefile.PE(self.path, fast_load=True)
        return [[s.Name.rstrip(b"\0").decode(), s.VirtualAddress, max(s.Misc_VirtualSize, s.SizeOfRawData), s.Characteristics] for s in pe.sections]

    @cache  # noqa: B019 - one library per run
    def function(self, start: int) -> Function | None:
        ranges = self.pieces.get(start)
        if ranges is None:
            inside = any(a <= start < b for a, b, _ in self.image["entries"])
            if inside or not any(a <= start < b for a, b in self.image["code"]):
                return None
            after = min((e[0] for e in self.image["entries"] if e[0] > start), default=start + 0x1000)
            ranges = [(start, min(after, start + 0x1000))]
        seen, calls, _ = walk(self.image["mem"], self.md, start, ranges)
        if start not in seen:
            return None
        if start not in self.pieces:
            ranges = [(start, max(a + i.size for a, i in seen.items()))]
        bad = units.BY_APP | {"ldmxcsr", "int3", "int", "ud2"}
        alone = not any(intel.plain(i.mnemonic) in bad or i.mnemonic == "call" and i.operands[0].type != X.X86_OP_IMM for i in seen.values())
        return Function(start, ranges, seen, calls, alone and not self._handler(start))

    @cache  # noqa: B019
    def _handlers(self) -> set[int]:
        mem = self.image["mem"]
        return {start for start, _, unwind in self.image["entries"] if mem[unwind] >> 3 & 3}

    def _handler(self, start: int) -> bool:
        return start in self._handlers()

    def closure(self, start: int, most: int = 24) -> list[Function] | None:
        """The function and everything it calls directly. None when that needs the app or gets too large."""
        out: dict[int, Function] = {}
        todo = [start]
        while todo:
            s = todo.pop()
            if s in out:
                continue
            f = self.function(s)
            if f is None or not f.alone or len(out) >= most:
                return None
            out[s] = f
            todo += f.calls
        return [out[start], *(out[k] for k in sorted(out) if k != start)]

    def decoded(self, functions: list[Function]) -> list[Any]:
        """The same instructions at the address they are tested at."""
        out = []
        for f in functions:
            for at, i in sorted(f.insns.items()):
                out.append(next(self.md.disasm(bytes(i.bytes), self.base + at, 1)))
        return out

    def parts(self, functions: list[Function]) -> list[tuple[int, bytes]]:
        return [(self.base + a, self.image["mem"][a:b]) for f in functions for a, b in f.ranges]


def pointer(rng: random.Random) -> int:
    return SCRATCH + rng.randrange(BUFFERS) * BUFFER + rng.randrange(BUFFER // 32) * 16


def contents(rng: random.Random, size: int) -> bytes:
    """Memory as engine data tends to look: addresses, small numbers, floats, zeros."""
    out = []
    for _ in range(size // 8):
        k = rng.random()
        if k < 0.3:
            v = pointer(rng)
        elif k < 0.5:
            v = rng.randrange(64)
        elif k < 0.6:
            v = 0
        elif k < 0.9:
            v = units.number(rng, "f32") & WORD
        else:
            v = rng.getrandbits(64)
        out.append(v)
    return struct.pack(f"<{len(out)}Q", *out)


def regions(image: str, size: int, rng: random.Random, variants: int = 8) -> list[Region]:
    return [
        Region(units.BASE, size, [], image),
        Region(SCRATCH, BUFFERS * BUFFER, [contents(rng, BUFFERS * BUFFER) for _ in range(variants)]),
        Region(units.STACK, units.STACK_SIZE, [contents(rng, units.STACK_SIZE) for _ in range(variants)]),
        Region(units.GS, units.GS_SIZE, [contents(rng, units.GS_SIZE)]),
    ]


def make(_n: int, rng: random.Random, variants: int = 8) -> Case:
    regs = [pointer(rng) if rng.random() < (0.75 if i in (1, 2, 8, 9) else 0.3) else units.integer(rng) for i in range(16)]
    if rng.random() < 0.15:
        a, b = rng.sample((1, 2, 8, 9), 2)
        regs[a] = regs[b]
    regs[4] = RSP
    ymm = [units.number(rng, rng.choice(("f32", "f32", "f64"))) | units.number(rng, "f32") << 128 for _ in range(16)]
    flags = 0x202 | rng.getrandbits(16) & intel.STATUS
    return Case(0, regs, flags, ymm, (0, rng.randrange(variants), rng.randrange(variants), 0), [(RSP, STOP)])


class BadState(Exception):
    """A saved state that may not be used."""


@dataclass
class State:
    name: str
    function: int
    base: int
    gs: int
    regions: list[Region]
    case: Case


def state(file: Path, dll_sha256: str) -> State:
    """Reads NAME.json with its memory files. The layout is in README.md."""
    d = json.loads(file.read_text())
    if d.get("schema") != 1 or d.get("dll_sha256") != dll_sha256:
        raise BadState(f"{file}: not schema 1, or from another DLL")
    places = []
    for m in d["memory"]:
        data = (file.parent / Path(m["file"]).name).read_bytes()
        at = int(m["address"], 0)
        if at % PAGE or len(data) % PAGE or not data:
            raise BadState(f"{file}: {m['address']} is not made of whole 16 KB pages")
        places.append(Region(at, len(data), [data]))
    places.sort(key=lambda r: r.address)
    base = int(d["image_base"], 0)
    if any(a.address + a.size > b.address for a, b in itertools.pairwise(places)) or not places or not any(r.address == base for r in places):
        raise BadState(f"{file}: memory overlaps, or the image itself is missing")
    regs = [int(d["registers"][n], 0) for n in GPR]
    vectors = [int(v, 0) for v in d["vectors"]]
    if len(vectors) != 16 or not any(r.address <= regs[4] < r.address + r.size for r in places):
        raise BadState(f"{file}: needs 16 vector registers and the stack's memory")
    case = Case(0, regs, int(d["registers"]["rflags"], 0), vectors, (0,) * min(8, len(places)), [(regs[4], STOP)])
    return State(file.stem, int(d["function"], 0), base, int(d["gs_base"], 0), places, case)
