#!/usr/bin/env python3
"""Compare two recorded runs tick by tick.

  compare_runs.py RUN_A RUN_B [--json OUT]
  compare_runs.py --native ORIGINAL NATIVE [--json OUT]

Reads each run's ref/ticks.bin (one record per game tick: tick number, the
simulation seed the engine itself checks, the effects seed, and one hash for
every block of game state), ref/blocks.csv, films and saved frames.
Exit code 0 only if both runs recorded exactly the same ticks, and the simulation
seed, every film record and every block that limits.json does not name as
presentation agree at every one of them. A damaged recording also fails.

--native is for a run of the converted game (recorded by hooks/, which keeps no
blocks) against the original. It compares three things, and all must agree: the
simulation seed at exactly the same ticks, every record of the saved film, and
the saved frames within the limit that limits.json took from pairs of original
runs. It also takes two native runs.
"""

import csv
import hashlib
import json
import struct
import sys
from pathlib import Path

HERE = Path(__file__).parent
BLOCK = 16  # pixels
Tick = tuple[int, int, int, int, int, tuple[int, ...]]


class Damaged(Exception):
    """A recording that cannot be trusted, so nothing in it may count as a match."""


def folder(run: str) -> Path:
    p = Path(run)
    return p / "Game/drive_c/Couch" if (p / "Game").is_dir() else p


def load(run: Path) -> tuple[list[str], dict[int, Tick], list[tuple[str, int]]]:
    with open(run / "ref/blocks.csv") as f:
        blocks = [(r["slot"], int(r["length"])) for r in csv.DictReader(f) if r["length"]]
    path = run / "ref/ticks.bin"
    data, at, ticks = path.read_bytes(), 0, {}
    while at < len(data):
        if at + 24 > len(data):
            raise Damaged(f"{path}: {len(data) - at} stray bytes after {len(ticks)} ticks")
        now, seed, local, loop, frame, n = struct.unpack_from("<6I", data, at)
        if n != len(blocks):
            raise Damaged(f"{path}: tick {now} has {n} blocks, blocks.csv has {len(blocks)}")
        at += 24
        if at + 24 * n > len(data):
            raise Damaged(f"{path}: cut off inside tick {now}")
        if now in ticks:
            raise Damaged(f"{path}: tick {now} is recorded twice")
        ticks[now] = (now, seed, local, loop, frame, struct.unpack_from(f"<{3 * n}Q", data, at))
        at += 24 * n
    return [b[0] for b in blocks], ticks, blocks


def block_differs(x: Tick, i: int, y: Tick, j: int) -> bool:
    """Each block has three hashes (see hash() in host/src/reference.rs): every byte as it
    is, and two that allow for macOS placing memory elsewhere. One match proves it equal."""
    return all(p != q for p, q in zip(x[5][3 * i : 3 * i + 3], y[5][3 * j : 3 * j + 3]))


def first_difference(a: dict[int, Tick], b: dict[int, Tick], common: list[int], pick) -> dict:
    bad = [t for t in common if pick(a[t]) != pick(b[t])]
    return {"first": bad[0] if bad else None, "ticks_different": len(bad)}


def film(run: Path) -> tuple[Path, bytes, list[bytes]] | None:
    """The saved film as (file, header, one record per tick). An unfinished film ends in .temp."""
    copy = run / "ref/saved.film"
    if copy.exists():
        note = copy.with_name("saved.film.sha256")
        told = note.read_text().split()[:1] if note.exists() else []
        if told != [hashlib.sha256(copy.read_bytes()).hexdigest()]:
            raise Damaged(f"{copy} is not the film whose SHA-256 was recorded")
        return records_of(copy)
    found = sorted(run.glob("halo3-*/autosave/asq_*.film")) or sorted(
        run.glob("halo3-*/autosave/asq_*.temp")
    )
    return records_of(found[-1]) if found else None


