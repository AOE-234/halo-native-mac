"""convert/engine.py for halo1.dll, with what this release needs. Takes the same arguments; B is the build folder.

* Switches that convert/flow.py loses, and four tail calls through an object's functions, by address. Only for the release
  whose checksum is in games-prep/inventory.json.
* An access below Windows' first 64 KiB is a guest access violation, never a read of the Mac's memory.
"""

import json
import os
import pathlib
import struct
import sys
from typing import Any

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "convert"))

import engine
import flow
import lift
from capstone import x86_const as X

NAME = "halo1.dll"
# Jump tables: how many places each has, by its address.
TABLES = {
    0x8EAD0: 6, 0x8F9A0: 16, 0xB06E8: 18, 0xE7564: 9, 0xE9328: 9, 0xE9430: 3, 0x12F41C: 6, 0x131240: 6, 0x131398: 6,
    0x226688: 3, 0x365738: 9, 0x37F0F4: 7, 0x5DB74C: 7, 0xF5BBF0: 8, 0x111D604: 16, 0x111D644: 16, 0x111D684: 16,
    0x111D6C4: 16, 0x1165758: 13, 0x1176AB0: 16, 0x1176AF0: 16, 0x1497E40: 8, 0x1497E60: 8, 0x1551A4C: 9,
}  # fmt: skip
# Tables with a table of bytes behind them: how many bytes.
REMAPS = {0xE7564: 53, 0xE9328: 53, 0xE9430: 34, 0x226688: 42, 0xF5BBF0: 64}
# Jumps whose found places are replaced: flow.py believes a limit found for one value of the next value in the
# same register, and so sees too few places.
REPLACED = {0xE7498, 0xE9265, 0xE9402, 0x22664D, 0xF5BA9F}
TAILS = {
    0x15D60A6: ("qword ptr [r10 + rax*8 + 0x4b8]",),
    0xD55D6D: ("qword ptr [rax + rcx]", "qword ptr [rax + rcx + 0x188]"),
    0xD55D89: ("qword ptr [rax + rcx]", "qword ptr [rax + rcx + 0x188]"),
}

_init, _follow, _leaves = flow.Flow.__init__, flow.Flow.follow, flow.Flow.leaves
_lift_fn_insn = lift.Lifter.lift_insn


def init(self: Any, img: Any, md: Any, gpr: Any) -> None:
    _init(self, img, md, gpr)
    inventory = json.loads(pathlib.Path(os.environ["B"], "games-prep/inventory.json").read_text())
    if img.name != NAME or img.sha256 != inventory["inventory"]["modules"]["halo1/" + NAME]["sha256"]:
        raise ValueError(f"{img.name}: not the release these addresses are from")


def follow(self: Any, by: dict[int, Any], start: int, more: Any, cases: dict[int, set[int]]) -> Any:
    found = _follow(self, by, start, more, cases)
    for a, old in found.items():
        if old and a - self.img.base not in REPLACED:
            continue
        for p in range(a - 16, a):
            i = by.get(p)
            if not i or i.mnemonic != "mov" or i.operands[1].type != X.X86_OP_MEM:
                continue
            m = i.operands[1].mem
            count = TABLES.get(m.disp)
            if count and m.scale == 4 and m.index and i.operands[1].size == 4:
                values = struct.unpack_from(f"<{count}I", self.img.mem, m.disp)
                if m.disp in REMAPS:
                    first = m.disp + count * 4
                    if set(self.img.mem[first : first + REMAPS[m.disp]]) != set(range(count)):
                        raise ValueError(hex(m.disp))
                found[a] = {self.img.base + x for x in values}
    return found


def leaves(self: Any, i: Any, s: Any) -> bool:
    if _leaves(self, i, s):
        return True
    return s.regs.get("rsp") == ("sp", 0) and i.op_str in TAILS.get(i.address - self.img.base, ())


def lift_insn(self: Any, insn: Any, local_labels: set[int]) -> list[str]:
    lines = _lift_fn_insn(self, insn, local_labels)
    if insn.mnemonic in ("lea", "nop") or insn.mnemonic.startswith("prefetch"):
        return lines
    for op in insn.operands:
        low = op.type == X.X86_OP_MEM and not (op.mem.base or op.mem.index or op.mem.segment)
        if low and 0 <= op.mem.disp < 65536 and any("Y0_LD" in s or "Y0_ST" in s for s in lines):
            return [f"y0_fault(c,0x{insn.address:x}ULL,0xC0000005u);return;"]
    return lines


flow.Flow.__init__ = init
flow.Flow.follow = follow
flow.Flow.leaves = leaves
lift.Lifter.lift_insn = lift_insn

if __name__ == "__main__":
    sys.setrecursionlimit(10000)
    engine.main()
