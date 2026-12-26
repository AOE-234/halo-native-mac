#!/usr/bin/env python3
"""L1: every instruction form the DLLs use, converted code against Unicorn under the referee's rulings.

  l1_check.py --converter "COMMAND" --out FOLDER DLL [DLL ...]
              [--table FOLDER] [--fex REPORT.json] [--allow-open fex,reciprocals]
              [--inputs N] [--examples N] [--seed N] [--only REGEX] [--forms FILE]

Exit 0: every form passes. 1: something differs or is not converted. 2: the check could not run.
3: nothing differs, but something was not judged. --allow-open names what may stay open, and the
report then says PASS EXCEPT. How COMMAND is called is in code_compare/README.md.
"""

import argparse
import collections
import dataclasses
import json
import multiprocessing
import random
import re
import sys
import time
from pathlib import Path

import code_compare

code_compare.ensure_tools()

from code_compare import fex, forms, native, trial, units
from code_compare.reciprocals import BadTable, Table
from code_compare.reference import Machine

NAMES = ("code", "scratch", "stack", "thread block")
SHARD = 250
LEAST = 16


def snippets(found: dict, examples: int, only: str) -> tuple[list[units.Unit], dict[str, str]]:
    """The test functions, and the forms no test can be made of."""
    chosen = [(k, e) for k, f in found["forms"].items() if re.search(only, k) for e in f["examples"][:examples]]
    helper, out, left = units.CODE + len(chosen) * units.SLOT, [], {}
    for n, (k, (dll, at, code)) in enumerate(chosen):
        try:
            out.append(units.build(k, bytes.fromhex(code), f"{dll}+{at:x}", n, helper))
        except units.Unbuildable as e:
            left[k] = str(e)
    return out, left


def image_of(tests: list[units.Unit], helper: int) -> bytes:
    size = (helper + units.SLOT - units.BASE + 0x3FFF) & ~0x3FFF
    image = bytearray(b"\xcc" * size)
    for at, code in [*((u.address, u.code) for u in tests), (helper, units.HELPER)]:
        image[at - units.BASE : at - units.BASE + len(code)] = code
    return bytes(image)


_shared: dict = {}


def shard(numbers: list[int]) -> list[tuple[int, trial.Verdict]]:
    s = _shared
    machine = Machine(units.regions(random.Random(s["seed"]), s["image"]), units.GS, s["table"])
    subjects = []
    for n in numbers:
        u = s["tests"][n]
        parts = [(u.address, u.code), (s["helper"], units.HELPER)]
        make = lambda k, rng, u=u: units.make(u, 0, k, rng, s["helper"])
        subjects.append(trial.Subject(u.name, f"{u.text} [{u.source}]", u.address, s["place"][u.address], parts, make, u.stops))
    where = s["out"] / f"shard{numbers[0]}"
    return list(zip(numbers, trial.judge(machine, s["program"], subjects, s["inputs"], LEAST, s["seed"], NAMES, where)))


def compare(tests: list[units.Unit], helper: int, program: Path, build: dict, o: argparse.Namespace, table: Table | None) -> list[trial.Verdict]:
    """Judges every converted snippet, 8 groups at a time. One that was not converted has failed."""
    order = {a: n for n, a in enumerate(sorted(build["functions"]))}
    _shared.update(tests=tests, helper=helper, image=image_of(tests, helper), program=program, place=order, out=o.out, inputs=o.inputs, seed=o.seed, table=table)
    verdicts = {n: trial.Verdict(u.name, f"{u.text} [{u.source}]", "fail", f"not converted: {build['unconverted'].get(u.address)}") for n, u in enumerate(tests)}
    ready = [n for n, u in enumerate(tests) if u.address in order]
    groups = [ready[k : k + SHARD] for k in range(0, len(ready), SHARD)]
    if len(groups) == 1:
        done = [shard(groups[0])]
    else:
        with multiprocessing.get_context("fork").Pool(forms.JOBS) as pool:
            done = pool.map(shard, groups, chunksize=1)
    verdicts.update(v for group in done for v in group)
    return [verdicts[n] for n in range(len(tests))]


def job_of(tests: list[units.Unit], helper: int, out: Path) -> dict:
    image = image_of(tests, helper)
    (out / "image.bin").write_bytes(image)
    listed = [{"address": u.address, "size": len(u.code), "name": u.name} for u in tests] + [{"address": helper, "size": len(units.HELPER), "name": "helper"}]
    return {"level": "L1", "image": str((out / "image.bin").resolve()), "base": units.BASE, "sections": [[".text", 0x1000, len(image) - 0x1000, 0x60000020]], "units": listed}


def reason(v: trial.Verdict) -> str:
    return "reciprocals" if v.why.startswith("a reciprocal") else "inputs" if v.why.startswith("only ") else "reference"


