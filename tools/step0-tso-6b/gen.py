"""Generates the C for Job 1's 14 functions again, with Job 6b's changes. Expected answers stay Job 1's (from Unicorn).

usage: gen.py JOB1_BENCH_TOOLS DECANTER_RECOMP DLL CANDIDATES.json OUT_DIR
Writes base.c (Job 1's own output, to compare against) and frame.c (private frames held in local variables,
exact stack-escape analysis, marks at loop heads and function entries for the one-at-a-time check), and wait.c (a function of
halo3.dll that waits for another thread, for contend.c).
"""
import importlib
import json
import pathlib
import re
import sys
from typing import Any

sys.dont_write_bytecode = True
IMAGE = 0x80_0000_0000
FRAME = re.compile(r"\bY0_(LD|ST)P\(")
CONSTANT = re.compile(r"\bY0_LDP\((\w+),\((0x[0-9a-fA-F]+ULL)\)\)")
CROSSES = (0x13A1D4, 0x61F3C, 0x62634)  # functions that cross a 16-byte line in Job 1's cases (counted, see ORDER2_COUNT)
HALVES = (0x6093A0, 0x13A1D4)  # functions where two ordered halves beat a load and a barrier (measured, results/)
WAITER, WAITER_CALLS = 0x18CA28, 0x171264  # spins at 0x18ca44 until another thread sets a number; the call is not reached in contend.c
DEFINITION = re.compile(r"^static NONE uint64_t g_([0-9a-f]+)\(.*\)\{$", re.MULTILINE)


def main(tools: str, recomp: str, dll: str, candidates: str, out_dir: str) -> None:
    sys.path[:0] = [tools, recomp, str(pathlib.Path(__file__).parent)]
    y0pe: Any = importlib.import_module("y0pe")
    liftfn: Any = importlib.import_module("liftfn")
    job1: Any = importlib.import_module("make_cases")
    private_stack: Any = importlib.import_module("private_stack")
    registers: Any = importlib.import_module("registers")
    dead_saves: Any = importlib.import_module("dead_saves")
    frames: Any = importlib.import_module("frames")
    out = pathlib.Path(out_dir)
    img = y0pe.Image(dll, base=IMAGE)
    funcs = {f["start"]: f for f in img.functions()[0]}
    closures = {c["rva"]: c["closure"] for c in json.loads(pathlib.Path(candidates).read_text())}
    need = sorted({r for p in job1.PICKS for r in closures[p[0]]})
    entries = {p[0] for p in job1.PICKS}
    promote = liftfn.promote_regs
    for label in ("base", "frame"):
        liftfn.promote_regs = promote
        cls = private_stack.install(liftfn)
        if label == "frame":
            cls = frames.install(cls, liftfn)
        lifter = cls(img)
        registers.install(liftfn)
        bodies: dict[str, str] = {}
        for r in need:
            src, gaps, _ = lifter.lift_function(funcs[r], known_starts=set(funcs))
            if gaps:
                raise SystemExit(f"{r:x} has unconverted instructions {gaps}")
            bodies[f"{r:x}"] = "static " + src + "\n"
        bodies, saves = dead_saves.clean(bodies)
        if label == "frame":
            bodies = {k: rewrite(k, b, lifter.local, int(k, 16) in entries, lifter.waits) for k, b in bodies.items()}
            print("unreachable instructions left out:", lifter.dropped)
            print("frames proven private only by following offsets:", lifter.exact_won)
            print("frames held in locals:", sum(lifter.local.values()), "of", len(lifter.local),
                  [f"{k:x}" for k, v in lifter.local.items() if not v], "plain accesses", lifter.stats)
        parts = ['#include "y0ctx.h"\n#include "y0rt.h"\n#include "y0eh.h"\n']
        parts += [f"static void f_{r:x}(y0_ctx*);\n" for r in need]
        parts += [f"static NONE uint64_t g_{r:x}(y0_ctx* restrict c,{registers.PARAMETERS});\n" for r in need]
        if label == "frame":
            parts = [re.sub(r"^static NONE uint64_t g_([0-9a-f]+)", lambda m: ("static NONE" if int(m[1], 16) in entries else "static CALLEE NONE")
                            + f" uint64_t g_{m[1]}", p) for p in parts]
        parts += bodies.values()
        parts.append('#include "table.h"\nTABLE(y0_ctx) = {' + ",".join(f"f_{p[0]:x}" for p in job1.PICKS) + "};\n")
        parts.append("typedef NONE uint64_t enter(y0_ctx* restrict," + ",".join(["uint64_t"] * 16 + ["uint32x4_t"] * 4) + ");\n"
                     "static enter *const entries[] = {" + ",".join(f"g_{p[0]:x}" for p in job1.PICKS) + "};\n")
        (out / f"{label}.c").write_text("".join(parts))
        print(label, saves)
    src, gaps, _ = lifter.lift_function(funcs[WAITER], known_starts=set(funcs))
    body = rewrite(f"{WAITER:x}", "static " + src + "\n", lifter.local, True, lifter.waits)
    if gaps or body.count("WAIT_AGAIN") != 1:
        raise SystemExit("the wait loop was not converted as one")
    (out / "wait.c").write_text(
        '#include "order.h"\n#include "order2.h"\n#include "y0ctx.h"\n#include "y0rt.h"\n#include "y0eh.h"\n'
        f"static NONE uint64_t g_{WAITER_CALLS:x}(y0_ctx* restrict c,{registers.PARAMETERS}){{y0_trap(c,0x{WAITER_CALLS:x},\"not converted here\");__builtin_trap();}}\n"
        f"static NONE uint64_t g_{WAITER:x}(y0_ctx* restrict c,{registers.PARAMETERS});\n{body}void real_wait(y0_ctx*c){{f_{WAITER:x}(c);}}\n")


