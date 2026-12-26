"""How far the frame proofs reach over a whole engine. usage: engine_frames.py JOB1_BENCH_TOOLS DECANTER_RECOMP DLL"""
import collections
import importlib
import multiprocessing
import pathlib
import sys
from typing import Any

lifter: Any = None
funcs: Any = None


def one(start: int) -> Any:
    f, base = funcs[start], lifter.img.base
    insns = [i for b, e in [(f["start"], f["end"]), *f["chunks"]] for i in lifter.disasm_range(b, e)]
    if not insns:
        return {"no code": 1}
    n: Any = {"functions": 1, "instructions": len(insns)}
    if f["unwind"]["flags"] & 3:
        return n | {"with exception handler": 1}
    by = {i.address: i for i in insns}
    if base + start not in by:
        return n | {"odd start": 1}
    jumps = any(i.mnemonic == "jmp" and i.operands[0].type != lifter.lift_X.X86_OP_IMM for i in insns)
    kept = lifter.reached(by, base + start)
    if jumps and kept is not None:
        n["freed from a false jump-anywhere"] = 1
    lifter.frame_private = False
    lifter.exact_won = 0
    try:
        old = not lifter.frame_gets_out(by, base + start)
        lifter.private_insns(insns, set(by), base + start, False)
    except RecursionError:
        return n | {"too deep": 1}
    n["frame private, Job 1's rule"] = old
    n["frame private, with offsets followed"] = old or lifter.frame_private
    n["frame can be local variables"] = lifter.local[start]
    return n


def main(tools: str, recomp: str, dll: str) -> None:
    global lifter, funcs
    sys.dont_write_bytecode = True
    sys.path[:0] = [tools, recomp, str(pathlib.Path(__file__).parent)]
    y0pe: Any = importlib.import_module("y0pe")
    liftfn: Any = importlib.import_module("liftfn")
    img = y0pe.Image(dll, base=0x80_0000_0000)
    cls = importlib.import_module("frames").install(importlib.import_module("private_stack").install(liftfn), liftfn)
    lifter, funcs = cls(img), {f["start"]: f for f in img.functions()[0]}
    lifter.lift_X = liftfn.X
    total: Any = collections.Counter()
    with multiprocessing.get_context("fork").Pool(8) as pool:
        for r in pool.imap_unordered(one, sorted(funcs), chunksize=64):
            total.update(r)
    for k, v in total.items():
        print(f"{k:42s} {v:9d}")


if __name__ == "__main__":
    main(*sys.argv[1:])
