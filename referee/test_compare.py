#!/usr/bin/env python3
"""Checks that compare_runs.py passes equal runs and fails changed or damaged ones."""

import hashlib
import json
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).parent


def make(
    folder: Path,
    ticks: int = 2000,
    seed_at: int = -1,
    block_at: int = -1,
    film_at: int = -1,
    views: int = 3,
    slot: str = "0x20",
    first: int = 1,
    blocks: bool = True,
) -> str:
    ref = folder / "ref"
    ref.mkdir(parents=True)
    rows = f"0x10,0x1,8\n{slot},0x9,8\n" if blocks else ""
    (ref / "blocks.csv").write_text(f"slot,address,length\n{rows}")
    with open(ref / "ticks.bin", "wb") as f:
        for t in range(first, first + ticks):
            seed = t * 3 + (t >= seed_at > 0)
            f.write(struct.pack("<6I", t, seed, 5, t, t, 2 if blocks else 0))
            if not blocks:
                continue
            two = [t * 7 + n + (t == block_at and n < views) for n in range(3)]
            f.write(struct.pack("<6Q", t, t, t, *two))
    films = folder / "halo3-2/autosave"
    films.mkdir(parents=True)
    with open(films / "asq_test.film", "wb") as f:
        f.write(bytes(0xFE14))
        for t in range(ticks):
            f.write(struct.pack("<III", 8, t, t + (t == film_at)))
    return str(folder)


