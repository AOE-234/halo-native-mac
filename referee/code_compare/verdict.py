"""Compares one result with the reference and says exactly what differs."""

import re

from . import intel
from .native import Result
from .reciprocals import allowed
from .reference import GPR, LOW, Outcome, Region


def _bits(a: int, b: int) -> str:
    d = a ^ b
    places = [i for i in range(d.bit_length()) if d >> i & 1]
    return ("bit " if len(places) == 1 else "bits ") + ",".join(map(str, places[:6])) + (f" and {len(places) - 6} more" if len(places) > 6 else "")


def place(address: int, regions: list[Region], names: tuple[str, ...]) -> str:
    for r, n in zip(regions, names):
        if r.address <= address < r.address + r.size:
            return f"{n}+{address - r.address:#x}"
    return f"{address:#x}"


# What Windows' rules let a caller use after a function has returned (ruling 12).
KEPT = {"rax", "rbx", "rsp", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15"}
KEPT_VECTORS = {0, *range(6, 16)}


def differences(want: Outcome, got: Result, regions: list[Region], names: tuple[str, ...], returned: bool = False) -> list[str]:
    """Empty when nothing that counts differs.

    For one instruction (L1) that is everything except flags that Intel leaves undefined. With returned (L2), it is
    what the caller of a finished function may still use.
    """
    if got.status != "returned":
        return [f"the converted code {got.status if got.status != 'fault' else 'faults'}: {got.why}"]
    out = []
    for n, a, b in zip(GPR, want.regs, got.regs):
        if a != b and (n in KEPT or not returned):
            out.append(f"{n}: Intel {a:#x}, converted {b:#x} ({_bits(a, b)})")
    care = intel.DF if returned else (intel.STATUS | intel.DF) & ~want.undefined
    if (want.flags ^ got.flags) & care:
        for n, f in intel.FLAGS.items():
            if (want.flags ^ got.flags) & care & f:
                out.append(f"flag {n}: Intel {int(bool(want.flags & f))}, converted {int(bool(got.flags & f))} (rflags bit {f.bit_length() - 1})")
    for i, v in enumerate(want.ymm):
        low = int.from_bytes(got.vectors[16 * i : 16 * i + 16], "little")
        high = int.from_bytes(got.vectors[256 + 16 * i : 272 + 16 * i], "little")
        if v & LOW != low and (i in KEPT_VECTORS or not returned):
            out.append(f"xmm{i}: Intel {v & LOW:032x}, converted {low:032x} ({_bits(v & LOW, low)})")
        if v >> 128 != high and not returned:
            out.append(f"ymm{i} upper half: Intel {v >> 128:032x}, converted {high:032x} ({_bits(v >> 128, high)})")
    if (want.mxcsr ^ got.mxcsr) & 0xFFC0:  # the six "has happened" bits are not kept by converted code (RULINGS.md)
        out.append(f"mxcsr: Intel {want.mxcsr:#x}, converted {got.mxcsr:#x} ({_bits(want.mxcsr, got.mxcsr)})")
    if want.memory != got.memory:
        top = want.regs[4]
        dead = next((range(r.address, top) for r in regions if r.address <= top < r.address + r.size), range(0)) if returned else range(0)
        for a in sorted(want.memory.keys() | got.memory.keys()):
            if a in dead:
                continue
            x, y = want.memory.get(a), got.memory.get(a)
            if a in want.loose:
                bits, was = want.loose[a]
                if not ((was if x is None else x) ^ (was if y is None else y)) & ~bits:
                    continue
            if x != y:
                was = "unchanged" if x is None else f"{x:016x}"
                now = "unchanged" if y is None else f"{y:016x}"
                more = f" ({_bits(x, y)})" if x is not None and y is not None else ""
                out.append(f"memory {place(a, regions, names)}: Intel {was}, converted {now}{more}")
    return out


def reciprocal_limits(op: str, count: int, source: int, got: int) -> list[str]:
    """Without the recorded table a reciprocal can only be held to Intel's error limit."""
    out = []
    for i in range(count):
        x, y = source >> 32 * i & 0xFFFFFFFF, got >> 32 * i & 0xFFFFFFFF
        if not allowed(op, x, y):
            out.append(f"{op} of {x:08x}: {y:08x} is outside Intel's limit")
    return out


def subject(difference: str) -> str:
    """The register, flag or place a difference is about."""
    return re.split(r": ", difference, maxsplit=1)[0]
