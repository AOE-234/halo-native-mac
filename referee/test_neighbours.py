#!/usr/bin/env python3
"""Checks neighbours_check.py with made-up runs: 120 real pictures pass; doubled or uneven ones must not."""

import tempfile
from pathlib import Path

import numpy as np

import neighbours_check as check

WIDTH, ROWS, COUNT = 640, 90, 240
scene = np.random.default_rng(5).integers(0, 256, (ROWS, 6000)).astype(np.float32)
for _ in range(3):  # soft enough to slide by parts of a pixel
    scene = (np.roll(scene, 1, 1) + scene + np.roll(scene, -1, 1)) / 3


def picture(at: float) -> np.ndarray:
    k, part = int(at), at - int(at)
    return (scene[:, k : k + WIDTH] * (1 - part) + scene[:, k + 1 : k + 1 + WIDTH] * part).astype(np.uint8)


def answer(places: list[float], dot: bool = False, skip: bool = False) -> dict:
    with tempfile.TemporaryDirectory() as d:
        ref = Path(d) / "Game/drive_c/Couch/ref"
        ref.mkdir(parents=True)
        views = [picture(p) for p in places]
        if dot:  # something small moves in the corner of an otherwise repeated picture
            for n, v in enumerate(views):
                v[-1, -1] = n % 251
        lines = [f"{n + (skip and n > 9)},{300 + n // 2},{n * 8.333},{hash(v.tobytes()):x}" for n, v in enumerate(views)]
        (ref / "neighbours.csv").write_text(f"# width={WIDTH} rows={ROWS} lost=0\nframe,tick,ms,hash\n" + "\n".join(lines))
        (ref / "clock.csv").write_text("tick,ms,seconds\n" + "".join(f"300,{n * 8},0.009\n" for n in range(9)))
        np.array(views).tofile(ref / "green.bin")
        return check.judge(Path(d))


good = answer([8 + 6.3 * n for n in range(COUNT)])
assert good["engine_seconds_per_real_second"] == 1.125 and good["passes_a_second"] == 125
assert good["answer"] == "YES" and abs(abs(good["slide_median_px"]) - 6.3) < 0.2, good
doubled = [8 + 12.6 * (n // 2) for n in range(COUNT)]
for made in (
    answer(doubled),
    answer(doubled, dot=True),
    answer([8 + 12.6 * (n // 2) + n % 2 for n in range(COUNT)]),  # hardly in between
    answer([500.0] * COUNT, dot=True),
):
    assert made["answer"] == "NO", made
try:
    answer([8 + 6.3 * n for n in range(COUNT)], skip=True)
except SystemExit as e:
    assert "NOT COUNTED" in str(e)
else:
    raise AssertionError("a missing picture was accepted")
print("neighbour checks passed")
