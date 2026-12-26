"""Speed of each build against a baseline, per function. Every file is scaled by its own clock check (the same chain of
multiplies in each program), because the chip's speed drifts between programs while the Mac is busy.
 usage: quick.py BASE_BUILD FILE.csv [FILE.csv ...]   (medians, pooled)"""
import collections
import csv
import math
import pathlib
import statistics
import sys


def main(base: str, files: list[str]) -> None:
    times: dict[tuple[str, str], list[float]] = collections.defaultdict(list)
    same = wrong = 0
    for name in files:
        lines = pathlib.Path(name).read_text().splitlines()
        if lines[-1] != "#done":
            raise SystemExit(f"{name} is incomplete")
        same += sum(x.startswith("#same") for x in lines)
        wrong += sum(x.startswith("#WRONG") for x in lines)
        clock = statistics.median(int(x.split(",")[3]) for x in lines if x.startswith("clock_check"))
        prefix = "loader:" if pathlib.Path(name).name.startswith("loader") else ""
        for r in csv.DictReader(x for x in lines if x[0] != "#"):
            times[r["case"], prefix + r["build"]].append(int(r["ns"]) / int(r["calls"]) * 700000 / clock)
    cases = [c for c in dict.fromkeys(c for c, _ in times) if c != "clock_check"]
    print(f"{same} outputs right, {wrong} wrong; above 1 is faster than {base}")
    print(" " * 38 + " ".join(f"{c[:6]:>6s}" for c in cases))
    for b in dict.fromkeys(b for c, b in times if c != "clock_check"):
        r = [statistics.median(times[c, base]) / statistics.median(times[c, b]) for c in cases]
        low = [sorted(times[c, base])[int(len(times[c, base]) * 0.95)] / sorted(times[c, b])[int(len(times[c, b]) * 0.95)] for c in cases]
        mean, p95 = (math.exp(statistics.fmean(map(math.log, x))) for x in (r, low))
        print(f"{b:24s} {mean:5.2f} (p95 {p95:4.2f}) " + " ".join(f"{x:6.2f}" for x in r))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])
