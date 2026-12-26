"""Busiest moments of a thread_cpu.c recording: user time of the game process's threads per sample window.

usage: peak.py FILE.csv FROM_S TO_S      Counts match.exe only. "Game code or graphics layer" leaves out dxmt-* threads,
which are the Mac graphics layer's own; the rest still holds Wine's and DXMT's share inside the game's own threads.
"""
import collections
import csv
import sys


def main(path: str, begin: float, end: float) -> None:
    last: dict[str, tuple[int, int]] = {}
    windows: dict[int, dict[str, float]] = collections.defaultdict(dict)
    with open(path) as f:
        for r in csv.DictReader(f):
            if r["process"] != "match.exe" or r["name"].startswith("dxmt"):
                continue
            t, u = int(r["t_ms"]), int(r["user_ns"])
            if r["thread"] in last and begin * 1000 <= t <= end * 1000 and t > last[r["thread"]][0]:
                windows[t][r["thread"]] = (u - last[r["thread"]][1]) / (t - last[r["thread"]][0]) / 1e6
            last[r["thread"]] = (t, u)
    totals = sorted(sum(w.values()) for w in windows.values())
    ones = sorted(max(w.values()) for w in windows.values())
    n = len(totals)
    for name, v in (("all together", totals), ("busiest thread", ones)):
        print(f"{name:15s} cores used: mean {sum(v) / n:.2f}  median {v[n // 2]:.2f}  p95 {v[int(n * 0.95)]:.2f}  most {v[-1]:.2f}"
              f"   = {v[int(n * 0.95)] * 8.333:.1f} ms of each 8.33 ms at p95, {v[-1] * 8.333:.1f} ms at most ({n} windows)")


if __name__ == "__main__":
    main(sys.argv[1], float(sys.argv[2]), float(sys.argv[3]))
