"""Whole functions in the form the engine gets, against Unicorn:  whole.py REFEREE_FOLDER (then what l2_check.py takes)

The referee's L2 compares everything. The engine's form leaves out what Windows' rules do not promise after a return, so
only that is not compared here: status flags, rcx rdx r8 to r11, xmm1 to xmm5, the upper vector halves (and xmm6 to xmm15 with
the converter's --inner), and the stack
below the function's own arguments. Everything else has to be equal: rax, xmm0, every kept register, all other memory.
"""
import os
import re
import sys
from typing import Any

sys.dont_write_bytecode = True
sys.path.insert(0, sys.argv.pop(1))
import l2_check  # ty: ignore[import-not-found]
from code_compare import functions, trial, units  # ty: ignore[import-not-found]

NOT_PROMISED = re.compile(rf"flag |(rcx|rdx|r8|r9|r10|r11|xmm{r'[1-9][0-5]?' if '--inner' in ' '.join(sys.argv) else '[1-5]'}|ymm\d+ upper half): ")
ON_STACK = re.compile(r"memory stack\+0x([0-9a-f]+): ")
ARGUMENTS = functions.RSP + 0x28 - units.STACK
everything = trial.differences


def promised(*a: Any) -> list[str]:
    out = []
    for d in everything(*a):
        place = ON_STACK.match(d)
        if not (NOT_PROMISED.match(d) or place and int(place[1], 16) < ARGUMENTS):
            out.append(d)
    return out


trial.differences = promised
if "HN_JOBS" in os.environ:  # fewer processes than the referee takes by itself, where the Mac is shared. It judges the same
    l2_check.JOBS = int(os.environ["HN_JOBS"])
if __name__ == "__main__":
    sys.exit(l2_check.main())
