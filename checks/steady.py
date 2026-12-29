"""python3 -I steady.py [LOG] CLASSIC.png PICTURE.png...: a player who stands still sees nearly the same picture again
and again. Exit 1 if not, and 3 if the Mac was too slow to judge.

LOG is what the match said. A picture that comes late counts for every step it was asked for, so on a busy Mac several
files have one picture. If fewer than FEWEST were drawn, that is neither a pass nor a fault of the app: play it again. If
enough were drawn and they still are all alike, the picture stands still, and that is a fault.

Halo 2's Anniversary graphics drew the weapon, trees and the sky with the bones of other things, others in every picture:
huge black pieces before the view, 0 missing pipelines and 0 graphics errors, so nothing noticed (28 December 2026). The
pictures come from one match in which nobody presses anything, a few steps apart. Between two of them at most MOST of the
view may change its brightness by more than JUMP of 255; the bands at the top and bottom, with the HUD, do not count.
Repaired it was 0.1 %, before 31 to 77 %. Not for a match that moves or fights: turning round changes everything as well.

Classic graphics never had the fault, so they must not pass for the new ones. The first picture is from before View is
pressed, and at least CHANGED of the view must jump after it: a tank that drives up to the player changes 19 %, the new
graphics 50 to 73 %. No picture may be of a film, where View does nothing: each must show the blue display of the weapon at
the top right. It is blue in 39 to 44 % of its corner, in 60 pictures of films that corner was in at most 1.2 %.
It cannot see what is missing or wrong in every picture alike. A large thing that flies past can fail a good run.
"""

import re
import struct
import sys
import zlib
from pathlib import Path

BLOCK = 8
JUMP = 40
MOST = 0.05
CHANGED = 0.35
BLUE = 50  # more blue than red, of 255
DISPLAY = (0.3, 0.6)  # a blue sky would fill the corner
FEWEST = 5  # different pictures; fewer show nothing


def rows(path: Path) -> tuple[int, int, list[bytearray]]:
    """Bytes of a pixel, width and unpacked lines of a PNG with 8 bits a channel, as the app writes it."""
    data = path.read_bytes()
    at, packed, head = 8, b"", b""
    while at < len(data):
        size, kind = struct.unpack_from(">I4s", data, at)
        body = data[at + 8 : at + 8 + size]
        head = body if kind == b"IHDR" else head
        packed += body if kind == b"IDAT" else b""
        at += size + 12
    width, height, depth, color, _, _, laced = struct.unpack(">IIBBBBB", head)
    if depth != 8 or color not in (2, 6) or laced:
        raise SystemExit(f"FAILED: {path} is no PNG as the app writes them")
    each = 3 if color == 2 else 4
    raw, line = zlib.decompress(packed), width * each
    done, above = [], bytearray(line)
    for y in range(height):
        start = y * (line + 1)
        way, now = raw[start], bytearray(raw[start + 1 : start + 1 + line])
        for x in range(line) if way else ():
            left = now[x - each] if x >= each else 0
            up = above[x]
            corner = above[x - each] if x >= each else 0
            if way == 1:
                guess = left
            elif way == 2:
                guess = up
            elif way == 3:
                guess = (left + up) // 2
            else:
                far = left + up - corner
                guess = min((left, up, corner), key=lambda v: abs(far - v))
            now[x] = (now[x] + guess) & 255
        done.append(now)
        above = now
    return each, width, done


def look(path: Path) -> tuple[list[float], float]:
    """The brightness of each piece of the view, from the green of its pixels, and how much of the display's corner is blue."""
    each, width, lines = rows(path)
    high = len(lines)
    left, right = width * 84 // 100 * each, width * 98 // 100 * each
    corner = [blue - red > BLUE for x in lines[high * 3 // 100 : high * 14 // 100] for red, blue in zip(x[left:right:each], x[left + 2 : right : each], strict=True)]
    lines = lines[high // 10 : high * 17 // 20]
    across = width // BLOCK
    out = []
    for y in range(0, len(lines) - BLOCK + 1, BLOCK):
        for x in range(across):
            some = [sum(line[x * BLOCK * each + 1 : (x + 1) * BLOCK * each : each]) for line in lines[y : y + BLOCK]]
            out.append(sum(some) / BLOCK**2)
    return out, sum(corner) / len(corner)


def jumps(one: list[float], two: list[float]) -> float:
    """The share of the view whose brightness is not the same in both."""
    return sum(abs(a - b) > JUMP for a, b in zip(one, two, strict=True)) / len(one)


def drawn(log: str, steps: list[str]) -> int:
    """How many pictures the match drew for these steps, by the numbers in its lines `picture 867 at step 1031: ...`."""
    found = re.findall(r"^picture (\d+) at step \d+: (.*)$", log, re.MULTILINE)
    return len({number for number, file in found if Path(file).name in steps})


def main() -> None:
    log, words = "", sys.argv[1:]
    if words and not words[0].endswith(".png"):
        log = Path(words.pop(0)).read_text(errors="replace")
    paths = [Path(p) for p in words]
    different = len({p.read_bytes() for p in paths[1:]})
    many = drawn(log, [p.name for p in paths[1:]])
    if different < FEWEST and 0 < many < FEWEST:
        print(f"TOO SLOW TO JUDGE: only {many} pictures were drawn for {len(paths) - 1} moments, at least {FEWEST} are needed")
        sys.exit(3)
    if different < FEWEST:
        raise SystemExit(f"FAILED: {different} different pictures, at least {FEWEST} are needed")
    looks = [look(p) for p in paths]
    for path, (_, display) in zip(paths, looks, strict=True):
        if not DISPLAY[0] <= display <= DISPLAY[1]:
            raise SystemExit(f"FAILED: {path.name} does not show the weapon's display ({display:.1%} blue): a film still runs")
    before, *seen = [view for view, _ in looks]
    change = jumps(before, seen[0])
    print(f"with View {change:.1%} jumps")
    if change < CHANGED:
        raise SystemExit(f"FAILED: less than {CHANGED:.0%} changed with View: these are no Anniversary graphics")
    worst, where = max(
        (jumps(one, two), f"{p.name} and {q.name}")
        for one, two, p, q in zip(seen, seen[1:], paths[1:], paths[2:], strict=False)
    )
    print(f"{different} different pictures of a player who stands still: at most {worst:.1%} jumps, between {where}")
    if worst > MOST:
        raise SystemExit(f"FAILED: more than {MOST:.0%}: something comes and goes from picture to picture")


if __name__ == "__main__":
    main()