def records_of(file: Path) -> tuple[Path, bytes, list[bytes]]:
    data, at, records = file.read_bytes(), 0xFE14, []
    while at + 4 <= len(data):
        word = struct.unpack_from("<I", data, at)[0]
        size = word & 0x3FFFFFFF
        if word >> 30 or size == 0 or at + 4 + size > len(data):
            break
        records.append(data[at + 4 : at + 4 + size])
        at += 4 + size
    return file, data[:0xFE14], records


def compare_films(one: Path, two: Path) -> dict:
    a, b = film(one), film(two)
    if a is None or b is None:
        return {"found": [a is not None, b is not None]}
    pairs = list(zip(a[2], b[2]))
    bad = [i for i, (x, y) in enumerate(pairs) if x != y]
    return {
        "files": [a[0].name, b[0].name],
        "records": [len(a[2]), len(b[2])],
        "records_compared": len(pairs),
        "records_different": len(bad),
        "first_different_record": bad[0] if bad else None,
        "header_bytes_different": sum(x != y for x, y in zip(a[1], b[1])),
        "records_sha256": [hashlib.sha256(b"".join(f[2])).hexdigest() for f in (a, b)],
    }


def compare(one: Path, two: Path) -> dict:
    limits = json.loads((HERE / "limits.json").read_text())["repeat"]
    names, a, blocks = load(one)
    names_b, b, blocks_b = load(two)
    common = sorted(a.keys() & b.keys())
    result: dict = {
        "runs": [str(one), str(two)],
        "ticks": [len(a), len(b)],
        "ticks_compared": len(common),
        "ticks_in_one_run_only": [len(a.keys() - b.keys()), len(b.keys() - a.keys())],
        "same_block_layout": blocks == blocks_b,
        "simulation_seed": first_difference(a, b, common, lambda r: r[1]),
        "effects_seed": first_difference(a, b, common, lambda r: r[2]),
    }
    shared = [n for n in names if n in names_b]
    differing = {}
    for n in shared:
        i, j = names.index(n), names_b.index(n)
        bad = [t for t in common if block_differs(a[t], i, b[t], j)]
        if bad:
            differing[n] = {
                "first": bad[0],
                "ticks_different": len(bad),
                "bytes": blocks[i][1],
            }
    result["blocks_compared"] = len(shared)
    result["blocks_identical_at_every_tick"] = len(shared) - len(differing)
    result["blocks_differing"] = differing
    frames = {}
    for p in sorted((one / "ref").glob("frame-*.bmp")):
        q = two / "ref" / p.name
        if q.exists():
            x, y = p.read_bytes()[54:], q.read_bytes()[54:]
            gaps = [abs(m - n) for m, n in zip(x, y)] if x != y else [0]
            frames[p.name] = {
                "identical": x == y,
                "bytes_different_percent": round(100 * sum(g > 0 for g in gaps) / len(x), 3),
                "largest_step": max(gaps),
            }
    result["frames"] = frames
    films = result["film"] = compare_films(one, two)
    ignore = set(limits["presentation_blocks"])
    required = [n for n in differing if n not in ignore]
    result["required_blocks_differing"] = required
    result["required_blocks"] = len([n for n in shared if n not in ignore])
    result["presentation_blocks_differing"] = [n for n in differing if n in ignore]
    # What Halo itself checks to notice that two machines disagree: each tick's packet
    # carries the game time and the random seed, and the film stores every packet.
    result["halos_own_check"] = bool(
        len(common) >= limits["minimum_ticks"]
        and a.keys() == b.keys()
        and result["simulation_seed"]["first"] is None
        and films.get("records_compared", 0) >= limits["minimum_ticks"]
        and films["records_different"] == 0
        and films["records"][0] == films["records"][1]
    )
    result["pass"] = (
        result["halos_own_check"]
        and result["same_block_layout"]
        and result["required_blocks"] > 0
        and not required
    )
    return result


def seeds(run: Path) -> tuple[str, dict[int, int]]:
    """The simulation seed after every tick, from a native recording or an original one."""
    path = run / "ref/seeds.bin"
    if not path.exists():
        return "original", {t: r[1] for t, r in load(run)[1].items()}
    data, out = path.read_bytes(), {}
    if len(data) % 8:
        raise Damaged(f"{path}: cut off after {len(data) // 8} ticks")
    for tick, seed in struct.iter_unpack("<2I", data):
        if tick in out:
            raise Damaged(f"{path}: tick {tick} is recorded twice")
        out[tick] = seed
    return "native", out