def rewrite(name: str, body: str, local: dict[int, bool], entry: bool, waits: dict[int, set[int]]) -> str:
    """Names constants apart, puts a private frame into a local array, and marks every loop head."""
    body = CONSTANT.sub(r"Y0_LDC(\1,\2)", body)
    lines = body.split("\n")
    first = next(i for i, x in enumerate(lines) if DEFINITION.match(x))
    last = next(i for i in range(first, len(lines)) if lines[i].startswith("static void f_"))
    at = {m[1]: i for i, x in enumerate(lines) if (m := re.match(r"^\s*(L_\w+):", x))}
    heads = {t for i, x in enumerate(lines) for t in re.findall(r"\bgoto (L_\w+)", x) if at.get(t, 1 << 30) <= i}
    rests = {f"L_{a:x}" for a in waits[int(name, 16)]}
    for i, x in enumerate(lines):
        lines[i] = re.sub(r"\bgoto (L_\w+);", lambda m: f"{{WAIT_AGAIN;goto {m[1]};}}" if m[1] in rests and at[m[1]] <= i else m[0], x)  # noqa: B023
    for t in heads:
        lines[at[t]] = re.sub(rf"^(\s*{t}:);?", r"\1;LOOP_HEAD;", lines[at[t]])
    if not entry:
        lines[first] = lines[first].replace("static NONE", "static CALLEE NONE", 1)
    if local[int(name, 16)]:
        lines[first] += "\nFRAME_BEGIN;"
        leaf = not re.search(r"\bg_[0-9a-f]+\(c,|y0_dispatch|Y0_DISPATCH", "\n".join(lines[first + 1:last]))
        for i in range(first + 1, last):
            lines[i] = FRAME.sub(r"Y0_\1F(" if leaf else r"Y0_\1W(", lines[i])
            lines[i] = lines[i].replace("CHECK_RETURN(", "CHECK_FRAME(")
    lines[first] += "\nFUNCTION_HEAD;"
    check = "O2_CROSSES" if int(name, 16) in CROSSES else "O2_NEVER"
    vload = "O2_AS_HALVES" if int(name, 16) in HALVES else "O2_AS_BARRIER"
    return f"#undef O2_CHECK\n#define O2_CHECK {check}\n#undef O2_VLOAD\n#define O2_VLOAD {vload}\n" + "\n".join(lines)


if __name__ == "__main__":
    main(*sys.argv[1:])
