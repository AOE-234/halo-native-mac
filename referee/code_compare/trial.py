"""One group of snippets or functions: inputs, the original's answers, the converted code's answers, and the verdict."""

import collections
import random
from collections.abc import Callable
from dataclasses import dataclass, field, replace
from pathlib import Path

from . import intel, native
from .reciprocals import Table, typical
from .reference import (
    RECIPROCAL,
    Case,
    Machine,
    NoReference,
    Outcome,
    Rejected,
    Unsettled,
    decode,
)
from .verdict import differences, reciprocal_limits


@dataclass
class Verdict:
    name: str
    text: str
    state: str = "pass"  # pass, fail or open
    why: str = ""
    judged: int = 0
    rejected: dict[str, int] = field(default_factory=dict)
    failed: int = 0
    first: list[str] = field(default_factory=list)  # what differs in the first failing input
    reached: list[int] = field(default_factory=lambda: [0, 0])  # instructions run by at least one input, and all of them


class Rough(Table):
    """Stands in for the recorded table when there is none: allowed answers, so the rest can still be compared."""

    def __init__(self) -> None:
        self.data = {}

    def answer(self, op: str, x: int) -> int:
        return typical(op, x)


@dataclass
class Subject:
    """What is compared: a snippet or a function, already converted."""

    name: str
    text: str
    start: int
    index: int  # its place in the converted program
    parts: list[tuple[int, bytes]]
    make: Callable[[int, random.Random], Case]
    stops: bool = False
    limit: int = 200_000
    insns: list | None = None  # the decoded code, when it is not simply everything in parts
    returned: bool = False  # a whole function: only what its caller may still use counts (ruling 12)


def answers(machine: Machine, s: Subject, wanted: int, seed: str, given: list[Case]) -> tuple[list[Case], list[Outcome], collections.Counter]:
    """Inputs the original finishes on, with its answers. Every other input is counted by its reason."""
    cases, outcomes, rejected = [], [], collections.Counter()
    rng = random.Random(seed)
    machine.allow(s.parts, s.insns)
    machine.reached.clear()
    tries = 0
    while len(cases) < wanted + len(given) and tries < 4 * wanted + len(given):
        case = given[tries] if tries < len(given) else s.make(tries, rng)
        tries += 1
        try:
            outcome = machine.run(case, s.start, s.limit)
        except Unsettled as e:
            rejected[f"not settled by Intel's manual: {e}"] += 1
        except Rejected as e:
            rejected[str(e).split(", to ")[0]] += 1
        else:
            cases.append(case)
            outcomes.append(outcome)
    return cases, outcomes, rejected


def judge(machine: Machine, program: Path, subjects: list[Subject], wanted: int, least: int, seed: int, names: tuple[str, ...], where: Path,
          given: list[Case] | None = None) -> list[Verdict]:  # fmt: skip
    verdicts, plan = [], []
    rough = machine.table is None
    if rough:
        machine.table = Rough()
    for s in subjects:
        v = Verdict(s.name, s.text)
        verdicts.append(v)
        if s.stops:
            case = s.make(0, random.Random(seed))
            plan.append((v, s, [case], None))
            continue
        try:
            cases, outcomes, rejected = answers(machine, s, wanted, f"{seed} {s.name}", given or [])
        except NoReference as e:
            v.state, v.why = "open", str(e)
            continue
        v.rejected = dict(rejected)
        v.judged = len(cases)
        v.reached = [sum(len(machine._inside(a, n)) for a, n in _joined(machine.reached)), len(machine.insns)]
        if len(cases) < least:
            v.state, v.why = "open", f"only {len(cases)} usable inputs"
        plan.append((v, s, cases, outcomes))
    everything = [c for _, _, cases, _ in plan for c in cases]
    for c, i in ((c, s.index) for _, s, cases, _ in plan for c in cases):
        c.unit = i
    results = iter(native.run(program, machine.regions, machine.gs, everything, where) if everything else [])
    for v, s, cases, outcomes in plan:
        for k in range(len(cases)):
            got = next(results)
            if outcomes is None:
                found = [] if got.status == "stopped" else [f"the converted code {got.status} where the original stops the program"]
                v.judged = 1
            else:
                found = differences(outcomes[k], got, machine.regions, names, s.returned)
                if rough and found:
                    found = _reciprocals(machine, s, cases[k], outcomes[k], got, names)
            if found:
                v.failed += 1
                if not v.first:
                    v.first, v.why = found, f"input {k}: {found[0]}"
        if v.failed:
            v.state = "fail"
        elif rough and v.state == "pass" and any(intel.plain(i.mnemonic) in RECIPROCAL for i in _decoded(s)):
            v.state, v.why = "open", "a reciprocal, held only to Intel's error limit: no recorded table"
    if rough:
        machine.table = None
    return verdicts


def _joined(blocks: set[tuple[int, int]]) -> list[tuple[int, int]]:
    """Blocks can overlap when a jump leads into the middle of one. Count every instruction once."""
    out: list[tuple[int, int]] = []
    for a, n in sorted(blocks):
        if out and a < out[-1][0] + out[-1][1]:
            start, size = out[-1]
            out[-1] = (start, max(size, a + n - start))
        else:
            out.append((a, n))
    return out


def _decoded(s: Subject) -> list:
    return s.insns if s.insns is not None else [i for a, code in s.parts for i in decode(code, a)]


def _reciprocals(machine: Machine, s: Subject, case: Case, want: Outcome, got: native.Result, names: tuple[str, ...]) -> list[str]:
    """No table yet: the reciprocal's own lanes only have to be inside Intel's limit. All else must be equal."""
    special = [i for i in _decoded(s) if intel.plain(i.mnemonic) in RECIPROCAL]
    if len(special) != 1 or got.status != "returned":
        return differences(want, got, machine.regions, names, s.returned)
    insn = special[0]
    m = intel.plain(insn.mnemonic)
    machine.allow(s.parts, s.insns)
    machine.run(case, s.start)
    source = machine.sources[insn.address]
    to = int(insn.reg_name(insn.operands[0].reg)[3:])
    now = int.from_bytes(got.vectors[16 * to : 16 * to + 16], "little")
    bad = reciprocal_limits(m[:-2], RECIPROCAL[m], source, now)
    if bad:
        return bad
    kept = want.ymm[to]
    for i in range(RECIPROCAL[m]):
        kept = intel.put(kept, i, 32, now >> 32 * i & 0xFFFFFFFF)
    ymm = [*want.ymm]
    ymm[to] = kept
    return differences(replace(want, ymm=ymm), got, machine.regions, names, s.returned)