def picture(path: Path) -> tuple[tuple[int, int], list[float]]:
    """Its size, and the mean blue, green and red of every 16 x 16 pixels."""
    data = path.read_bytes()
    if len(data) < 54 or data[:2] != b"BM":
        raise Damaged(f"{path} is not a saved frame")
    wide, down = struct.unpack_from("<2i", data, 18)
    high, row = -down, wide * 4
    if wide < BLOCK or high < BLOCK or len(data) != 54 + row * high:
        raise Damaged(f"{path}: {len(data)} bytes do not fit {wide} x {high}")
    blocks = []
    for y in range(0, high - BLOCK + 1, BLOCK):
        lines = [data[54 + row * (y + n) : 54 + row * (y + n + 1)] for n in range(BLOCK)]
        for x in range(0, row - 4 * BLOCK + 1, 4 * BLOCK):
            for c in range(3):
                total = sum(sum(line[x + c : x + 4 * BLOCK : 4]) for line in lines)
                blocks.append(total / BLOCK**2)
    return (wide, high), blocks


def compare_frames(one: Path, two: Path, limits: dict) -> dict:
    a, b = ({p.name: p for p in (run / "ref").glob("frame-*.bmp")} for run in (one, two))
    out = {}
    for name in sorted(a.keys() | b.keys()):
        if name not in a or name not in b:
            out[name] = {"within_limit": False, "why": "saved in one run only"}
            continue
        (size, x), (size_b, y) = picture(a[name]), picture(b[name])
        if size != size_b:
            out[name] = {"within_limit": False, "why": f"sizes {size} and {size_b}"}
            continue
        gaps = sorted(abs(p - q) for p, q in zip(x, y))
        mean, high = sum(gaps) / len(gaps), gaps[int(0.99 * (len(gaps) - 1))]
        out[name] = {
            "within_limit": mean <= limits["frame_mean"] and high <= limits["frame_99_percent"],
            "mean": round(mean, 3),
            "99_percent": round(high, 3),
        }
    return out


def compare_native(one: Path, two: Path) -> dict:
    limits = json.loads((HERE / "limits.json").read_text())["native"]
    (kind, a), (kind_b, b) = seeds(one), seeds(two)
    common = sorted(a.keys() & b.keys())
    bad = [t for t in common if a[t] != b[t]]
    films, frames = compare_films(one, two), compare_frames(one, two, limits)
    passed = {
        "seed": len(common) >= limits["minimum_ticks"] and a.keys() == b.keys() and not bad,
        "film": films.get("records_compared", 0) >= limits["minimum_ticks"]
        and films["records_different"] == 0
        and films["records"][0] == films["records"][1],
        "frames": len(frames) >= limits["minimum_frames"]
        and all(f["within_limit"] for f in frames.values()),
    }
    return {
        "runs": [str(one), str(two)],
        "kinds": [kind, kind_b],
        "ticks": [len(a), len(b)],
        "ticks_compared": len(common),
        "ticks_in_one_run_only": [len(a.keys() - b.keys()), len(b.keys() - a.keys())],
        "simulation_seed": {"first": bad[0] if bad else None, "ticks_different": len(bad)},
        "film": films,
        "frames": frames,
        "passed": passed,
        "pass": all(passed.values()),
    }


def main() -> int:
    args = sys.argv[1:]
    native = "--native" in args
    if native:
        args.remove("--native")
    one, two = folder(args[0]), folder(args[1])
    try:
        result = (compare_native if native else compare)(one, two)
    except (Damaged, FileNotFoundError) as e:
        result = {"runs": [str(one), str(two)], "error": str(e), "pass": False}
    text = json.dumps(result, indent=1)
    print(text)
    if "--json" in sys.argv:
        Path(sys.argv[sys.argv.index("--json") + 1]).write_text(text)
    return 0 if result["pass"] else 1


if __name__ == "__main__":
    sys.exit(main())
