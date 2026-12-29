#!/usr/bin/env python3
"""Checks the referee's hook library (hooks/) from the outside. Needs CARGO_TARGET_DIR and halo3.dll.

  test_hooks.py [--dll FILE]

1. hooks/halo3.toml names nine real places in halo3.dll.
2. One program, hooks/swap-test, links with hn-hooks-default and with the referee's library, and nothing else changes.
3. With the referee's library it records the seeds, film and pictures that a model written here expects, twice the
   same, and compare_runs.py --native fails on every planted difference.
4. Bad settings end with exit code 70 and a sentence. Nothing here ends in a crash.
"""

import hashlib
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

import code_compare

code_compare.ensure_tools()

from code_compare.reference import pefile

HERE = Path(__file__).parent
HOOKS = HERE / "hooks"
GAME = Path.home() / "Desktop/Projects/halo-native/build/step0-reference/Library/Halo The Master Chief Collection"
KINDS = ["replace_call"] * 3 + ["replace_function"] * 2 + ["replace_import", "call_function"] + ["call_import"] * 2
NOON, SEED, LAST, SHOTS = 1_798_113_600, 4660, 2000, (300, 900, 1500)


def places(dll: Path) -> None:
    data = tomllib.loads((HOOKS / "halo3.toml").read_text())
    pe = pefile.PE(str(dll))
    assert data["image"] == dll.name and data["sha256"] == hashlib.sha256(dll.read_bytes()).hexdigest()
    base = pe.OPTIONAL_HEADER.ImageBase
    slots = {i.address - base: i.name.decode() for d in pe.DIRECTORY_ENTRY_IMPORT for i in d.imports if i.name}
    starts = {e.struct.BeginAddress for e in pe.DIRECTORY_ENTRY_EXCEPTION}
    assert [h["kind"] for h in data["hook"]] == KINDS
    for h in data["hook"]:
        want, rva = bytes.fromhex(h["bytes"]), h["rva"]
        assert pe.get_data(rva, len(want)) == want, h
        if "target" in h:
            assert want[0] == 0xE8 and rva + 5 + struct.unpack("<i", want[1:])[0] == h["target"] and h["target"] in starts, h
        elif "name" in h:
            assert slots[rva] == h["name"] and len(want) == 8, h
        else:
            assert rva in starts and len(want) >= 8, h
    code = (HOOKS / "src/lib.rs").read_text()
    for name, n in (("AFTER_ELAPSED", 0), ("AFTER_TICK", 1), ("AFTER_FADE", 2)):
        assert f"const {name}: u64 = {data['hook'][n]['rva'] + 5:#x};" in code, name
    assert f"const TAKE_DRAWING: u64 = {data['hook'][6]['rva']:#x};" in code
    print("halo3.toml: nine places, every byte as in halo3.dll")


def cargo(*args: str, crate: str, **env: str) -> None:
    cmd = ["cargo", args[0], "--offline", "--locked", "--release", "--quiet", "--manifest-path", str(HOOKS / crate / "Cargo.toml"), *args[1:]]
    subprocess.run(cmd, check=True, env=os.environ | env)


def built(target: Path) -> tuple[Path, Path]:
    """The same program with either library."""
    cargo("build", crate=".")
    library = target / "release/libreferee_hooks.a"
    names = subprocess.run(["nm", "-gU", library], check=False, capture_output=True, text=True).stdout
    ours = sorted(re.findall(r" T _(hn_\w+)$", names, re.MULTILINE))
    assert ours == sorted([*(f"hn_hook_{n}" for n in range(9)), "hn_thread_block", "hn_referee_frame", "hn_referee_wants_frame"]), ours
    cargo("build", crate="swap-test", CARGO_TARGET_DIR=str(target / "default"))
    swapped = {"CARGO_TARGET_DIR": str(target / "swapped"), "HN_HOOKS_LIB": str(library)}
    cargo("build", "--no-default-features", crate="swap-test", **swapped)
    programs = target / "default/release/swap-test", target / "swapped/release/swap-test"
    for program, wanted in zip(programs, (0, 2)):
        names = subprocess.run(["nm", "-gU", program], check=True, capture_output=True, text=True).stdout
        assert len(re.findall(r" T _hn_(?:hook_[0-8]|thread_block)$", names, re.MULTILINE)) == 10, names
        assert len(re.findall(r" T _hn_referee_", names)) == wanted, names
    print("both libraries link: nine hooks and hn_thread_block each, defined once")
    return programs


def play(program: Path, folder: Path, code: int = 0, says: str = "", **env: str) -> str:
    films = folder / "films"
    films.mkdir(parents=True)
    old = films / "asq_old.film"
    old.write_bytes(b"from an earlier run")
    os.utime(old, (1e9, 1e9))
    given = {"HN_REFEREE_DIR": str(folder), "HN_REFEREE_FILMS": str(films), "HN_REFEREE_SEED": str(SEED), "HN_REFEREE_END_TICK": str(LAST),
             "HN_REFEREE_SHOT_TICKS": ",".join(map(str, SHOTS)), "FAKE_FILMS": str(films)} | env  # fmt: skip
    done = subprocess.run([program], check=False, capture_output=True, text=True, env=given)
    assert done.returncode == code and says in done.stderr, (done.returncode, done.stdout, done.stderr)
    return done.stdout


class Rand:
    def __init__(self, seed: int) -> None:
        self.at = seed

    def __call__(self) -> int:
        self.at = (self.at * 214_013 + 2_531_011) & 0xFFFFFFFF
        return self.at >> 16 & 0x7FFF


