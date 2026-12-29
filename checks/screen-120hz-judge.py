#!/usr/bin/env python3
"""Judge a 4K 120 Hz screen-timing CSV and classify any bottleneck.

Limits match checks/h3-frames.py (never weakened). Two things are stricter or closer here:
- Refreshes are always counted at the screen's 120 Hz. h3-frames.py takes the usual gap between two pictures for one
  refresh, so a game that shows every second one would be judged as if on a 60 Hz screen, with half of its misses gone.
- The window begins one second into the last stretch of play that is long enough for it. The engine's step count goes
  back when a map begins, and a mission's goes back to its last checkpoint as the match closes. What comes after that is
  no play. A log without a long enough stretch fails.

- screen refresh in (119, 121) Hz
- longest consecutive missed refreshes <= 1
- >= 99.0% of refreshes with a new picture
- 60.0 +- 0.5 game steps/s over the window, and every second of it within 3 (unless --wall-clock is passed for engines
  without an engine step counter)

A failure is put down to GPU, D3D11 encode or CPU from the late pictures alone, not from the slowest of all pictures.
The GPU time is the game's own drawing (game_gpu_ms), and only when at least 95% of the pictures have it. Otherwise the
line says so, shows the copy to the screen instead, and names no cause.
"""

from __future__ import annotations

import argparse
import csv
import itertools
import math
import statistics
import sys
from dataclasses import dataclass

SCREEN_HZ = 120.0
# One second holds 60 steps give or take one at each end, and the pictures' times are not exact.
SECOND_TOLERANCE = 3.0
ENOUGH_GPU_TIMES = 0.95
ENCODE_LIMIT_MS = 3.5


@dataclass(frozen=True)
class Verdict:
    passed: bool
    refreshes: int
    missed: int
    longest_row: int
    new_share_pct: float
    step_rate: float
    fps: float
    p99_gap_ms: float
    max_gap_ms: float
    p50_gpu_ms: float
    p99_gpu_ms: float
    p99_encode_ms: float
    p50_wait_ms: float
    bottleneck: str
    reasons: tuple[str, ...]
    p50_encode_ms: float = math.nan
    p50_copy_ms: float = math.nan
    p99_copy_ms: float = math.nan
    # Share of the pictures that have the game's own GPU time. Below 0.95 the GPU numbers above are the copy's.
    game_gpu_share: float = 0.0
    late: int = 0
    late_gpu: int = 0
    worst_second: float = math.nan


def nothing(bottleneck: str, reason: str) -> Verdict:
    """A log with nothing that can be judged."""
    nan = math.nan
    return Verdict(
        passed=False,
        refreshes=0,
        missed=0,
        longest_row=0,
        new_share_pct=0.0,
        step_rate=0.0,
        fps=0.0,
        p99_gap_ms=nan,
        max_gap_ms=nan,
        p50_gpu_ms=nan,
        p99_gpu_ms=nan,
        p99_encode_ms=nan,
        p50_wait_ms=nan,
        bottleneck=bottleneck,
        reasons=(reason,),
    )


def worst_second(when: list[float], steps: list[int]) -> float:
    """The step rate, over the whole seconds of the window, that is furthest from 60."""
    worst, first = math.nan, 0
    for i in range(1, len(when)):
        span = when[i] - when[first]
        # A hair less than a second counts: 120 refreshes added up need not make exactly 1.0.
        if span >= 1.0 - 1e-6:
            rate = (steps[i] - steps[first]) / span
            if math.isnan(worst) or abs(rate - 60.0) > abs(worst - 60.0):
                worst = rate
            first = i
    return worst


def play_starts(shown: list[dict[str, str]]) -> list[tuple[int, int]]:
    """First and last row of every stretch in which the step count runs and never goes back."""
    steps = [int(r.get("game_step", "0")) for r in shown]
    edges = [0, *(i for i in range(1, len(steps)) if steps[i] < steps[i - 1])]
    out = []
    for a, b in itertools.pairwise([*edges, len(steps)]):
        begin = next((i for i in range(a, b) if steps[i] > 0), None)
        if begin is not None:
            out.append((begin, b - 1))
    return out


