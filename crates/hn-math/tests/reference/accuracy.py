"""How far our answers are from the true ones, and whether every special case is what C and Windows define.

usage: python3 -I accuracy.py MPMATH_WHEEL DIR OUT
Reads DIR/NAME.in and OUT/NAME.out (see examples/hn-math-check.rs). The true value comes from mpmath with 140 bits, or
from whole-number arithmetic where a function is exact. Errors are in units in the last place (ULP) of the result.
"""

import importlib
import math
import struct
import sys
import types
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

INF, NAN = math.inf, math.nan
isnan = math.isnan
m = types.ModuleType("mpmath")  # the real one is loaded in check(), from the file named on the command line
# The largest error allowed. 0.5 is perfect rounding. Where musl's source names its worst error, that; otherwise under 1.
# atan2f rounds three times (y/x, then atan, then the turn to the right quarter), and musl's source names no figure.
LIMITS = {name: 1.0 for name in ("acosf", "asinf", "atanf", "cosf", "log10f", "sin", "sinf", "tanf")}
LIMITS |= {"atan2f": 2.0, "expf": 0.503, "log": 0.52, "logf": 0.819, "pow": 0.54, "powf": 0.821, "ldexp": 0.5, "sqrt": 0.5, "sqrtf": 0.5}
LIMITS |= {"ceilf": 0.0, "floor": 0.0, "floorf": 0.0, "fmod": 0.0, "fmodf": 0.0}


def is_odd(y: float) -> bool:
    return y == math.floor(y) and abs(y) < 2**53 and int(y) & 1 == 1


def special(name: str, a: float, b: float) -> float | None:
    """The defined answer (C standard, annex F) where there is one, or None: then calculate."""
    if name in ("pow", "powf"):
        if b == 0 or a == 1:
            return 1.0
        if isnan(a) or isnan(b):
            return NAN
        if math.isinf(b):
            return 1.0 if a == -1 else INF if (abs(a) > 1) == (b > 0) else 0.0
        if a == 0 or math.isinf(a):
            size = INF if (a == 0) == (b < 0) else 0.0
            return math.copysign(size, a) if is_odd(b) else size
        return NAN if a < 0 and b != math.floor(b) else None
    if isnan(a) or (isnan(b) and name in ("atan2f", "fmod", "fmodf")):
        return NAN
    if name in ("fmod", "fmodf"):
        return NAN if math.isinf(a) or b == 0 else a if math.isinf(b) or a == 0 else None
    if name == "atan2f":
        if a == 0 and (b > 0 or (b == 0 and math.copysign(1, b) > 0)):
            return a
        return math.copysign(0.0, a) if b == INF and not math.isinf(a) else None
    if name == "expf" and math.isinf(a):
        return INF if a > 0 else 0.0
    if name in ("log", "logf", "log10f"):
        return -INF if a == 0 else NAN if a < 0 else INF if a == INF else 0.0 if a == 1 else None
    if name in ("sin", "sinf", "cosf", "tanf") and math.isinf(a):
        return NAN
    if name in ("asinf", "acosf") and abs(a) > 1:
        return NAN
    if name == "acosf" and a == 1:
        return 0.0
    if name in ("sqrt", "sqrtf") and a < 0:
        return NAN
    if name in ("expf", "cosf", "acosf"):
        return None
    if name == "atanf" and math.isinf(a):
        return None
    return a if a == 0 or math.isinf(a) else None  # the others keep a zero or an infinity, sign included


def scaled(sign: int, whole: int, power: int):
    """sign * whole * 2^power as an exact mpmath number."""
    return m.ldexp(m.mpf(sign * whole), power)


def parts(v: float) -> tuple[int, int]:
    whole, power = math.frexp(abs(v))
    return int(whole * 2**53), power - 53


