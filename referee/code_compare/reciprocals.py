"""The recorded answers of today's app for rcpps and rsqrtps. See README.md for the file layout."""

import hashlib
import json
import math
import mmap
import struct
import subprocess
from pathlib import Path

SCHEMA = 1
EXPONENTS = (0, 126, 127, 253, 254, 255)  # recorded whole. The others follow by an exact power of two.
OPERATIONS = ("rcp", "rsqrt")
LIMIT = 1.5 * 2**-12
HERE = Path(__file__).parent


class BadTable(Exception):
    """The table may not be used."""


def number(bits: int) -> float:
    return struct.unpack("<f", struct.pack("<I", bits))[0]


def allowed(op: str, x: int, y: int) -> bool:
    """Is y an answer that Intel's manual allows for x? (SDM volume 2, RCPPS and RSQRTPS)"""
    sign, size, got = x >> 31, x & 0x7FFFFFFF, y & 0x7FFFFFFF
    if size > 0x7F800000:
        return y == x | 0x400000
    if size < 0x800000:  # zero, or a denormal, which counts as zero
        return y == sign << 31 | 0x7F800000
    if op == "rsqrt" and sign:
        return y == 0xFFC00000
    if size == 0x7F800000:
        return y == sign << 31
    if y >> 31 != sign:
        return False
    if op == "rcp" and size >= 0x7E800C01:  # 1.00000000000110000000001b * 2^126: always a tiny result, so zero
        return got == 0
    if op == "rcp" and size > 0x7E7FE800 and got == 0:  # between the two bounds either is allowed
        return True
    if not 0 < got < 0x7F800000:
        return False
    v = abs(number(x))
    true = 1 / v if op == "rcp" else 1 / math.sqrt(v)
    return abs(number(got) - true) <= LIMIT * true


def named(op: str, x: int) -> int | None:
    """The one answer the manual names for x, or None when it only limits the error."""
    for y in (x | 0x400000, x & 0x80000000 | 0x7F800000, 0xFFC00000, x & 0x80000000):
        if allowed(op, x, y) and not (op == "rcp" and x & 0x7FFFFFFF < 0x7E800C01 and x & 0x7F800000):
            return y
    return None


def typical(op: str, x: int) -> int:
    """The correctly rounded answer, or the one the manual names. Only to go on without a recorded table."""
    if (y := named(op, x)) is not None:
        return y
    v = abs(number(x))
    return x & 0x80000000 | struct.unpack("<I", struct.pack("<f", 1 / v if op == "rcp" else 1 / math.sqrt(v)))[0]


def build(scratch: Path) -> Path:
    program = scratch / "reciprocals"
    subprocess.run(["clang", "-O2", "-Wall", "-o", str(program), str(HERE / "reciprocals.c")], check=True)
    return program


def rule(op: str, answers: Path, samples: Path, new_answers: Path, new_samples: Path, scratch: Path, fraction_bits: int = 23) -> dict:
    """Ruling 9: the recorded answer stays where Intel allows it. Where the manual names one answer, that one counts.

    An ordinary answer outside the error limit is never replaced: it makes the table unusable.
    """
    done = subprocess.run([str(build(scratch)), op, str(fraction_bits), str(answers), str(new_answers)], check=False, capture_output=True, text=True)
    if done.returncode:
        raise BadTable(f"{answers}: {done.stderr.strip()}")
    report, pairs = json.loads(done.stdout), bytearray(samples.read_bytes())
    replaced = 0
    for at in range(0, len(pairs), 8):
        x, y = struct.unpack_from("<2I", pairs, at)
        if not allowed(op, x, y):
            if (right := named(op, x)) is None:
                raise BadTable(f"{samples}: {x:08x} gives {y:08x}, outside the limit, and not a case the manual names")
            struct.pack_into("<I", pairs, at + 4, right)
            replaced += 1
    new_samples.write_bytes(pairs)
    return report | {"samples_replaced": replaced}