def frames(run: str, change=lambda x, y, c: c, names: tuple[int, ...] = (300, 900, 1500)) -> str:
    """Three small pictures. change() gets the place and the (blue, green, red) of each pixel."""
    for n in names:
        wide, high = 96, 64
        head = struct.pack("<2sI4xI3i2H6I", b"BM", 54 + 4 * wide * high, 54, 40, wide, -high, 1, 32, *[0] * 6)
        pixels = [change(x, y, (x * 2, y * 3, n // 10)) for y in range(high) for x in range(wide)]
        data = b"".join(bytes((*(min(255, int(v)) for v in c), 255)) for c in pixels)
        (Path(run) / f"ref/frame-{n:05}.bmp").write_bytes(head + data)
    return run


def native(folder: Path, ticks: int = 2000, seed_at: int = -1, film_at: int = -1, first: int = 1) -> str:
    """The same run as make() describes, as the hook library records it."""
    ref = folder / "ref"
    ref.mkdir(parents=True)
    every = range(first, first + ticks)
    (ref / "seeds.bin").write_bytes(b"".join(struct.pack("<2I", t, t * 3 + (t == seed_at)) for t in every))
    film = bytes(0xFE14) + b"".join(struct.pack("<III", 8, t, t + (t == film_at)) for t in range(ticks))
    (ref / "saved.film").write_bytes(film)
    (ref / "saved.film.sha256").write_text(f"{hashlib.sha256(film).hexdigest()}  saved.film\n")
    return str(folder)


def compare(a: str, b: str, *options: str) -> tuple[int, dict]:
    cmd = [sys.executable, str(HERE / "compare_runs.py"), *options, a, b]
    done = subprocess.run(cmd, check=False, capture_output=True, text=True)
    assert not done.stderr, done.stderr
    return done.returncode, json.loads(done.stdout)


def verdict(a: str, b: str) -> int:
    code, result = compare(a, b)
    assert result["pass"] is (code == 0)
    return code


def damaged(name: str, change) -> str:
    """An otherwise equal run whose ticks.bin went through change()."""
    run = make(root / name)
    path = Path(run) / "ref/ticks.bin"
    path.write_bytes(change(path.read_bytes()))
    return run


def fails_with(a: str, b: str, words: str) -> None:
    """The damaged run must fail in either place, and against itself."""
    for pair in ((a, b), (b, a), (b, b)):
        code, result = compare(*pair)
        assert code == 1 and result["pass"] is False and words in result["error"], result


with tempfile.TemporaryDirectory() as d:
    root = Path(d)
    base = make(root / "base")
    assert verdict(base, make(root / "same")) == 0
    assert verdict(base, make(root / "seed", seed_at=1500)) == 1
    assert verdict(base, make(root / "block", block_at=1999)) == 1
    assert verdict(base, make(root / "moved", block_at=1999, views=2)) == 0
    shown = make(root / "shown", slot="0x60")
    assert verdict(shown, make(root / "effect", slot="0x60", block_at=1999)) == 0
    assert verdict(shown, make(root / "player", block_at=1999)) == 1
    assert verdict(base, make(root / "short", ticks=1999)) == 1
    assert verdict(base, make(root / "film", film_at=1200)) == 1
    tiny = make(root / "tiny", ticks=100)
    assert verdict(tiny, tiny) == 1

    # As many ticks in both runs, but not the same ones.
    code, late = compare(base, make(root / "late", first=2))
    assert code == 1 and late["ticks_in_one_run_only"] == [1, 1] and not late["pass"]
    size = 24 + 48  # one tick with two blocks
    renumbered = damaged(
        "renumbered", lambda d: d[: 999 * size] + struct.pack("<I", 2001) + d[999 * size + 4 :]
    )
    assert verdict(base, renumbered) == 1 and verdict(renumbered, base) == 1

    # No blocks at all, or only blocks that are not required.
    bare = make(root / "bare", blocks=False)
    code, empty = compare(bare, make(root / "bare2", blocks=False))
    assert code == 1 and empty["blocks_compared"] == 0 and not empty["pass"]
    only_shown = [make(root / n) for n in ("shown_a", "shown_b")]
    for run in only_shown:
        (Path(run) / "ref/blocks.csv").write_text(
            "slot,address,length\n0x60,0x1,8\n0x100,0x9,8\n"
        )
    code, optional = compare(*only_shown)
    assert code == 1 and optional["blocks_compared"] == 2 and optional["required_blocks"] == 0

    # The same tick twice: a changed copy that a good one follows, or a plain repeat.
    changed = struct.pack("<I", 1000) + bytes(20 - 4) + struct.pack("<I", 2) + bytes(48)
    fails_with(
        base,
        damaged("twice", lambda d: d[: 999 * size] + changed + d[999 * size :]),
        "tick 1000 is recorded twice",
    )
    fails_with(base, damaged("repeat", lambda d: d + d[-size:]), "tick 2000 is recorded twice")

    # Cut off in a tick's data or its heading, or followed by other bytes.
    fails_with(base, damaged("cut", lambda d: d[:-1]), "cut off inside tick 2000")
    fails_with(base, damaged("heading", lambda d: d + d[:23]), "23 stray bytes")
    fails_with(base, damaged("stray", lambda d: d + b"x"), "1 stray bytes")
    fails_with(
        base,
        damaged("count", lambda d: d[:20] + struct.pack("<I", 1) + d[24:]),
        "tick 1 has 1 blocks, blocks.csv has 2",
    )

    # A native run against the original: seed, film and frames, each on its own.
    def native_fails(run: str, what: str) -> dict:
        for pair in ((original, run), (run, original)):
            code, result = compare(*pair, "--native")
            assert code == 1 and not result["pass"], (what, result)
        if what != "error":
            assert [k for k, ok in result["passed"].items() if not ok] == what.split(), (what, result)
        return result

    original = frames(make(root / "original"))
    good = frames(native(root / "native"))
    for pair in ((original, good), (good, good), (original, original)):
        code, result = compare(*pair, "--native")
        assert code == 0 and result["pass"] and result["ticks_compared"] == 2000, result
    assert result["kinds"] == ["original", "original"]
    near = frames(native(root / "near"), lambda x, y, c: tuple(v + (x + y) % 5 for v in c))
    assert compare(original, near, "--native")[0] == 0

    wrong = native_fails(frames(native(root / "n-seed", seed_at=1234)), "seed")
    assert wrong["simulation_seed"] == {"first": 1234, "ticks_different": 1}
    wrong = native_fails(frames(native(root / "n-film", film_at=700)), "film")
    assert wrong["film"]["first_different_record"] == 700
    native_fails(frames(native(root / "n-late", first=2)), "seed")
    native_fails(frames(native(root / "n-short", ticks=1999)), "seed film")
    native_fails(native(root / "n-blind"), "frames")
    native_fails(frames(native(root / "n-two"), names=(300, 900)), "frames")
    for n, change in enumerate(
        (
            lambda x, y, c: (0, 0, 0),
            lambda x, y, c: c[::-1],
            lambda x, y, c: tuple(v * 0.9 for v in c),
            lambda x, y, c: (255, 255, 255) if x < 16 and y < 16 else c,  # one block of 24
        )
    ):
        native_fails(frames(native(root / f"n-picture{n}"), change), "frames")

    def broken(name: str, file: str, change) -> None:
        run = frames(native(root / name))
        path = Path(run) / "ref" / file
        data = change(path.read_bytes())
        path.unlink()
        if data:
            path.write_bytes(data)
        native_fails(run, "error")

    broken("b-cut", "seeds.bin", lambda d: d[:-3])
    broken("b-twice", "seeds.bin", lambda d: d + d[-8:])
    broken("b-missing", "seeds.bin", lambda d: b"")
    broken("b-film", "saved.film", lambda d: d[:-1] + b"x")
    broken("b-sum", "saved.film.sha256", lambda d: b"")
    broken("b-frame", "frame-00900.bmp", lambda d: d[:-4])
    unfilmed = frames(native(root / "n-unfilmed"))
    (Path(unfilmed) / "ref/saved.film").unlink()
    native_fails(unfilmed, "film")
print("comparison checks passed")
