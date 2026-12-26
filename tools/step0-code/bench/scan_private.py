"""Runs the private-stack rule over every function of a DLL. usage: scan_private.py DECANTER_RECOMP DLL"""
import collections
import importlib
import multiprocessing
import sys
from typing import Any

import private_stack


def _call(part: int) -> Any:
    return globals()["one"](part)


def main(recomp: str, dll: str) -> None:
    sys.path.insert(0, recomp)
    y0pe: Any = importlib.import_module("y0pe")
    safe = private_stack.install(importlib.import_module("liftfn"))
    img = y0pe.Image(dll)
    functions = img.functions()[0]
    parts = 64
    global one  # ty: ignore[unresolved-global]

    def one(part: int) -> dict[str, int]:
        lifter = safe(img)
        for f in functions[part::parts]:
            insns = [i for b, e in [(f["start"], f["end"]), *f["chunks"]] for i in lifter.disasm_range(b, e)]
            if insns:
                lifter.private_insns(insns, {i.address for i in insns}, img.base + f["start"], bool(f["unwind"]["flags"] & 3))
        return lifter.stats

    total: collections.Counter[str] = collections.Counter()
    with multiprocessing.get_context("fork").Pool(8) as pool:
        for stats in pool.imap_unordered(_call, range(parts)):
            total.update(stats)
    del total["pushes_plain"]  # only counted while converting
    print(dll.rsplit("/", 1)[-1], dict(total))


if __name__ == "__main__":
    main(*sys.argv[1:])