class Table:
    """Answers by lookup only. Anything that was not recorded is an error, never a guess."""

    def __init__(self, folder: Path, fraction_bits: int = 23) -> None:
        self.bits, self.data = fraction_bits, {}
        path = folder / "manifest.json"
        if not path.is_file():
            raise BadTable(f"no {path}")
        self.manifest = m = json.loads(path.read_text())
        if m.get("schema") != SCHEMA or m.get("fraction_bits") != fraction_bits or m.get("exponents") != list(EXPONENTS):
            raise BadTable(f"{path}: wrong schema, fraction size or exponents")
        if not isinstance(m.get("recorded_from"), dict) or not m["recorded_from"].get("app"):
            raise BadTable(f"{path}: does not say which app was recorded")
        size = 2 * len(EXPONENTS) * 4 << fraction_bits
        for op in OPERATIONS:
            entry = m.get(op)
            if not isinstance(entry, dict) or entry.keys() != {"answers", "answers_sha256", "samples", "samples_sha256"}:
                raise BadTable(f"{path}: {op} is incomplete")
            for kind in ("answers", "samples"):
                if Path(entry[kind]).name != entry[kind]:
                    raise BadTable(f"{path}: {entry[kind]} is outside the table's folder")
                file = folder / entry[kind]
                if not file.is_file():
                    raise BadTable(f"{file} is missing")
                with open(file, "rb") as f:
                    if hashlib.file_digest(f, "sha256").hexdigest() != entry[f"{kind}_sha256"]:
                        raise BadTable(f"{file} is not the file that was recorded")
                    if kind == "answers":
                        if file.stat().st_size != size:
                            raise BadTable(f"{file} has {file.stat().st_size} bytes instead of {size}")
                        self.data[op] = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
        self.folder = folder

    def answer(self, op: str, x: int) -> int:
        exponent, fraction = x >> 23 & 255, x & 0x7FFFFF
        spare = 23 - self.bits
        if fraction & (1 << spare) - 1:
            raise BadTable(f"{op} of {x:08x} was not recorded")
        base = exponent
        if exponent not in EXPONENTS:
            base = 127 if op == "rcp" or exponent & 1 else 126
        row = (x >> 31) * len(EXPONENTS) + EXPONENTS.index(base)
        y = struct.unpack_from("<I", self.data[op], 4 * ((row << self.bits) + (fraction >> spare)))[0]
        if base == exponent or y & 0x7F800000 == 0x7F800000:
            return y
        moved = (y >> 23 & 255) + (base - exponent if op == "rcp" else (base - exponent) // 2)
        if not 0 < moved < 255:
            raise BadTable(f"{op} of {x:08x} cannot follow from a recorded one")
        return y & 0x807FFFFF | moved << 23

    def _follows(self, op: str, x: int, y: int) -> bool:
        try:
            return self.answer(op, x) == y
        except BadTable:
            return False

    def judge(self, scratch: Path) -> dict:
        """Checks every answer against Intel's limits, and the samples against the power-of-two rule."""
        program = build(scratch)
        report: dict = {}
        for op in OPERATIONS:
            file = self.folder / self.manifest[op]["answers"]
            done = subprocess.run([str(program), op, str(self.bits), str(file)], check=False, capture_output=True, text=True)
            if done.returncode not in (0, 1):
                raise BadTable(f"{file}: {done.stderr}")
            report[op] = json.loads(done.stdout)
            pairs = (self.folder / self.manifest[op]["samples"]).read_bytes()
            wrong = [f"{x:08x}" for x, y in struct.iter_unpack("<2I", pairs) if not self._follows(op, x, y)]
            report[op] |= {"samples": len(pairs) // 8, "samples_wrong": len(wrong), "first_wrong_samples": wrong[:5]}
        report["pass"] = all(not report[op]["outside"] and report[op]["samples"] and not report[op]["samples_wrong"] for op in OPERATIONS)
        return report
