"""Times per call for every build, pooled over rounds. usage: summary.py RESULTS_DIR TAG OUT.json

Clock correction: every program also times a chain of a million multiplies, whose cost is fixed in clock ticks. Dividing by it
gives times in ticks, so a program that happened to run while the chip was clocked lower gains nothing and loses nothing.
It is worked out round by round. The translator's chain is Intel code (multiply, count down, jump); if translating it added
ticks, the correction would be slightly too hard on our code.
"""
import collections
import csv
import glob
import json
import math
import os
import pathlib
import statistics
import sys
from collections.abc import Iterable


def spread(v: list[float]) -> dict[str, float]:
    v = sorted(v)
    return {"min": v[0], "median": statistics.median(v), "p95": v[int(len(v) * 0.95)], "max": v[-1], "n": len(v)}


def main(folder: str, tag: str, out: str) -> None:
    times: dict[tuple[str, str], list[float]] = collections.defaultdict(list)
    per_round: dict[tuple[str, str], list[float]] = collections.defaultdict(list)
    clock: dict[tuple[str, int], float] = {}  # (build, round) -> ns per multiply in the program that ran it
    notes, wrong, same, files = collections.Counter(), [], 0, 0
    for path in sorted(glob.glob(f"{folder}/*-{tag}-[0-9]*.csv")):
        files += 1
        where = "loader:" if os.path.basename(path).startswith("loader") else ""
        here: dict[tuple[str, str], list[float]] = collections.defaultdict(list)
        lines = pathlib.Path(path).read_text().splitlines()
        if lines[-1] != "#done":
            raise SystemExit(f"{path} is incomplete")
        for x in lines:
            if x.startswith("#WRONG"):
                wrong.append(f"{path}: {x}")
            elif x.startswith("#same"):
                same += 1
            elif x.startswith("#") and "," in x:
                notes[where + x] += 1
        for row in csv.DictReader(x for x in lines if x[0] != "#"):
            here[row["case"], where + row["build"]].append(int(row["ns"]) / int(row["calls"]))
        chain = [statistics.median(v) for (c, _), v in here.items() if c == "clock_check"]
        for b in {b for c, b in here if c != "clock_check"}:
            clock[b, int(path.rsplit("-", 1)[1][:-4])] = chain[0]
        for k, v in here.items():
            times[k] += v
            per_round[k].append(statistics.median(v))
    cases = [c for c in dict.fromkeys(c for c, _ in times) if c != "clock_check"]
    builds = list(dict.fromkeys(b for c, b in times if c != "clock_check"))
    base = "couch_as_shipped"
    table = {c: {b: spread(times[c, b]) for b in builds if (c, b) in times} for c in cases}
    ratio = {b: {c: table[c][base]["median"] / table[c][b]["median"] for c in cases} for b in builds}
    print(f"{files} files, {same} outputs matched the Intel reference, {len(wrong)} wrong")
    print("\n".join(wrong[:10]))
    print("clock check (ns per multiply):", {b: round(statistics.median(v), 4) for (c, b), v in times.items() if c == "clock_check"})
    def average(v: Iterable[float]) -> float:
        return math.exp(statistics.fmean(map(math.log, v)))

    rounds = sorted({r for _, r in clock})
    raw = {b: [average(per_round[c, base][k] / per_round[c, b][k] for c in cases) for k in range(len(rounds))] for b in builds}
    fair = {b: [x * clock[b, r] / clock[base, r] for x, r in zip(raw[b], rounds)] for b in builds}
    print("clock of today's app against our loader, per round (above 1: today's app ran slower):",
          [round(clock[base, r] / clock["loader:chip_switch", r], 3) for r in rounds])
    print("average speed against today's app, round by round")
    for b in builds:
        print(f"{b:42s} measured {statistics.median(raw[b]):.3f} ({min(raw[b]):.3f} to {max(raw[b]):.3f})"
              f"   clock-corrected {statistics.median(fair[b]):.3f} ({min(fair[b]):.3f} to {max(fair[b]):.3f})")
    print("speed against today's app (above 1 is faster), from medians")
    for b in builds:
        r = ratio[b]
        print(f"{b:38s} mean {average(r.values()):5.2f}  " + " ".join(f"{r[c]:5.2f}" for c in cases))
    print(" " * 51 + " ".join(c[:5] for c in cases))
    wobble = {b: max(max(per_round[c, b]) / min(per_round[c, b]) for c in cases) for b in builds}
    print("largest round-to-round change of a median:", {b: round(v, 3) for b, v in wobble.items()})
    pathlib.Path(out).write_text(json.dumps({"notes": notes, "wrong": wrong, "matched": same, "table": table, "ratio": ratio, "average_by_round": raw, "average_by_round_clock_corrected": fair, "rounds": {f"{c}|{b}": v for (c, b), v in per_round.items()}}, indent=1))


if __name__ == "__main__":
    main(*sys.argv[1:])
