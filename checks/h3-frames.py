"""h3-frames.py LOG.csv: judges 60 seconds of a match on the real screen. Exit 1 when a limit is missed.

Limits (finish table, H3-FINAL): no two refreshes missed in a row, 99% of refreshes with a new picture, 60.0 +- 0.5 game
steps in a second. Times are Metal's own times of light (`presented`). The first second of play is not counted.
"""

import csv
import itertools
import statistics
import sys

SECONDS = 60.0


def main() -> int:
    with open(sys.argv[1]) as f:
        lines = [x for x in f if not x.startswith("#")]
    rows = [r for r in csv.DictReader(lines) if float(r["presented"]) > 0]
    rows.sort(key=lambda r: float(r["presented"]))
    steps = [int(r["game_step"]) for r in rows]
    # The engine's count is that of the last map until the new one runs: play begins where it last went back.
    back = max((i for i in range(1, len(steps)) if steps[i] < steps[i - 1]), default=0)
    begin = next((i for i in range(back, len(steps)) if steps[i] > 0), None)
    if begin is None:
        print("no play in this log")
        return 1
    start = float(rows[begin]["presented"]) + 1.0
    inside = [r for r in rows if start <= float(r["presented"]) <= start + SECONDS]
    when = [float(r["presented"]) for r in inside]
    if not when or when[-1] - when[0] < SECONDS - 0.5:
        print(f"only {when[-1] - when[0] if when else 0:.1f} s of play")
        return 1
    gaps = [b - a for a, b in itertools.pairwise(when)]
    period = statistics.median(gaps)
    held = [max(1, round(g / period)) for g in gaps]
    refreshes = sum(held)
    missed = refreshes - len(held)
    row = max(held) - 1
    pictures = len({r["frame"] for r in inside}) - 1
    span = when[-1] - when[0]
    rate = (int(inside[-1]["game_step"]) - int(inside[0]["game_step"])) / span
    ms = sorted(g * 1e3 for g in gaps)
    p99 = ms[int(len(ms) * 0.99)]
    share = 100 * pictures / refreshes
    bad = []
    if not 119 < 1 / period < 121:
        bad.append(f"the screen runs at {1 / period:.1f} Hz")
    if row > 1:
        bad.append(f"{row} refreshes missed in a row")
    if share < 99:
        bad.append("too few new pictures")
    if abs(rate - 60) > 0.5:
        bad.append("not 60 steps a second")
    print(
        f"{'FAIL' if bad else 'PASS'} {sys.argv[1].rsplit('/', 1)[-1]}: {refreshes} refreshes, {missed} missed, "
        f"longest row {row}, {share:.2f}% new pictures, {rate:.2f} steps/s, {pictures / span:.2f} pictures/s, "
        f"p99 {p99:.2f} ms, longest {ms[-1]:.2f} ms" + (f" ({'; '.join(bad)})" if bad else "")
    )
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
