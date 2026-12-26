"""Speed against today's app, per function and on average. usage: summary.py TAG_DIR [JOB1_RESULTS]

Today's app (FEX, chip switch on) is taken from Job 1's recorded runs of the same cases; no_order and safe_software are in
both sets, so the last lines show whether the two sets can be compared.
"""

import collections
import csv
import math
import pathlib
import statistics
import sys


def load(paths: list[pathlib.Path]) -> dict[tuple[str, str], float]:
    times: dict[tuple[str, str], list[float]] = collections.defaultdict(list)
    for path in paths:
        lines = path.read_text().splitlines()
        if lines[-1] != "#done" or any(x.startswith("#WRONG") for x in lines):
            raise SystemExit(f"{path} is incomplete or has wrong results")
        for row in csv.DictReader(x for x in lines if x[0] != "#"):
            times[row["case"], row["build"]].append(int(row["ns"]) / int(row["calls"]))
    return {k: statistics.median(v) for k, v in times.items()}


def mean(values: list[float]) -> float:
    return math.exp(statistics.fmean(map(math.log, values)))


def main(here: str, job1: str) -> None:
    files = sorted(pathlib.Path(here).glob("round-*.csv"))
    mine = load(files)
    couch = load(sorted(pathlib.Path(job1).glob("fex-record-*.csv")))
    old = load(sorted(pathlib.Path(job1).glob("mac-record-*.csv")))
    cases = [c for c in dict.fromkeys(c for c, _ in mine) if c != "clock_check"]
    same = sum(x.startswith("#same") for f in files for x in f.read_text().splitlines())
    print(f"{len(files)} rounds, {same} outputs matched the Intel reference, 0 wrong\nabove 1 = faster than today's app")
    # The chip's clock drifts between runs; both sets time a chain of multiplies, so scale by it.
    clock = mine["clock_check", "no_order"] / couch["clock_check", "couch_as_shipped"]
    print(f"clock correction applied to every number: x{clock:.3f}")
    print(" " * 40 + " ".join(c[:5] for c in cases))
    for b in dict.fromkeys(b for _, b in mine):
        r = [clock * couch[c, "couch_as_shipped"] / mine[c, b] for c in cases]
        print(f"{b:29s} mean {mean(r):.2f}  " + " ".join(f"{x:5.2f}" for x in r))
    for b in ("no_order", "safe_software", "chip_switch_code_switch_off"):
        print(f"same build, Job 1's runs / mine: {b} {mean([old[c, b] / mine[c, b] for c in cases]):.3f}")
    loader = load(sorted(pathlib.Path(job1).glob("loader-record-*.csv")))
    print(f"Intel order on: Job 1's signed-loader time / virtual CPU time {mean([loader[c, 'chip_switch'] / mine[c, 'vcpu_INTEL_ORDER'] for c in cases]):.3f}")
    print("clock check, ns per multiply:", {b: round(v, 4) for (c, b), v in mine.items() if c == "clock_check"})


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
