"""convert/engine.py with one more kind of computed jump, for halo4.dll and groundhog.dll. Takes the same arguments.

  lea B, [image base] ... mov R32, [B + index*4 + PLACES] ; add R, B ; jmp R

convert/flow.py loses these when the index's limit is out of its sight (sign-extended first, checked by a search, or not
checked at all). The places are read from the table in the DLL: as many as the `cmp index, N` / `ja` before it says, up
to the table of bytes that indexes it if there is one, and otherwise for as long as they stay inside the function. A
place too few would stop loudly in the game, because the converted code still computes the address and looks it up. A
jump of any other shape stays unanswered, and the build stops on it as before. It has not been moved into
convert/flow.py, where it would belong.
"""

import bisect
import itertools
import pathlib
import sys
from typing import Any

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "convert"))

import engine
import flow
from capstone import x86_const as X

MOST = 4096  # no switch is longer
_follow = flow.Flow.follow


def wide(name: str) -> str:
    """The 64-bit register that holds this one."""
    if name.startswith("e"):
        return "r" + name[1:]
    return name.removesuffix("d") if name.startswith("r") and name.endswith("d") else name


def ranges_of(img: Any, address: int) -> list[tuple[int, int]]:
    """The addresses of the function (all its pieces) that holds this one, by the DLL's unwind data."""
    if not hasattr(img, "pieces"):
        functions = img.functions()[0]
        img.pieces = sorted(
            (img.base + b, img.base + e, [(img.base + x, img.base + y) for x, y in ((f["start"], f["end"]), *f["chunks"])])
            for f in functions
            for b, e in ((f["start"], f["end"]), *f["chunks"])
        )
    k = bisect.bisect_right(img.pieces, (address, 1 << 64)) - 1
    if k >= 0 and address < img.pieces[k][1]:
        return img.pieces[k][2]
    # A function without unwind data lies between two that have some.
    if 0 <= k < len(img.pieces) - 1:
        return [(img.pieces[k][1], img.pieces[k + 1][0])]
    return []


def switch(img: Any, before: list[Any], everywhere: dict[int, Any]) -> set[int] | None:
    """Where the jump at the end of `before` (instructions in a row) can go, or None if it is not this shape."""
    if len(before) < 3:
        return None
    jump, add, load = before[-1], before[-2], before[-3]
    if [i.mnemonic for i in (jump, add, load)] != ["jmp", "add", "mov"]:
        return None

    def reg(i: Any, n: int) -> str:
        o = i.operands[n]
        return wide(i.reg_name(o.reg)) if o.type == X.X86_OP_REG else ""

    place, base, table = reg(add, 0), reg(add, 1), load.operands[1]
    if (
        not place
        or not base
        or reg(jump, 0) != place
        or reg(load, 0) != place
        or load.operands[0].size != 4
        or table.type != X.X86_OP_MEM
        or table.mem.scale != 4
        or wide(load.reg_name(table.mem.base)) != base
    ):
        return None
    # The base register must be given the image's address somewhere in this function, and only that way by `lea`.
    leas = [
        i.address + i.size + i.operands[1].mem.disp
        for i in everywhere.values()
        if i.mnemonic == "lea" and reg(i, 0) == base and i.reg_name(i.operands[1].mem.base) == "rip"
    ]
    if set(leas) != {img.base}:
        return None
    ranges = ranges_of(img, jump.address)
    if not ranges:
        return None
    index, room = wide(load.reg_name(table.mem.index)), MOST
    start = img.base + table.mem.disp
    for k in range(len(before) - 4, max(len(before) - 16, 0) - 1, -1):
        i = before[k]
        if i.mnemonic == "movzx" and reg(i, 0) == index and i.operands[1].type == X.X86_OP_MEM and i.operands[1].size == 1:
            bytes_at = img.base + i.operands[1].mem.disp
            if bytes_at > start:
                room = min(room, (bytes_at - start) // 4)
            index = wide(i.reg_name(i.operands[1].mem.index))
        elif i.mnemonic in ("mov", "movsx", "movsxd") and reg(i, 0) == index and reg(i, 1):
            index = reg(i, 1)
        elif i.mnemonic == "cmp" and reg(i, 0) == index and i.operands[1].type == X.X86_OP_IMM:
            # With a table of bytes between, N limits the bytes, not the places.
            limits_places = before[k + 1].mnemonic == "ja" and all(x.mnemonic != "movzx" for x in before[k + 1 : -3])
            if limits_places and 0 <= i.operands[1].imm < room:
                room = i.operands[1].imm + 1
            break
    places = set()
    for n in range(room):
        at = start - img.base + 4 * n
        if not 0 <= at <= img.size - 4:
            break
        t = img.base + img.u32(at)
        if not any(low <= t < high for low, high in ranges):
            break
        places.add(t)
    return places or None


def follow(self: Any, by: dict[int, Any], start: int, more: Any, cases: dict[int, set[int]]) -> Any:
    found = _follow(self, by, start, more, cases)
    order = sorted(by)
    for n, a in enumerate(order):
        if by[a].mnemonic != "jmp" or found.get(a) or by[a].operands[0].type != X.X86_OP_REG:
            continue
        row = [by[x] for x in order[max(n - 20, 0) : n + 1]]
        if any(i.address + i.size != j.address for i, j in itertools.pairwise(row)):
            # Only an unbroken run counts: keep its end.
            cut = max(k + 1 for k, (i, j) in enumerate(itertools.pairwise(row)) if i.address + i.size != j.address)
            row = row[cut:]
        places = switch(self.img, row, by)
        if places:
            found[a] = places
    return found


flow.Flow.follow = follow

if __name__ == "__main__":
    sys.setrecursionlimit(10000)
    engine.main()
