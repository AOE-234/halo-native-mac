"""The guards of checks/changed.py, which picks the matches of the release check. Run by checks/guards.py."""

import hashlib
import importlib.util
import random
import struct
from types import ModuleType

from .common import HERE, Temporary


def changed() -> ModuleType:
    spec = importlib.util.spec_from_file_location("changed", HERE / "checks/changed.py")
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


KINDS = {
    "halo1": ("campaign", "versus"),
    "halo2": ("campaign", "versus"),
    "halo3": ("campaign", "forge", "versus"),
    "halo3odst": ("campaign", "firefight"),
    "haloreach": ("campaign", "firefight", "forge", "versus"),
    "halo4": ("campaign", "forge", "spartan-ops", "versus"),
    "groundhog": ("forge", "versus"),
}
MAPS = [f"{game}-{kind}-{place}" for game, kinds in KINDS.items() for kind in kinds for place in range(10, 16)]
KNOWN = ["halo4-campaign-104-2p", "haloreach-firefight-211-1p-1"]


def package(name: str, library: bytes, sample_mask: int = 1) -> bytes:
    """One compute pipeline and one with two shaders, as crates/hn-shaders/src/package.rs writes them."""

    def text(value: bytes) -> bytes:
        return struct.pack("<I", len(value)) + value

    def shader(code: bytes) -> bytes:
        return text(name.encode()) + b"i" * 16 + bytes(32) + struct.pack("<I", 1) + bytes(16) + text(code)

    compute = struct.pack("<I", 1) + text(name.encode()) + b"\0" + b"c" * 16 + b"\0" + struct.pack("<I", 0)
    draw = struct.pack("<I", 2) + 2 * text(name.encode()) + b"\1" + b"v" * 16 + b"\1" + b"p" * 16
    draw += struct.pack("<I", 1) + text(b"POSITION") + bytes(21) + struct.pack("<I", 2) + bytes(8)
    draw += struct.pack("<4I", 4, 0, 1, sample_mask) + b"\0\0" + struct.pack("<I", 1) + bytes(29) + b"\0"
    draw += b"\1" + struct.pack("<I", 0) + b"\1" + struct.pack("<I", 1) + struct.pack("<I", 1) + bytes(33) + bytes(9)
    body = struct.pack("<I", 2) + shader(b"library") + shader(library) + struct.pack("<I", 2) + compute + draw
    return b"HNSHADE1" + hashlib.sha256(body).digest() + body


class Changed(Temporary):
    look = changed()

    def games(self, *files: str, gone: str = "", more: str = "", engine: str = "", known: bool = True) -> dict[str, tuple[bool, bool]]:
        """Each game that is played, and whether it is on every map; and what the plan has to have for each."""
        same = {game: {"pieces": "", "engine": "e"} for game in KINDS}
        now = same | ({engine: {"pieces": "", "engine": "other"}} if engine else {})
        counts = {game: (3 * (game == gone), 2 * (game == more)) for game in KINDS}
        found = self.look.changes(same, now, counts, list(files) if known else None)
        plan = self.look.pick(found, MAPS, KNOWN, ["groundhog-forge-12"], random.Random(1))
        played = {game: (change.every_map, change.engine) for game, change in found.items() if change.why}
        first = {self.look.kind_of(name) for kind, name in plan.matches if kind != "more"}
        for game, (every_map, other_engine) in played.items():
            here = set(first)
            if self.look.THRICE[game][0] in plan.games:
                here |= {(game, self.look.THRICE[game][1])} | ({("halo3", "versus"), ("halo3", "forge")} if game == "halo3" else set())
            self.assertEqual(self.look.THRICE[game][0] in plan.games, bool(files) or other_engine or not known, "three starts")
            self.assertLessEqual({(game, kind) for kind in KINDS[game]}, here, "a kind of a changed game")
            if every_map:
                there = {name for kind, name in plan.matches if kind != "more"}
                self.assertLessEqual({name for name in MAPS if name.startswith(f"{game}-")}, there, "a map of a changed game")
            if other_engine and game != "groundhog":
                self.assertIn(game, plan.saves)
        if played:
            self.assertGreaterEqual(len(plan.saves), 2)
        self.assertIn(("owed", "groundhog-forge-12"), plan.matches, "a map that the last round did not reach")
        text = self.look.said(found, plan, "x")
        for game in set(KINDS) - set(played):
            self.assertIn(game, next(line for line in text.splitlines() if "nothing in them changed" in line))
        return played

    def test_a_changed_game_is_never_left_out(self) -> None:
        self.assertEqual(self.games(), {})
        self.assertEqual(self.games("checks/a.py", "docs/a.md", "offline/hn-build/src/lib.rs", "crates/hn-h1/tests/a.rs"), {})
        for game in KINDS:
            self.assertEqual(self.games(more=game), {game: (False, False)})
            self.assertEqual(self.games(gone=game), {game: (True, False)})
            self.assertEqual(self.games(engine=game), {game: (True, True)})
            self.assertIn(game, self.games(f"crates/{self.look.CRATES[game]}/src/lib.rs"))

    def test_code_that_games_share_is_a_change_of_each_of_them(self) -> None:
        for path in ("crates/hn-metal/src/lib.rs", "crates/hn-new/src/lib.rs", "Cargo.lock", ".cargo/config.toml", "something"):
            self.assertEqual(set(self.games(path)), set(KINDS), path)
        self.assertEqual(set(self.games("crates/hn-h3/src/lib.rs")), {"halo3", "halo3odst", "haloreach"}, "the two use Halo 3's")
        self.assertEqual({every for every, _ in self.games(known=False).values()}, {True}, "nobody knows the last version")

    def test_a_changed_game_without_maps_stops_the_round(self) -> None:
        found = {game: self.look.Change(["other"] if game == "halo1" else []) for game in KINDS}
        with self.assertRaises(SystemExit):
            self.look.pick(found, [name for name in MAPS if not name.startswith("halo1-")], [], [], random.Random(1))

    def test_a_piece_is_its_drawing_and_its_shaders_but_not_its_name(self) -> None:
        def of(name: str, library: bytes, sample_mask: int = 1) -> set[bytes]:
            (self.dir / "a.package").write_bytes(package(name, library, sample_mask))
            return self.look.pieces(self.dir / "a.package")

        was = of("shadow-1", b"one")
        self.assertEqual(len(was), 2)
        self.assertEqual(of("shadow-2", b"one"), was)
        self.assertEqual(len(of("shadow-1", b"two") & was), 1, "another shader")
        self.assertEqual(len(of("shadow-1", b"one", 3) & was), 1, "another way to draw")
        self.assertEqual(self.look.compared(b"".join(sorted(was)), self.look.digest(self.dir)), (1, 1))
        self.assertEqual(self.look.compared(None, self.look.digest(self.dir)), (2, 0), "without the old list all count as gone")
        for broken in (package("a", b"one") + b"x", b"HNSHADE2" + bytes(40)):
            (self.dir / "a.package").write_bytes(broken)
            with self.assertRaises(ValueError):
                self.look.pieces(self.dir / "a.package")

    def test_what_the_time_did_not_reach_is_owed(self) -> None:
        plan = "known a\nmust b\nowed c\nowed d\nmore e\n"
        self.assertEqual(self.look.owed(plan, "a\nb\nc\n"), ["d"])
