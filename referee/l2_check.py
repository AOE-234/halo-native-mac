#!/usr/bin/env python3
"""L2: whole functions of a DLL, converted code against Unicorn under the referee's rulings.

  l2_check.py --converter "COMMAND" --out FOLDER --dll DLL
              [--pick N | --functions 0x1234,0x5678] [--states FOLDER] [--table FOLDER]
              [--inputs N] [--seed N] [--limit INSTRUCTIONS]

--pick takes N functions by seed out of those that finish without the rest of the app. --states adds
register and memory states saved from play. Compared is what the caller may still use after the return: rax, xmm0,
rsp, the registers a function has to keep, and all memory except the used-up stack below rsp (ruling 12).
Exit codes are those of l1_check.py. A function with a reciprocal needs the table.
"""

import argparse
import dataclasses
import hashlib
import json
import multiprocessing
import random
import sys
import time
from pathlib import Path

import code_compare

code_compare.ensure_tools()

from code_compare import functions, native, trial, units
from code_compare.forms import JOBS
from code_compare.functions import BadState, Library, State
from code_compare.reciprocals import BadTable, Table
from code_compare.reference import Machine

NAMES = ("image", "scratch", "stack", "thread block")
LEAST = 8
_shared: dict = {}


def subject(lib: Library, start: int, index: int, limit: int) -> trial.Subject:
    closure = lib.closure(start) or []
    return trial.Subject(f"{start:#x}", f"{Path(lib.path).name}+{start:x}, {len(closure)} functions", lib.base + start, index, lib.parts(closure),
                         functions.make, limit=limit, insns=lib.decoded(closure), returned=True)  # fmt: skip


def machine() -> Machine:
    s = _shared
    if "machine" not in s:
        s["machine"] = Machine(functions.regions(s["image"], s["size"], random.Random(s["seed"])), units.GS, s["table"])
    return s["machine"]


def usable(start: int) -> bool:
    """Does the original finish on enough inputs? Looked at with fewer inputs than the real comparison."""
    s = _shared
    m = machine()
    rough = m.table is None
    if rough:
        m.table = trial.Rough()
    cases, _, _ = trial.answers(m, subject(s["lib"], start, 0, s["limit"]), LEAST, f"pick {s['seed']} {start}", [])
    if rough:
        m.table = None
    return len(cases) >= LEAST


def shard(starts: list[int]) -> list[trial.Verdict]:
    s = _shared
    subjects = [subject(s["lib"], a, s["place"][s["lib"].base + a], s["limit"]) for a in starts]
    return trial.judge(machine(), s["program"], subjects, s["inputs"], LEAST, s["seed"], NAMES, s["out"] / f"shard{starts[0]:x}")


def from_play(state: State) -> trial.Verdict:
    s = _shared
    m = Machine(state.regions, state.gs, s["table"])
    one = subject(s["lib"], state.function, s["place"][s["lib"].base + state.function], s["limit"] * 10)
    names = tuple(f"memory {r.address:#x}" for r in state.regions)
    v = trial.judge(m, s["program"], [one], 0, 1, s["seed"], names, s["out"] / f"state-{state.name}", given=[state.case])[0]
    v.text += f", state {state.name}"
    return v


def choose(lib: Library, count: int, seed: int) -> list[int]:
    """The referee's pick: by seed, never by what passes."""
    starts = sorted(lib.pieces)
    random.Random(f"functions {seed}").shuffle(starts)
    chosen: list[int] = []
    at = 0
    with multiprocessing.get_context("fork").Pool(JOBS) as pool:
        while len(chosen) < count and at < len(starts):
            some = [s for s in starts[at : at + 4 * count] if (c := lib.closure(s)) and sum(len(f.insns) for f in c) >= 12]
            at += 4 * count
            chosen += [s for s, ok in zip(some, pool.map(usable, some, chunksize=4)) if ok]
    return chosen[:count]


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--dll", required=True)
    p.add_argument("--converter", required=True)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--pick", type=int, default=0)
    p.add_argument("--functions", default="")
    p.add_argument("--states", type=Path)
    p.add_argument("--table", type=Path)
    p.add_argument("--inputs", type=int, default=64)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--limit", type=int, default=50_000)
    o = p.parse_args()
    if o.inputs < LEAST or not (o.pick or o.functions or o.states):
        p.error(f"at least {LEAST} inputs, and something to compare")
    o.out.mkdir(parents=True, exist_ok=True)
    (o.out / "l2.json").unlink(missing_ok=True)
    try:
        return check(o, time.time())
    except (native.ToolFailure, BadTable, BadState, OSError) as e:
        print(f"L2 COULD NOT RUN: {e}")
        return 2