def check(o: argparse.Namespace, began: float) -> int:
    if o.forms and o.forms.is_file():
        found = json.loads(o.forms.read_text())
        if sorted(found["dlls"]) != sorted({Path(d).name for d in o.dlls}):
            raise native.ToolFailure(f"{o.forms} was made from other DLLs")
    else:
        found = forms.collect(o.dlls)
        if o.forms:
            forms.save(found, o.forms)
    if not found["forms"]:
        raise native.ToolFailure("no instructions found")
    table = Table(o.table) if o.table else None
    tests, left = snippets(found, o.examples, o.only)
    helper = units.CODE + units.SLOT * (1 + max((u.address - units.CODE) // units.SLOT for u in tests))
    build = native.convert(o.converter, job_of(tests, helper, o.out), o.out)
    program = native.compile_all(build, o.out)
    print(f"{len(tests)} snippets of {len(found['forms'])} forms converted and built after {time.time() - began:.0f} s", flush=True)
    verdicts = compare(tests, helper, program, build, o, table)

    by_form: dict[str, list[trial.Verdict]] = collections.defaultdict(list)
    for v in verdicts:
        by_form[v.name].append(v)
    failed = {k: [v for v in vs if v.state == "fail"] for k, vs in by_form.items() if any(v.state == "fail" for v in vs)}
    still = {k: vs[0] for k, vs in by_form.items() if k not in failed and all(v.state == "open" for v in vs)}
    unsettled = collections.defaultdict(list)
    for k, v in still.items():
        unsettled[reason(v)].append(f"{k}: {v.why} {v.rejected or ''}".strip())
    for k, why in left.items():
        if k not in by_form:
            unsettled["app" if why == "answered by the app" else "snippets"].append(f"{k}: {why}")
    answers = fex.check(o.fex) if o.fex else None
    if answers is None or not answers["checked"]:
        unsettled["fex"].append("FEX's published answers were not given")
    wrong = answers["wrong"] if answers else {}
    allowed = {x for x in o.allow_open.split(",") if x}
    if allowed - {"fex", "reciprocals", "app", "inputs", "reference", "snippets"}:
        raise native.ToolFailure(f"--allow-open does not know {allowed}")
    code = 1 if failed or wrong else 3 if unsettled.keys() - allowed else 0
    tested = len(by_form) - len(failed) - len(still)
    word = {0: "PASS EXCEPT " + ", ".join(sorted(unsettled)) if unsettled else "PASS", 1: "FAIL", 3: "INCOMPLETE"}[code]
    report = {
        "verdict": word, "exit": code, "seconds": round(time.time() - began, 1), "dlls": found["dlls"], "converter": o.converter, "seed": o.seed,
        "program_sha256": native.digest(program), "table": str(o.table) if o.table else None,
        "forms": len(found["forms"]), "forms_chosen": len(by_form) + len([k for k in left if k not in by_form]), "forms_passed": tested, "forms_failed": len(failed),
        "snippets": len(tests), "inputs_judged": sum(v.judged for v in verdicts), "open": unsettled, "fex": answers,
        "only_in_unreached_bytes": found["only_in_unreached_bytes"],
        "failures": {k: [dataclasses.asdict(v) for v in vs] for k, vs in failed.items()},
    }  # fmt: skip
    (o.out / "l1.json").write_text(json.dumps(report, indent=1))
    for k, vs in failed.items():
        print(f"DIFFERS  {k}  | {vs[0].text} | {vs[0].failed} of {vs[0].judged} inputs | {vs[0].why}")
    for k, v in wrong.items():
        print(f"REFERENCE IS WRONG  {k}  | {v}")
    for k, items in unsettled.items():
        print(f"OPEN  {k}: {len(items)}  e.g. {items[0]}")
    print(f"L1 {word}: {tested} of {report['forms_chosen']} forms equal, {len(failed)} differ, {report['inputs_judged']} inputs judged, {report['seconds']} s")
    return code


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("dlls", nargs="*")
    p.add_argument("--converter", required=True)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--table", type=Path)
    p.add_argument("--fex", type=Path)
    p.add_argument("--allow-open", default="")
    p.add_argument("--inputs", type=int, default=96)
    p.add_argument("--examples", type=int, default=2)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--only", default="")
    p.add_argument("--forms", type=Path)
    o = p.parse_args()
    if o.inputs < LEAST or o.examples < 1:
        p.error(f"at least {LEAST} inputs and 1 example")
    began = time.time()
    o.out.mkdir(parents=True, exist_ok=True)
    (o.out / "l1.json").unlink(missing_ok=True)
    try:
        return check(o, began)
    except (native.ToolFailure, BadTable, OSError) as e:
        print(f"L1 COULD NOT RUN: {e}")
        return 2


if __name__ == "__main__":
    sys.exit(main())
