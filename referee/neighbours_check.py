#!/usr/bin/env python3
"""R1.5: judge the pictures of a neighbours_run.py run.

  neighbours_check.py RUN_FOLDER [--json FILE]

Two questions, answered from the pictures themselves:
1. Does every picture differ from the one before it (hash of every byte, and the
   middle of player 1's view, away from the screen displays)?
2. Is a picture drawn between two game steps really in between? While player 1
   turns steadily the view must slide by about half a step into the picture that
   shares a game tick with its neighbour, and by the other half after it.
Exit 0 only when both hold for 99 percent of the pictures. Only pictures shown
by the engine are counted: nothing here says when the screen showed them.
"""

import csv
import itertools
import json
import sys
from pathlib import Path

import numpy as np

NEEDED = 0.99
MARGIN = 100  # the largest slide looked for, in pixels


def slide(a: np.ndarray, b: np.ndarray) -> float:
    """How far picture b's content moved left since a, to a fraction of a pixel."""
    middle = a[:, MARGIN:-MARGIN].astype(np.float32)
    wide = b.astype(np.float32)
    errors = np.array(
        [np.mean((middle - wide[:, MARGIN - s : wide.shape[1] - MARGIN - s]) ** 2) for s in range(-MARGIN, MARGIN + 1)]
    )
    k = int(np.argmin(errors))
    if not 0 < k < len(errors) - 1:
        return float("nan")
    left, low, right = errors[k - 1 : k + 2]
    bend = left - 2 * low + right
    return k - MARGIN + (0.5 * (left - right) / bend if bend > 0 else 0.0)


def judge(run: Path) -> dict:
    ref = run / "Game/drive_c/Couch/ref"
    lines = (ref / "neighbours.csv").read_text().splitlines()
    head = dict(p.split("=") for p in lines[0].lstrip("# ").split())
    width, rows = int(head["width"]), int(head["rows"])
    data = list(csv.DictReader(lines[1:]))
    frame, tick = (np.array([int(r[k]) for r in data]) for k in ("frame", "tick"))
    ms = np.array([float(r["ms"]) for r in data])
    green = np.fromfile(ref / "green.bin", np.uint8).reshape(len(data), rows, width)
    if int(head["lost"]) or np.any(np.diff(frame) != 1):
        sys.exit("NOT COUNTED: pictures are missing, so neighbours cannot be compared")
    differ = np.array([a["hash"] != b["hash"] for a, b in itertools.pairwise(data)])
    # Player 1 has the top half. This band ends above the gun, which stands still:
    # with a few rows of it in view, the slide of a pale background was measured as almost 0.
    view = green[:, rows // 8 : rows // 4, width // 4 : width * 3 // 4]
    view_differs = np.any(view[1:] != view[:-1], axis=(1, 2))
    moved = np.array([slide(a, b) for a, b in itertools.pairwise(view)])
    same_tick = np.diff(tick) == 0  # the second picture was drawn with no new game step
    gap = np.diff(ms)
    typical = float(np.nanmedian(moved))
    # Half a step each time, not nothing and then a whole one.
    in_between = np.abs(moved - typical) < 0.5 * abs(typical)
    seconds = (ms[-1] - ms[0]) / 1000
    out = {
        "pictures": len(data),
        "seconds": round(seconds, 3),
        "pictures_a_second": round((len(data) - 1) / seconds, 2),
        "game_steps_a_second": round(float(tick[-1] - tick[0]) / seconds, 2),
        "steps_between_neighbours": {int(k): int(n) for k, n in zip(*np.unique(np.diff(tick), return_counts=True))},
        "ms_between_neighbours_p50_p99_max": [round(float(v), 3) for v in (*np.percentile(gap, [50, 99]), gap.max())],
        "neighbours_differ_percent": round(100 * float(differ.mean()), 3),
        "player_1_view_differs_percent": round(100 * float(view_differs.mean()), 3),
        "slide_median_px": round(typical, 3),
        "slide_into_pictures_without_a_new_step_median_px": round(float(np.nanmedian(moved[same_tick])), 3),
        "slide_into_pictures_with_a_new_step_median_px": round(float(np.nanmedian(moved[~same_tick])), 3),
        "slide_p1_p99_px": [round(float(v), 3) for v in np.nanpercentile(moved, [1, 99])],
        "slide_like_half_a_step_percent": round(100 * float(in_between.mean()), 3),
        "same_for_pictures_without_a_new_step_percent": round(100 * float(in_between[same_tick].mean()), 3),
    }
    clock = np.genfromtxt(ref / "clock.csv", delimiter=",", names=True)
    real = (clock["ms"][-1] - clock["ms"][0]) / 1000
    out["engine_seconds_per_real_second"] = round(float(clock["seconds"][1:].sum() / real), 4)
    out["passes_a_second"] = round((len(clock) - 1) / real, 2)
    out["answer"] = (
        "YES"
        if abs(typical) > 1
        and same_tick.sum() > len(data) // 3
        and min(differ.mean(), view_differs.mean(), in_between.mean(), in_between[same_tick].mean()) >= NEEDED
        else "NO"
    )
    return out


def main() -> None:
    args = sys.argv[1:]
    if len(args) not in (1, 3) or (len(args) == 3 and args[1] != "--json"):
        sys.exit(__doc__)
    text = json.dumps(judge(Path(args[0])), indent=1)
    print(text)
    if len(args) == 3:
        Path(args[2]).write_text(text + "\n")
    sys.exit(0 if '"answer": "YES"' in text else 1)


if __name__ == "__main__":
    main()
