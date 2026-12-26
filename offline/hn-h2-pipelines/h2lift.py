"""Only for this release. Add known switch extents to the shared converter's flow analysis."""

import struct
import sys
from pathlib import Path
from typing import Any
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "convert"))
import engine
import flow
import liftfn

ENGINE = "de65b4f4fdbf3f0a5eab7431fe530da17dd815599182dfd6ae9b7e21cf171946"
MOPP = "0d30c5f09bff2a204da07b05ee2132b03dd4f456d92a79a589d5e133806f7608"
# Jump -> (RVA of dword table, number of entries). The first two use a
# sign-extended index or a register kept across a private call. The two
# unchecked enum tables run exactly to the end of the unwind range. The
# compact byte maps at 59e460, 5a1964 and 73c3d8 select 3, 9 and 7 cases.
# Keep every table target. The converter still checks that each is inside
# the function, follows every arm and dispatches unexpected destinations.
TABLES = {
    0xA3BD5: (0xA3C34, 7),
    0xBDFF5: (0xBE1A4, 12),
    0x3140B: (0x3145C, 6),
    0xC0F0A: (0xC10D0, 6),
    0x3A84F3: (0x3A8898, 7),
    0x3A88EE: (0x3A8DC0, 7),
    0x59E2DE: (0x59E454, 3),
    0x5A1880: (0x5A1940, 9),
    0x615C26: (0x6161D4, 22),
    0x615EFC: (0x61622C, 11),
    0x73C303: (0x73C3BC, 7),
    0x82084C: (0x820BDC, 7),
}


class Tables(flow.Flow):
    def leaves(self, i: Any, s: flow.State) -> bool:
        # MOPP CRT thunks tail-call either a global callback or an IAT slot.
        if (
            self.img.sha256 == MOPP
            and i.op_str == "rax"
            and s.regs.get("rsp") == ("sp", 0)
        ):
            at = i.address - self.img.base
            prefix = self.img.mem[at - 16 : at]
            if (
                prefix[:3] == b"\x48\x8b\x05"
                and prefix[7:10] == b"\x48\x33\x05"
                and prefix[-2:] == b"\x74\x03"
            ):
                return True
        # Leaf tail-call through a 72-byte record array at e12f78. No stack
        # frame. Relocations name the functions. Dispatch still checks the address.
        if self.img.sha256 == ENGINE and i.address - self.img.base == 0x7DA8C4:
            return (
                s.regs.get("rsp") == ("sp", 0) and i.op_str == "qword ptr [rax + rcx*8]"
            )
        return super().leaves(i, s)

    def step(self, i: Any, m: str, s: flow.State) -> None:
        super().step(i, m, s)
        # A 32-bit unsigned compare against a small positive value also
        # bounds a sign-extended word used as a full-width index.
        if m == "cmp" and s.compare and i.operands[0].type == flow.X.X86_OP_REG:
            reg = self.gpr(i.operands[0].reg)
            v = s.regs.get(reg[0]) if reg and reg[1] == 4 else None
            if (
                0 <= s.compare[2] < 128
                and v
                and v[0] == "id"
                and v[2] in (("s", 1), ("s", 2), ("s", 4))
            ):
                s.compare = (v, 4, s.compare[2])
        # A second import call produces a different value from the first.
        # Reusing the entry name would carry over the earlier -1 bound.
        if self.img.sha256 == ENGINE and i.address - self.img.base in (
            0x59E2AF,
            0x5A1855,
            0x73C2DC,
        ):
            key = (i.address, "rax", "z", 4)
            s.bounds.pop(key, None)
            s.regs["rax"] = ("id", key, None)

    def follow(
        self, by: Any, start: int, more: Any, cases: Any
    ) -> dict[int, set[int] | None]:
        found = super().follow(by, start, more, cases)
        if self.img.sha256 in (ENGINE, MOPP):
            # MOPP memmove: counts 0..16, then the alignment remainder.
            tables = TABLES if self.img.sha256 == ENGINE else {0x96A1: (0x96A3, 17)}
            for jump, targets in found.items():
                key = jump - self.img.base
                if key in tables:
                    at, count = tables[key]
                    words = struct.unpack_from(f"<{count}I", self.img.mem, at)
                    known = {self.img.base + word for word in words}
                    if targets and not targets <= known:
                        raise ValueError(f"unexpected target at {key:#x}")
                    found[jump] = known
        return found

    def decode(self, a: int) -> Any:
        insn = super().decode(a)
        # The bounds failure calls 9840c4 -> 9840d8 (fastfail 8 or
        # TerminateProcess). Its padding nop borders the switch data.
        # Guard any unexpected return with the converter's fault path.
        if a == self.img.base + 0x5AF12B and self.img.sha256 == ENGINE:
            if insn.mnemonic != "nop":
                raise ValueError("changed bounds failure padding")
            return next(self.md.disasm(b"\xcc", a, count=1))
        return insn


if __name__ == "__main__":
    sys.setrecursionlimit(10000)
    with patch.object(liftfn, "Flow", Tables):
        engine.main()
