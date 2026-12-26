#!/usr/bin/env python3
"""Write the fixed controller recording. Same seed and options, same file, always.

  make_input.py OUT.csv [SEED] [TICKS] [PLAYERS]

One row per change: tick,seat,buttons,left_trigger,right_trigger,lx,ly,rx,ry
(XInput numbers). A row holds until that seat's next row. Tick numbers are the
engine's own game ticks, so the recording does not depend on real time.
"""

import random
import sys

A, B, X, LB, RB, L3 = 0x1000, 0x2000, 0x4000, 0x0100, 0x0200, 0x0040


def main() -> None:
    out, seed, ticks, players = [*sys.argv[1:], *["7", "3600", "2"][len(sys.argv) - 2 :]][:4]
    rows = []
    for seat in range(int(players)):
        rng = random.Random(int(seed) * 100 + seat)
        now = 60 + seat * 7
        while now < int(ticks):
            stick = [rng.choice([0, 0, 14000, 25000, 32000, -20000]) for _ in range(2)]
            look = [rng.choice([0, 0, 9000, -9000, 18000, -18000]), rng.choice([0, 0, 5000, -5000])]
            buttons = rng.choice([0, 0, 0, A, A, B, X, LB, RB, L3])
            triggers = [rng.choice([0, 0, 0, 255]), rng.choice([0, 255, 255])]
            rows.append((now, seat, buttons, *triggers, *stick, *look))
            now += rng.randint(8, 50)
    rows.sort()
    with open(out, "w") as f:
        f.write(f"# seed {seed}, ticks {ticks}, players {players}\n")
        f.writelines(",".join(map(str, r)) + "\n" for r in rows)


if __name__ == "__main__":
    main()
