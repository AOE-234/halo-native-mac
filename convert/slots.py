"""The C of accesses to a stack frame that is held in C variables. frames.py decides which frames are."""
import dataclasses
import re
from typing import Any

from capstone import x86_const as X

WRITE = 2  # capstone's CS_AC_WRITE
SIZES = {"uint8_t": 1, "int8_t": 1, "uint16_t": 2, "int16_t": 2, "uint32_t": 4, "int32_t": 4, "float": 4, "uint64_t": 8, "int64_t": 8, "double": 8, "y0_xmm": 16}
MARKED = re.compile(r"Y0_(LD|ST)\((\w+),\(@F(-?\d+)@\)")
AT_RSP = re.compile(r"Y0_(LD|ST)\(uint64_t,c->rsp(?=[,)])")


class NotLocal(Exception):
    """The C of an instruction reaches memory in a way the frame cannot follow."""


@dataclasses.dataclass
class Plan:
    below: int  # bytes under the entry stack pointer
    memory: dict[int, int]  # instruction -> offset of its memory operand, where that is in the frame
    size: dict[int, int]  # instruction -> size of that operand
    stack: dict[int, int]  # push and pop -> offset of the slot
    real: set[int]  # loads that must come from the real stack
    through: bool  # stores go to the real stack as well


def stores(i: Any, m: str) -> bool:
    """Whether it surely writes all of its memory operand."""
    return m not in ("cmp", "test", "call", "push", "bt") and not m.startswith("cmpxchg") and i.operands[0].type == X.X86_OP_MEM \
        and (bool(i.operands[0].access & WRITE) or m.startswith("mov"))


def only_stores(i: Any, m: str) -> bool:
    return stores(i, m) and m.lstrip("v").startswith("mov")


def into_frame(line: str, a: int, m: str, p: Plan) -> str:
    """Rewrites the C of one instruction so that its accesses to the frame use the variables."""
    load, store = "R" if a in p.real else "F", "W" if p.through else "F"
    if a in p.stack:
        line = AT_RSP.sub(lambda x: f"Y0_{x[1]}{load if x[1] == 'LD' else store}(uint64_t,({p.stack[a]})", line)
    elif m == "call":
        line = re.sub(r"Y0_RETCHECK\([^()]*\);", "", line)
    elif AT_RSP.search(line):
        raise NotLocal

    def go(x: re.Match[str]) -> str:
        if SIZES.get(x[2], 99) > p.size[a]:
            raise NotLocal
        return f"Y0_{x[1]}{load if x[1] == 'LD' else store}({x[2]},({x[3]})"
    line = MARKED.sub(go, line)
    if "@F" in line:
        raise NotLocal
    return line


def check_stores(lines: list[str], i: Any, a: int, m: str, p: Plan) -> None:
    """An instruction counted as storing all of its operand must do so in C too."""
    if a in p.memory and stores(i, m):
        done = sum(SIZES[t] for x in lines for t in re.findall(r"Y0_ST[WF]\((\w+),\(-?\d+\)", x))
        if done < p.size[a]:
            raise NotLocal