def percentile(values: list[float], p: float) -> float:
    if not values:
        return math.nan
    ordered = sorted(values)
    idx = min(len(ordered) - 1, max(0, int(len(ordered) * p)))
    return ordered[idx]


def parse_float(raw: str | None) -> float:
    if raw is None or raw == "":
        return math.nan
    try:
        return float(raw)
    except ValueError:
        return math.nan


def judge_rows(
    rows: list[dict[str, str]],
    window_seconds: float,
    wall_clock_steps: bool,
) -> Verdict:
    shown = [r for r in rows if parse_float(r.get("presented")) > 0.0]
    shown.sort(key=lambda r: float(r["presented"]))
    if len(shown) < 2:
        return nothing("NO_FRAMES", "no shown frames in log")

    stretches = play_starts(shown)
    at = [float(r["presented"]) for r in shown]
    enough = [p for p in stretches if at[p[1]] - at[p[0]] >= window_seconds + 1.0]
    begin, last = (enough or stretches or [(None, 0)])[-1]
    if begin is None:
        return nothing("NO_PLAY", "no play in this log")

    start = float(shown[begin]["presented"]) + 1.0
    inside = [
        r
        for r in shown[begin : last + 1]
        if start <= float(r["presented"]) <= start + window_seconds
    ]
    when = [float(r["presented"]) for r in inside]
    if len(when) < 2 or when[-1] - when[0] < window_seconds - 0.5:
        got = (when[-1] - when[0]) if len(when) >= 2 else 0.0
        short = f"only {got:.1f} s of play (wanted {window_seconds:.1f} s)"
        return nothing("SHORT_RUN", short)

    gaps = [b - a for a, b in itertools.pairwise(when)]
    # A MacBook's screen may show a late picture half a refresh later. That refresh is missed, so halves count up.
    held = [max(1, math.floor(g * SCREEN_HZ + 0.51)) for g in gaps]
    # What the screen really runs at, from the pictures that came one after the other. Without any, from all of them: a
    # 60 Hz screen, or a game that shows every second refresh.
    one = [g for g, n in zip(gaps, held, strict=True) if n == 1]
    hz = 1.0 / statistics.median(one or gaps)
    refreshes = sum(held)
    missed = refreshes - len(held)
    longest_row = max(held) - 1
    pictures = len({r["frame"] for r in inside}) - 1
    span = when[-1] - when[0]
    step_rate = (int(inside[-1]["game_step"]) - int(inside[0]["game_step"])) / span
    fps = pictures / span
    gap_ms = [g * 1e3 for g in gaps]
    p99_gap = percentile(gap_ms, 0.99)
    max_gap = max(gap_ms)
    share = 100.0 * pictures / refreshes

    copy_ms = [
        (g1 - g0) * 1e3
        for r in inside
        if math.isfinite(g0 := parse_float(r.get("gpu_start")))
        and math.isfinite(g1 := parse_float(r.get("gpu_end")))
        and g1 >= g0
    ]
    game_ms = [
        v
        for r in inside
        if math.isfinite(v := parse_float(r.get("game_gpu_ms"))) and v >= 0.0
    ]
    gpu_share = len(game_ms) / len(inside)
    known = gpu_share >= ENOUGH_GPU_TIMES
    gpu_ms = game_ms if known else copy_ms
    enc_ms = [
        v
        for r in inside
        if math.isfinite(v := parse_float(r.get("encode_ms"))) and v >= 0.0
    ]
    wait_ms = [
        v
        for r in inside
        if math.isfinite(v := parse_float(r.get("drawable_wait_ms"))) and v >= 0.0
    ]
    p50_gpu = percentile(gpu_ms, 0.50)
    p99_gpu = percentile(gpu_ms, 0.99)
    p99_enc = percentile(enc_ms, 0.99)
    p50_wait = percentile(wait_ms, 0.50)

    # The late pictures: each one that left a refresh without a new picture before it.
    late = [r for r, n in zip(inside[1:], held, strict=True) if n > 1]
    late_gpu = sum(parse_float(r.get("game_gpu_ms")) > 1e3 / SCREEN_HZ for r in late)
    late_encode = sum(parse_float(r.get("encode_ms")) > ENCODE_LIMIT_MS for r in late)
    worst = worst_second(when, [int(r["game_step"]) for r in inside])

    reasons: list[str] = []
    if not (119.0 < hz < 121.0):
        other = "" if one else " (no two pictures one refresh apart)"
        reasons.append(f"the screen runs at {hz:.1f} Hz{other}")
    if longest_row > 1:
        reasons.append(f"{longest_row} refreshes missed in a row")
    if share < 99.0:
        reasons.append("too few new pictures")
    if not wall_clock_steps and abs(step_rate - 60.0) > 0.5:
        reasons.append("not 60 steps a second")
    if not wall_clock_steps and abs(worst - 60.0) > SECOND_TOLERANCE:
        reasons.append(f"one second ran at {worst:.1f} steps")

    if not reasons:
        bottleneck = "NONE"
    elif not late:
        bottleneck = "NO_LATE_PICTURES"
    elif not known:
        bottleneck = "UNKNOWN_WITHOUT_GAME_GPU_TIME"
    elif 2 * late_gpu > len(late):
        bottleneck = "GPU"
    elif 2 * late_encode > len(late):
        bottleneck = "D3D11_ENCODE"
    else:
        bottleneck = "CPU"

    return Verdict(
        passed=not reasons,
        refreshes=refreshes,
        missed=missed,
        longest_row=longest_row,
        new_share_pct=share,
        step_rate=step_rate,
        fps=fps,
        p99_gap_ms=p99_gap,
        max_gap_ms=max_gap,
        p50_gpu_ms=p50_gpu,
        p99_gpu_ms=p99_gpu,
        p99_encode_ms=p99_enc,
        p50_wait_ms=p50_wait,
        bottleneck=bottleneck,
        reasons=tuple(reasons),
        p50_encode_ms=percentile(enc_ms, 0.50),
        p50_copy_ms=percentile(copy_ms, 0.50),
        p99_copy_ms=percentile(copy_ms, 0.99),
        game_gpu_share=gpu_share,
        late=len(late),
        late_gpu=late_gpu,
        worst_second=worst,
    )


