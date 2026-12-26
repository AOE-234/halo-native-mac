"""FEX's published answers (its unittests/ASM), used to test the referee's own reference.

Each test is NAME.asm with a CONFIG block of expected registers, and NAME.bin, the same file assembled with
"nasm -f bin". They sit below 4 GB, where a Mac program cannot put anything, so the converted code cannot run
them itself. L1 shows converted = reference, this shows reference = FEX's answers. Neither the tests nor nasm
are on this Mac today, so only a hand-made example has gone through this file.
"""

import json
import re
from pathlib import Path

from .reference import (
    GPR,
    GPR_ID,
    MXCSR,
    STACK_FOR_FEX,
    YMM_ID,
    Machine,
    NoReference,
    R,
    Region,
    Rejected,
    U,
)

CODE = 0x10000
CONFIG = re.compile(r"%ifdef CONFIG\s*(\{.*?\})\s*%endif", re.DOTALL)


def values(v: str | list[str]) -> int:
    return sum(int(x, 0) << 64 * i for i, x in enumerate(v if isinstance(v, list) else [v]))


def one(asm: Path) -> str:
    """Empty when the reference gives FEX's answers, otherwise what differs. Raises when it cannot be run."""
    found = CONFIG.search(asm.read_text())
    binary = asm.with_suffix(".bin")
    if not found or not binary.is_file():
        raise Rejected("no CONFIG block" if not found else "not assembled")
    config = json.loads(found[1])
    if config.get("Mode") == "32BIT":
        raise Rejected("32-bit")
    code = binary.read_bytes()
    size = (len(code) + 0xFFF) & ~0xFFF
    regions = [Region(CODE, size, [code.ljust(size, b"\0")]), Region(STACK_FOR_FEX, 0x100000, [bytes(0x100000)])]
    regions += [Region(int(a, 0), (int(n, 0) + 0xFFF) & ~0xFFF, [bytes((int(n, 0) + 0xFFF) & ~0xFFF)]) for a, n in config.get("MemoryRegions", {}).items()]
    m = Machine(regions, 0)
    m.allow([(CODE, code)])
    m.uc.reg_write(R.UC_X86_REG_RSP, STACK_FOR_FEX + 0x80000)
    m.uc.reg_write(R.UC_X86_REG_MXCSR, MXCSR)
    m.uc.emu_start(CODE, CODE + len(code), count=1_000_000)
    if m.trouble:
        raise m.trouble[0]
    for name, v in config.get("RegData", {}).items():
        want, n = values(v), name.upper()
        if n.lower() in GPR:
            got = m.uc.reg_read(GPR_ID[GPR.index(n.lower())])
        elif n[:3] in ("XMM", "YMM"):
            got = m.uc.reg_read(YMM_ID[int(n[3:])]) & (1 << 64 * len(v)) - 1
        else:
            raise Rejected(f"expects {name}")
        if got != want:
            return f"{name}: FEX {want:#x}, reference {got:#x}"
    return ""


def check(folder: Path) -> dict:
    report: dict = {"checked": 0, "wrong": {}, "not_run": {}}
    for asm in sorted(folder.rglob("*.asm")):
        name = str(asm.relative_to(folder))
        try:
            found = one(asm)
        except (Rejected, NoReference, U.UcError) as e:
            report["not_run"][name] = str(e)
            continue
        report["checked"] += 1
        if found:
            report["wrong"][name] = found
    return report