def true(name: str, a: float, b: float):
    if name in ("fmod", "fmodf"):
        (x, ex), (y, ey) = parts(a), parts(b)
        low = min(ex, ey)
        # Powers taken modulo y, so that 1e308 % 1e-300 stays quick.
        y <<= ey - low
        rest = x * pow(2, ex - low, y) % y
        return scaled(-1 if a < 0 else 1, rest, low)
    if name == "ldexp":
        return m.ldexp(m.mpf(a), max(-5000, min(5000, int(b))))
    if name in ("floor", "floorf"):
        return m.mpf(math.floor(a))
    if name == "ceilf":
        return m.mpf(math.ceil(a))
    if name in ("pow", "powf"):
        sign = -1 if a < 0 and is_odd(b) else 1
        size = b * math.log2(abs(a)) if abs(a) > 1e-300 else b * -1000.0
        if abs(size) > 5000:
            return sign * m.ldexp(m.mpf(1), 5000 if size > 0 else -5000)
        return sign * m.exp(m.mpf(b) * m.log(m.mpf(abs(a))))
    if name == "expf" and abs(a) > 1000:
        return m.ldexp(m.mpf(1), 5000 if a > 0 else -5000)
    if name == "atan2f":
        # In quarters of pi where a zero or an infinity decides. The sign is always that of a.
        quarters = (3 if b < 0 else 1) if math.isinf(a) and math.isinf(b) else 4 if a == 0 or math.isinf(b) else 2
        plain = not math.isinf(a) and not math.isinf(b) and a != 0 and b != 0
        size = m.atan2(m.mpf(abs(a)), m.mpf(b)) if plain else quarters * m.pi / 4
        return size if math.copysign(1, a) > 0 else -size
    functions = {"acosf": m.acos, "asinf": m.asin, "atanf": m.atan, "cosf": m.cos, "expf": m.exp, "log": m.log,
                 "log10f": m.log10, "logf": m.log, "sin": m.sin, "sinf": m.sin, "sqrt": m.sqrt, "sqrtf": m.sqrt, "tanf": m.tan}  # fmt: skip
    return functions[name](m.mpf(a))


def error(ours: float, a: float, exact, digits: int, lowest: int, largest: int) -> float:
    """In ULP. INF for a wrong class or sign."""
    if isnan(ours):
        return INF
    # Only exact functions give a true zero here, and it has the sign of a.
    if (math.copysign(1, ours) < 0) != (exact < 0 or (exact == 0 and math.copysign(1, a) < 0)):
        return INF
    exponent = m.frexp(exact)[1] if exact != 0 else lowest
    if math.isinf(ours):  # counts as the next power of two after the largest number
        ours_exact, exponent = m.ldexp(m.mpf(math.copysign(1, ours)), largest), min(exponent, largest)
        if abs(exact) >= abs(ours_exact):
            return 0.0
    else:
        ours_exact = m.mpf(ours)
    return float(m.ldexp(abs(ours_exact - exact), digits - max(exponent, lowest)))


def check(job: tuple[str, str, str, str, int, int]) -> tuple[str, int, int, float, list[str]]:
    wheel, folder, out, name, part, of = job
    global m
    sys.path.insert(0, wheel)
    m = importlib.import_module("mpmath")
    m.mp.prec = 140
    single = name.endswith("f")
    number = "<f4x" if single else "<d"
    digits, lowest, largest = (24, -125, 128) if single else (53, -1021, 1024)
    data = Path(folder, f"{name}.in").read_bytes()
    answers = Path(out, f"{name}.out").read_bytes()
    count = len(data) // 16
    if not count or len(answers) != 8 * count:
        raise SystemExit(f"{name}: not one answer per input")
    worst, special_cases, bad = 0.0, 0, []
    for i in range(part, count, of):
        a = struct.unpack_from(number, data, 16 * i)[0]
        b = struct.unpack_from("<i" if name == "ldexp" else number, data, 16 * i + 8)[0]
        ours = struct.unpack_from(number, answers, 8 * i)[0]
        want = special(name, a, b)
        if want is None:
            e = error(ours, a, true(name, a, b), digits, lowest, largest)
        else:
            special_cases += 1
            same = isnan(ours) if isnan(want) else ours == want and math.copysign(1, ours) == math.copysign(1, want)
            e = 0.0 if same else INF
        worst = max(worst, e)
        if e > LIMITS[name] and len(bad) < 3:
            bad.append(f"  {name}({a!r}, {b!r}) = {ours!r}, off by {e}")
    return name, len(range(part, count, of)), special_cases, worst, bad


def main() -> int:
    wheel, folder, out = sys.argv[1:]
    names = sorted(p.stem for p in Path(folder).glob("*.in"))
    if names != sorted(LIMITS):
        raise SystemExit("not the 22 functions")
    jobs = [(wheel, folder, out, name, part, 4) for name in names for part in range(4)]
    total: dict[str, list] = {name: [0, 0, 0.0, []] for name in names}
    with ProcessPoolExecutor(8) as pool:
        for name, count, special_cases, worst, bad in pool.map(check, jobs):
            t = total[name]
            t[0], t[1], t[2], t[3] = t[0] + count, t[1] + special_cases, max(t[2], worst), t[3] + bad
    good = True
    for name, (count, special_cases, worst, bad) in total.items():
        good &= worst <= LIMITS[name]
        print(f"{name:7} {count:6} inputs, {special_cases:5} of them special; largest error {worst:.4f} ULP, allowed {LIMITS[name]}")
        print(*bad[:3], sep="\n", end="\n" if bad else "")
    print("all inside their limits, no wrong sign, infinity or not-a-number" if good else "FAILED")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
