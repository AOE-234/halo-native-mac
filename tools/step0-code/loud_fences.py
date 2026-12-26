"""Makes decanter stop loudly at mfence instead of dropping it.

decanter turns mfence into nothing. Intel's own order lets a later load pass an earlier store, and
mfence is what forbids that, so neither the chip's Intel-order switch nor ordered loads and stores
make up for losing it. Here it counts as an unconverted instruction: the audit lists it and the
converted code stops there and names it. (lfence and sfence add nothing to Intel's order between
ordinary loads and stores, so they may stay empty.)
"""
from typing import Any


def install(lift: Any) -> None:
    original = lift.Lifter.lift_insn

    def lift_insn(self: Any, insn: Any, local_labels: Any) -> Any:
        if insn.mnemonic.split(" ")[-1] == "mfence":
            raise lift.Unsupported("full memory barrier")
        return original(self, insn, local_labels)

    lift.Lifter.lift_insn = lift_insn