def self_test() -> int:
    def make_rows(
        seconds: float,
        *,
        step_per_sec: float = 60.0,
        gpu_ms: float = 2.0,
        game_gpu_ms: float | None = None,
        enc_ms: float = 0.5,
        drop_burst_at: int | None = None,
    ) -> list[dict[str, str]]:
        out: list[dict[str, str]] = []
        t = 100.0
        dt = 1.0 / 120.0
        n = int((seconds + 2.0) * 120)
        for i in range(n):
            if drop_burst_at is not None and drop_burst_at <= i < drop_burst_at + 3:
                t += dt
                continue
            step = max(1, int((t - 100.0) * step_per_sec))
            out.append(
                {
                    "frame": str(i + 1),
                    "presented": f"{t:.9f}",
                    "gpu_start": f"{t - 0.01:.9f}",
                    "gpu_end": f"{t - 0.01 + gpu_ms / 1e3:.9f}",
                    "game_gpu_ms": f"{gpu_ms if game_gpu_ms is None else game_gpu_ms:.4f}",
                    "encode_ms": f"{enc_ms:.4f}",
                    "drawable_wait_ms": "4.0000",
                    "game_step": str(step),
                }
            )
            t += dt
        return out

    v_ok = judge_rows(make_rows(10.0), 10.0, wall_clock_steps=False)
    assert v_ok.passed and v_ok.bottleneck == "NONE", v_ok

    v_cpu = judge_rows(
        make_rows(10.0, gpu_ms=2.0, enc_ms=0.6, drop_burst_at=400),
        10.0,
        wall_clock_steps=False,
    )
    assert not v_cpu.passed and v_cpu.bottleneck == "CPU", v_cpu

    v_gpu = judge_rows(
        make_rows(10.0, gpu_ms=9.2, enc_ms=0.6, drop_burst_at=400),
        10.0,
        wall_clock_steps=False,
    )
    assert not v_gpu.passed and v_gpu.bottleneck == "GPU", v_gpu

    v_enc = judge_rows(
        make_rows(10.0, gpu_ms=3.0, enc_ms=4.5, drop_burst_at=400),
        10.0,
        wall_clock_steps=False,
    )
    assert not v_enc.passed and v_enc.bottleneck == "D3D11_ENCODE", v_enc

    v_pace = judge_rows(
        make_rows(10.0, step_per_sec=66.0), 10.0, wall_clock_steps=False
    )
    assert not v_pace.passed and any("60 steps" in r for r in v_pace.reasons), v_pace

    v_wall = judge_rows(make_rows(10.0, step_per_sec=66.0), 10.0, wall_clock_steps=True)
    assert v_wall.passed, v_wall

    # Every second refresh: 60 pictures a second on a 120 Hz screen miss half of them.
    half = judge_rows(make_rows(10.0)[::2], 10.0, wall_clock_steps=False)
    assert not half.passed and 49.0 < half.new_share_pct < 51.0, half
    assert abs(half.missed - half.refreshes / 2) <= 1, half
    # A screen at another rate is named, whatever the pictures do.
    slow = make_rows(10.0)
    for i, r in enumerate(slow):
        r["presented"] = f"{100.0 + i / 100.0:.9f}"
    v_slow = judge_rows(slow, 9.0, wall_clock_steps=True)
    assert not v_slow.passed and "the screen runs at 100.0 Hz" in v_slow.reasons, v_slow

    # The match closes: the count falls back to the last checkpoint and runs on for a moment.
    closing = make_rows(12.0)
    end = float(closing[-1]["presented"])
    for i, r in enumerate(make_rows(1.0)):
        r["presented"] = f"{end + (i + 1) / 120.0:.9f}"
        r["game_step"] = str(300 + i // 2)
        closing.append(r)
    v_close = judge_rows(closing, 10.0, wall_clock_steps=False)
    assert v_close.passed and abs(v_close.step_rate - 60.0) < 0.5, v_close
    # The last map's count before play begins is still no play, and too little play is still too little.
    before = [
        dict(r, game_step="5000", presented=f"{99.0 - i / 120.0:.9f}")
        for i, r in enumerate(closing[:240])
    ]
    assert judge_rows(before + closing, 10.0, wall_clock_steps=False).passed
    short = judge_rows(closing, 14.0, wall_clock_steps=False)
    assert not short.passed and short.bottleneck == "SHORT_RUN", short
    # A long stretch that misses is not excused by a good but short one after it.
    bad = make_rows(12.0, drop_burst_at=400) + closing[len(make_rows(12.0)) :]
    assert not judge_rows(bad, 10.0, wall_clock_steps=False).passed

    # The game's own drawing decides, not the copy.
    drawn = make_rows(10.0, game_gpu_ms=9.1, drop_burst_at=400)
    v_drawn = judge_rows(drawn, 10.0, wall_clock_steps=False)
    assert v_drawn.bottleneck == "GPU" and v_drawn.p50_gpu_ms == 9.1, v_drawn

    # Slow pictures that came in time say nothing about the late ones.
    elsewhere = make_rows(10.0, drop_burst_at=400)
    for r in elsewhere[600:700]:
        r["game_gpu_ms"] = "12.0"
    v_elsewhere = judge_rows(elsewhere, 10.0, wall_clock_steps=False)
    assert v_elsewhere.p99_gpu_ms == 12.0 and v_elsewhere.bottleneck == "CPU", (
        v_elsewhere
    )

    # Too few GPU times of the game: the numbers are the copy's, and no cause is named.
    holes = make_rows(10.0, gpu_ms=9.2, drop_burst_at=400)
    for r in holes[::10]:
        r["game_gpu_ms"] = ""
    v_holes = judge_rows(holes, 10.0, wall_clock_steps=False)
    assert v_holes.bottleneck == "UNKNOWN_WITHOUT_GAME_GPU_TIME", v_holes
    assert v_holes.game_gpu_share < 0.95, v_holes

    # A screen at 60 Hz shows no two pictures one refresh apart, and is still named.
    sixty = make_rows(10.0)[::2]
    v_sixty = judge_rows(sixty, 9.0, wall_clock_steps=False)
    assert any("runs at 60.0 Hz" in r for r in v_sixty.reasons), v_sixty

    # Fast then slow, sixty on the whole: each second is looked at too.
    uneven = make_rows(10.0)
    begin = float(uneven[0]["presented"])
    for r in uneven:
        t = float(r["presented"]) - begin - 1.0
        steps = 90.0 * t if t < 5.0 else 450.0 + 30.0 * (t - 5.0)
        r["game_step"] = str(100 + int(steps))
    v_uneven = judge_rows(uneven, 10.0, wall_clock_steps=False)
    assert abs(v_uneven.step_rate - 60.0) <= 0.5, v_uneven
    assert not v_uneven.passed and v_uneven.bottleneck == "NO_LATE_PICTURES", v_uneven
    assert any("one second ran at" in r for r in v_uneven.reasons), v_uneven

    print("PASS screen-120hz-judge self-test")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("csv_path", nargs="?", help="Frame log CSV written by hn-app --log")
    ap.add_argument(
        "--seconds", type=float, default=60.0, help="Measured window length"
    )
    ap.add_argument(
        "--wall-clock",
        action="store_true",
        help="Skip step-rate gate for engines without an engine step counter (Halo CE/2)",
    )
    ap.add_argument("--self-test", action="store_true", help="Run built-in unit checks")
    args = ap.parse_args()

    if args.self_test:
        return self_test()
    if not args.csv_path:
        ap.error("csv_path is required unless --self-test is passed")

    with open(args.csv_path, encoding="utf-8") as f:
        lines = [line for line in f if not line.startswith("#")]
    rows = list(csv.DictReader(lines))
    v = judge_rows(rows, args.seconds, wall_clock_steps=args.wall_clock)

    name = args.csv_path.rsplit("/", 1)[-1]
    step_note = (
        f"{v.step_rate:.2f} steps/s (by the clock: speed NOT CHECKED)"
        if args.wall_clock
        else f"{v.step_rate:.2f} steps/s"
    )
    if v.game_gpu_share >= ENOUGH_GPU_TIMES:
        gpu = f"game gpu p50/p99 {v.p50_gpu_ms:.2f}/{v.p99_gpu_ms:.2f} ms, "
    else:
        gpu = f"game gpu time on only {100 * v.game_gpu_share:.0f}% of pictures, "
    diag = (
        f"{gpu}copy gpu p50/p99 {v.p50_copy_ms:.2f}/{v.p99_copy_ms:.2f} ms, "
        f"enc p50/p99 {v.p50_encode_ms:.2f}/{v.p99_encode_ms:.2f} ms, wait p50 {v.p50_wait_ms:.2f} ms, "
        f"late pictures {v.late}, of them GPU over one refresh {v.late_gpu}"
    )
    tail = f" ({'; '.join(v.reasons)} | bottleneck={v.bottleneck})" if v.reasons else ""
    print(
        f"{'PASS' if v.passed else 'FAIL'} {name}: {v.refreshes} refreshes, "
        f"{v.missed} missed, longest row {v.longest_row}, {v.new_share_pct:.2f}% new, "
        f"{step_note}, {v.fps:.2f} fps, p99 {v.p99_gap_ms:.2f} ms, max {v.max_gap_ms:.2f} ms | "
        f"{diag}{tail}"
    )
    return 0 if v.passed else 1


if __name__ == "__main__":
    sys.exit(main())
