#!/usr/bin/env python3
"""R1.5: record 10 seconds of steady turning at 120 frames a second in today's app.

  neighbours_run.py NAME [run.py OPTIONS] [-- MORE HOST ARGUMENTS]

Makes the private copy in build/r1-5 if there is none, writes the controller
recording and starts run.py's careful kind of run there: exclusive, silent, only
while nobody uses the Mac. Player 1 turns right all the time, player 2 steps left
and right. Judge it with neighbours_check.py.
"""

import subprocess
import sys
from pathlib import Path

import run

SOURCE = run.ROOT
ROOT = SOURCE.parent / "r1-5"
FROM, TO = 300, 900  # game ticks, 60 a second
TURN, STEP = 25000, 26000  # stick, of 32767


def recording(path: Path) -> None:
    rows = [(120, 0, 0, 0, 0, 0, 0, TURN, 0)]
    rows += [(t, 1, 0, 0, 0, STEP if n % 2 else -STEP, 0, 0, 0) for n, t in enumerate(range(120, TO + 60, 45))]
    path.write_text("# R1.5\n" + "".join(",".join(map(str, r)) + "\n" for r in sorted(rows)))


def main() -> None:
    run.ROOT, run.APP = ROOT, ROOT / "runtime/Apple"
    run.HOST = ROOT / "target/arm64ec-pc-windows-msvc/release/match.exe"
    run.__file__ = __file__  # run.py starts itself again inside the lock
    if sys.argv[1:2] == ["--inside-lock"]:
        run.main()
    own, more = sys.argv[1:], []
    if "--" in own:
        cut = own.index("--")
        own, more = own[:cut], own[cut + 1 :]
    if not own:
        sys.exit(__doc__)
    (ROOT / "runs").mkdir(parents=True, exist_ok=True)
    for part in ("Halo Couch.app", "runtime", "Library"):
        if not (ROOT / part).exists():
            subprocess.run(["cp", "-cRP", SOURCE / part, ROOT / part], check=True)
    recording(ROOT / "turn.csv")
    host = "--title halo3 --mode 3 --map 81 --players 2 --width 1280 --height 720 --quality 1 --fov 78"
    host += " --variant game_variants/slayer-0_010.bin --mute --seconds 60 --hz 120 --vsync 1 --input input.csv"
    host += f" --end-tick {TO + 20} --neighbours {FROM},{TO} --shot-ticks 240 --record {own[0]}"
    sys.argv[1:] = [*own, "--timing", "--input", str(ROOT / "turn.csv"), "--", *host.split(), *more]
    run.main()


if __name__ == "__main__":
    main()