def check(o: argparse.Namespace, began: float) -> int:
    sha = hashlib.sha256(Path(o.dll).read_bytes()).hexdigest()
    states = [functions.state(f, sha) for f in sorted(o.states.glob("*.json"))] if o.states else []
    if o.states and not states:
        raise native.ToolFailure(f"no states in {o.states}")
    bases = {s.base for s in states} or {units.BASE}
    if len(bases) > 1 or states and (o.pick or o.functions):
        raise native.ToolFailure("saved states from one start of the app at a time, and not together with random inputs")
    lib = Library(o.dll, bases.pop())
    image = lib.relocated()
    file = o.out / "image.bin"
    file.write_bytes(image)
    table = Table(o.table) if o.table else None
    _shared.update(lib=lib, image=str(file.resolve()), size=len(image), seed=o.seed, table=table, limit=o.limit, out=o.out, inputs=o.inputs)
    if states:
        starts = sorted({s.function for s in states})
    else:
        starts = [int(x, 0) for x in o.functions.split(",") if x] or choose(lib, o.pick, o.seed)
    if o.pick and len(starts) < o.pick:
        raise native.ToolFailure(f"only {len(starts)} functions can be compared alone")
    closures = {s: lib.closure(s) for s in starts}
    refused = [s for s, c in closures.items() if not c]
    if refused:
        raise native.ToolFailure(f"needs the rest of the app: {', '.join(map(hex, refused))}")
    everything = {f.start: f for c in closures.values() for f in c or []}
    listed = [{"address": lib.base + f.start, "size": f.ranges[0][1] - f.ranges[0][0], "name": f"{f.start:#x}",
               "ranges": [[lib.base + a, lib.base + b] for a, b in sorted(f.ranges, key=lambda r: r[0] != f.start)]} for f in everything.values()]  # fmt: skip
    job = {"level": "L2", "dll": o.dll, "image": str(file.resolve()), "base": lib.base, "sections": lib.sections(), "units": listed}
    build = native.convert(o.converter, job, o.out)
    program = native.compile_all(build, o.out)
    print(f"{len(starts)} functions, {len(everything)} with what they call, converted and built after {time.time() - began:.0f} s", flush=True)
    _shared.update(program=program, place={a: n for n, a in enumerate(sorted(build["functions"]))})
    missing = {s: [f.start for f in c or [] if lib.base + f.start in build["unconverted"]] for s, c in closures.items()}
    verdicts = [trial.Verdict(f"{s:#x}", "", "fail", f"not converted: {', '.join(map(hex, m))}") for s, m in missing.items() if m]
    ready = [s for s in starts if not missing[s]]
    _shared.pop("machine", None)
    with multiprocessing.get_context("fork").Pool(JOBS) as pool:
        if states:
            verdicts += pool.map(from_play, [s for s in states if s.function in ready], chunksize=1)
        else:
            groups = [ready[k::JOBS] for k in range(min(JOBS, len(ready)))]
            verdicts += [v for g in pool.map(shard, groups, chunksize=1) for v in g]
    file.unlink()
    failed = [v for v in verdicts if v.state == "fail"]
    still = [v for v in verdicts if v.state == "open"]
    ran, total = (sum(v.reached[k] for v in verdicts) for k in (0, 1))
    code = 1 if failed else 3 if still else 0
    word = {0: "PASS", 1: "FAIL", 3: "INCOMPLETE"}[code]
    report = {
        "verdict": word, "exit": code, "seconds": round(time.time() - began, 1), "dll": Path(o.dll).name, "dll_sha256": sha, "converter": o.converter,
        "program_sha256": native.digest(program), "seed": o.seed, "source": "saved states" if states else "random inputs",
        "functions": len(verdicts), "passed": len(verdicts) - len(failed) - len(still), "failed": len(failed), "open": len(still),
        "inputs_judged": sum(v.judged for v in verdicts), "instructions_reached": ran, "instructions": total,
        "verdicts": [dataclasses.asdict(v) for v in verdicts],
    }  # fmt: skip
    (o.out / "l2.json").write_text(json.dumps(report, indent=1))
    for v in failed:
        print(f"DIFFERS  {v.name}  | {v.text} | {v.failed} of {v.judged} inputs | {v.why}")
    for v in still:
        print(f"OPEN  {v.name}  | {v.why} {v.rejected or ''}")
    print(f"L2 {word}: {report['passed']} of {len(verdicts)} functions equal, {len(failed)} differ, {len(still)} not judged, {report['inputs_judged']} inputs, "
          f"{ran} of {total} instructions reached, {report['seconds']} s")  # fmt: skip
    return code


if __name__ == "__main__":
    sys.exit(main())
