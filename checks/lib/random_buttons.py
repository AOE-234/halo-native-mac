"""What the thumbs and fingers of the players do in a match with random buttons, for checks/random-play.py."""

import random

UP, DOWN, LEFT, RIGHT, VIEW = 0x1, 0x2, 0x4, 0x8, 0x20
LEFT_CLICK, RIGHT_CLICK, LB, RB = 0x40, 0x80, 0x100, 0x200
A, B, X, Y = 0x1000, 0x2000, 0x4000, 0x8000
FULL = 32767


def buttons(seat: int, steps: int, rng: random.Random) -> list[tuple[int, int, str]]:
    """One player's rows. Each thing a thumb or finger does runs on its own clock, so they meet in every order."""
    # What is held: chance to begin in a step, shortest and longest time.
    habits = {
        A: (0.010, 3, 20),
        B: (0.008, 3, 10),
        X: (0.006, 3, 70),  # short: reload. Long: get in, pick up.
        Y: (0.004, 3, 10),
        LB: (0.006, 3, 90),
        RB: (0.006, 3, 40),
        LEFT_CLICK: (0.004, 5, 60),
        RIGHT_CLICK: (0.012, 3, 150),  # the scope: taps and long holds
        **dict.fromkeys((UP, DOWN, LEFT, RIGHT), (0.002, 3, 10)),
        VIEW: (0.001, 5, 10),
    }
    held: dict[int, int] = {}
    fire = grenade = walk = look = 0
    move = turn = (0, 0)
    rows = []
    last = ""
    for step in range(steps):
        for button, (chance, short, long) in habits.items():
            if button not in held and rng.random() < chance:
                held[button] = step + rng.randint(short, long)
        held = {b: end for b, end in held.items() if end > step}
        now = sum(held)
        # Films are left, and a weapon is chosen where the game asks.
        if step < 700 and step % 60 < 6:
            now = Y if step % 180 < 60 else A
        if fire <= step and rng.random() < 0.03:
            fire = step + rng.randint(3, 90)
        if grenade <= step and rng.random() < 0.006:
            grenade = step + rng.randint(3, 8)
        if walk <= step:
            walk = step + rng.randint(10, 150)
            still = rng.random() < 0.2
            move = (0, 0) if still else (rng.randint(-FULL, FULL), rng.randint(-FULL // 2, FULL))
        if look <= step:
            look = step + rng.randint(5, 60)
            # Mostly near the horizon, where things are.
            turn = rng.choice(
                [(0, 0), (rng.randint(-FULL, FULL), 0), (rng.randint(-FULL, FULL), rng.randint(-9000, 9000))]
            )
        row = f"{now},{255 * (grenade > step)},{255 * (fire > step)},{move[0]},{move[1]},{turn[0]},{turn[1]}"
        if row != last:
            rows.append((step, seat, row))
            last = row
    return rows


def script(players: int, steps: int, seed: str, views: tuple[int, ...] = ()) -> str:
    """The rows of all players. At `views` player 1 presses View and nothing else for a sixth of a second."""
    rows = []
    for seat in range(players):
        rows += buttons(seat, steps, random.Random(f"{seed}/{seat}"))
    for view in views:
        before = [row for row in rows if row[1] == 0 and row[0] < view + 10]
        rows = [row for row in rows if row[1] != 0 or not view <= row[0] <= view + 10 or row[0] == view + 10]
        rows.append((view, 0, f"{VIEW},0,0,0,0,0,0"))
        if before and not any(row[:2] == (view + 10, 0) for row in rows):
            rows.append((view + 10, 0, before[-1][2]))
    rows.sort(key=lambda r: r[:2])
    return "".join(f"{step},{seat},{row}\n" for step, seat, row in rows)