def expected() -> list[tuple[int, int]]:
    """The seed of the made-up engine after each tick, with everything held still as reference.rs holds it."""
    seed, rand, out = SEED, Rand(NOON), []
    step = struct.unpack("<I", struct.pack("<f", 1 / 60))[0]
    for t in range(1, LAST + 1):
        ms = 30_000 + (120 + t) * 1000 // 60
        seed = ((seed ^ step ^ ms ^ NOON ^ rand()) * 1_664_525 + 1_013_904_223) & 0xFFFFFFFF
        out.append((t, seed))
    return out


def original(folder: Path) -> Path:
    """The same run as the original's recorder would write it down."""
    (folder / "ref").mkdir(parents=True)
    (folder / "ref/blocks.csv").write_text("slot,address,length\n0x10,0x1,8\n")
    rows = expected()
    (folder / "ref/ticks.bin").write_bytes(b"".join(struct.pack("<6I3Q", t, seed, 5, t, t, 1, t, t, t) for t, seed in rows))
    films = folder / "halo3-1/autosave"
    films.mkdir(parents=True)
    (films / "asq_made.temp").write_bytes(bytes(0xFE14) + b"".join(struct.pack("<3I", 8, *r) for r in rows))
    for n in SHOTS:
        head = struct.pack("<2sI4xI3i2H6I", b"BM", 54 + 4 * 96 * 64, 54, 40, 96, -64, 1, 32, 0, 4 * 96 * 64, 0, 0, 0, 0)
        pixels = b"".join(bytes((x * 2, y * 3, n // 10, 255)) for y in range(64) for x in range(96))
        (folder / f"ref/frame-{n:05}.bmp").write_bytes(head + pixels)
    return folder


def compare(a: Path, b: Path) -> dict:
    cmd = [sys.executable, str(HERE / "compare_runs.py"), "--native", str(a), str(b)]
    done = subprocess.run(cmd, check=False, capture_output=True, text=True)
    result = json.loads(done.stdout)
    assert not done.stderr and result["pass"] is (done.returncode == 0), done
    return result


def recordings(default: Path, swapped: Path, root: Path) -> None:
    text = play(default, root / "default")
    assert not (root / "default/ref").exists() and "ring count 124" in text and "step 0.25" in text, text
    assert re.search(r"originals ran \[2105, 2100, 120, 1, 2100, 2104, 1, 4, 2108\]", text), text

    text = play(swapped, root / "one", says=f"stop 0: referee: recording finished at tick {LAST}")
    rand = Rand(NOON)
    emblem = f"emblem {rand() % 80} {rand() % 48}, " * 4
    assert text.startswith(f"{emblem}random numbers at {NOON}\nfirst seed {SEED}\n"), text
    assert "emblem 52 30" in text, "not the emblem of the original's recordings (runs/fix1/Logs/match.log)"
    assert "particle timer [0.0, 0.0]" in text and "ring count 0, one thread 2" in text, text
    made = root / "one/ref"
    assert list(struct.iter_unpack("<2I", (made / "seeds.bin").read_bytes())) == expected()
    film = (made / "saved.film").read_bytes()
    assert (made / "saved.film.sha256").read_text() == f"{hashlib.sha256(film).hexdigest()}  saved.film\n"

    reference = original(root / "original")
    for n in SHOTS:
        name = f"ref/frame-{n:05}.bmp"
        assert (root / "one" / name).read_bytes() == (reference / name).read_bytes(), name
    play(swapped, root / "two")
    for pair in ((reference, root / "one"), (root / "one", root / "two")):
        result = compare(*pair)
        assert result["pass"] and result["ticks_compared"] == LAST and result["film"]["records_compared"] == LAST, result
    print(f"recorded {LAST} seeds, {LAST} film records and {len(SHOTS)} frames: as the model expects, and twice the same")

    play(swapped, root / "seed", FAKE_SEED_AT="1234")
    result = compare(reference, root / "seed")
    assert result["simulation_seed"]["first"] == 1234 and result["film"]["first_different_record"] == 1233, result
    play(swapped, root / "other", HN_REFEREE_SEED="4661")
    assert compare(reference, root / "other")["simulation_seed"]["first"] == 1
    play(swapped, root / "picture", FAKE_PICTURE_AT="900")
    assert compare(reference, root / "picture")["passed"] == {"seed": True, "film": True, "frames": False}
    print("a changed seed, another start seed and a black frame are caught, with the tick")


def refusals(swapped: Path, root: Path) -> None:
    def stops(words: str, **env: str) -> None:
        folder = root / f"stop{sum(1 for _ in root.iterdir())}"
        play(swapped, folder, 70, words, **env)

    for name in ("DIR", "FILMS", "SEED", "END_TICK", "SHOT_TICKS"):
        stops(f"stop 70: referee: HN_REFEREE_{name} is not set", **{f"HN_REFEREE_{name}": ""})
    stops("must rise and stay below the end tick", HN_REFEREE_SHOT_TICKS="300,2000")
    stops("a game tick was called from 0x5a00000393d8", FAKE_ELSEWHERE="7")
    stops("no picture came for ticks [300, 900, 1500]", FAKE_NO_PICTURES="1")
    stops("No such file or directory", HN_REFEREE_FILMS="/nowhere")
    stops("0 films were written", HN_REFEREE_FILMS=str(HERE))
    stops("File exists", HN_REFEREE_DIR=str(root / "one"))
    print("11 bad settings and calls: each ends with exit code 70 and names what is wrong")


def main() -> None:
    dll = Path(sys.argv[2]) if sys.argv[1:2] == ["--dll"] else GAME / "halo3/halo3.dll"
    places(dll)
    programs = built(Path(os.environ["CARGO_TARGET_DIR"]))
    with tempfile.TemporaryDirectory() as d:
        root = Path(d).resolve()
        recordings(*programs, root)
        refusals(programs[1], root)
    print("hook checks passed")


if __name__ == "__main__":
    main()
