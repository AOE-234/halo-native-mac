"""The guards of checks/random-play.py. Run by checks/guards.py."""

import importlib.util
import json
import random
import re
import subprocess
import unittest.mock
from pathlib import Path
from types import ModuleType

from .common import HERE, Temporary


def random_play() -> ModuleType:
    spec = importlib.util.spec_from_file_location("random_play", HERE / "checks/random-play.py")
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class RandomPlay(Temporary):
    play = random_play()

    def test_matches_that_once_failed_can_be_read(self) -> None:
        files = sorted(self.play.KNOWN.glob("*.csv"))
        self.assertGreaterEqual(len(files), 6, "none of these is ever taken out")
        for file in files:
            said = self.play.words_of(file.read_text())
            self.assertIn("--end-tick", said, file.name)
            self.assertTrue(any(line[0].isdigit() for line in file.read_text().splitlines()), file.name)

    def test_a_recorded_match_names_no_shader(self) -> None:  # They are the game's own, and stay out of git.
        text = self.play.known(f"final, stop 71: vs: {'a9' * 16}, hs: None", ["--mute"], "")
        self.assertEqual(text.splitlines()[0], "# final, stop 71: vs: ..., hs: None")
        for file in self.play.KNOWN.glob("*.csv"):
            self.assertNotRegex(file.read_text(), r"\b[0-9a-f]{32}\b", file.name)

    def test_nothing_played_is_no_pass(self) -> None:
        app = self.dir / "Halo Native.app"
        (app / "Contents/MacOS").mkdir(parents=True)
        self.file("Halo Native.app/Contents/MacOS/Halo Native", "")
        (self.dir / "none").mkdir()
        for words in (["--known"], ["--known", "--only", "halo3"]):
            with (
                unittest.mock.patch.object(self.play, "KNOWN", self.dir / "none"),
                unittest.mock.patch.object(self.play, "build_folder", lambda: self.dir),
                unittest.mock.patch.object(self.play.sys, "argv", ["random-play.py", str(app), *words]),
            ):
                self.assertEqual(self.play.main(), 1, words)

    def test_the_time_ends_only_what_may_be_left_out(self) -> None:
        app, played = self.dir / "Halo Native.app", []
        (app / "Contents/MacOS").mkdir(parents=True)
        self.file("Halo Native.app/Contents/MacOS/Halo Native", "")
        place = {"halo1": ("campaign", "5"), "halo3": ("forge", "88"), "halo4": ("versus", "118")}
        offered = []
        for game, (kind, number) in place.items():
            offer = self.offer("slayer" if kind == "versus" else kind, [""], [1, 2])
            offered.append(offer | {"game": game, "map": number, "modeNumber": 1 if kind == "campaign" else 3})
        old = min(self.play.KNOWN.glob("*.csv")).stem
        plan = self.file("plan", f"known {old}\nmust halo1-campaign-5\nowed halo3-forge-88\nmore halo4-versus-118\n")

        def play(_app: Path, _copy: Path, run: Path, said: list[str], *_: object) -> tuple[bool, str, bool]:
            played.append(run.name)
            if "halo1-campaign" in run.name:
                self.assertEqual(said[said.index("--shots") + 1], "1080,1380")
                self.assertIn("900,0,32,0,0,0,0,0,0\n", (run / "input.csv").read_text())
            return run.name not in fault, "stop 0", False

        def main(*words: object) -> int:
            played.clear()
            patch, argv = unittest.mock.patch.object, ["random-play.py", app, "--plan", plan, "--done", self.dir / "done", "--workers", 1, "--seed", 1, *words]
            with (
                patch(self.play, "build_folder", lambda: self.dir),
                patch(self.play, "offers", lambda _: offered),
                patch(self.play, "play", play),
                patch(self.play, "clean", lambda _: None),
                patch(self.play, "reports", set),
                patch(self.play.time, "sleep", lambda _: None),
                patch(self.play.subprocess, "check_output", lambda *_, **__: "/copy.app"),
                patch(self.play.sys, "argv", list(map(str, argv))),
            ):
                return self.play.main()

        fault = [f"000-halo1-campaign-5-quality{q}-{p}p" for q in (0, 1, 2) for p in (1, 2)]
        self.assertEqual(main("--until", 1), 1, "a fault")
        fault = []
        self.assertEqual(main("--until", 1), 0)
        self.assertEqual(len(played), 1, "what has passed is not played again, and what may be left out does not begin")
        self.assertIn("halo1-campaign-5", played[0])
        self.assertEqual(main(), 0)
        self.assertEqual(len(played), 2, "with time the rest is played")
        self.assertEqual(sorted((self.dir / "done").read_text().split()), sorted([old, "halo1-campaign-5", "halo3-forge-88", "halo4-versus-118"]))
        plan.write_text("must halo1-campaign-99\n")
        with self.assertRaises(SystemExit):
            main()

    def test_every_quality_is_played_and_repeated(self) -> None:  # Halo 2, mission 31: only the highest one stopped
        catalog = (HERE / "crates/hn-menu/src/catalog.rs").read_text()
        names = re.search(r"QUALITY_NAMES: \[&'static str; (\d+)\]", catalog)
        assert names, "the lobby's qualities"
        self.assertEqual(self.play.QUALITIES, tuple(range(int(names[1]))), "all that the lobby offers")
        app, played = self.dir / "Halo Native.app", {}
        (app / "Contents/MacOS").mkdir(parents=True)
        self.file("Halo Native.app/Contents/MacOS/Halo Native", "")

        def play(_app: Path, _copy: Path, run: Path, said: list[str], *_: object) -> tuple[bool, str, bool]:
            played[run.name] = said
            return False, "stop 71", True

        def main(seed: int) -> dict[str, list[str]]:
            played.clear()
            patch, argv = unittest.mock.patch.object, ["random-play.py", app, "--only", "halo3", "--matches", 12, "--workers", 1, "--seed", seed]
            with (
                patch(self.play, "build_folder", lambda: self.dir),
                patch(self.play, "HERE", self.dir),
                patch(self.play, "KNOWN", self.dir / "known"),
                patch(self.play, "offers", lambda _: [self.offer("slayer", [""], [2])]),
                patch(self.play, "play", play),
                patch(self.play, "clean", lambda _: None),
                patch(self.play, "reports", set),
                patch(self.play.time, "sleep", lambda _: None),
                patch(self.play.subprocess, "check_output", lambda *_, **__: "/copy.app"),
                patch(self.play.sys, "argv", list(map(str, argv))),
            ):
                self.assertEqual(self.play.main(), 1)
            return dict(played)

        first = main(1)
        drawn = {name: said[said.index("--quality") + 1] for name, said in first.items()}
        self.assertEqual(set(drawn.values()), {"0", "1", "2"})
        for name, quality in drawn.items():
            self.assertIn(f"-quality{quality}-", name)
            kept = self.dir / f"known/{name[4:]}-1.csv"
            self.assertIn(self.play.words_of(kept.read_text()), first.values(), "the kept match has the same words")
        self.assertEqual(main(1), first, "the same seed, the same matches")

    def test_the_words_come_back_as_they_were(self) -> None:
        said = ["--engine", "halo4", "--variant", "a folder/two words.bin"]
        self.assertEqual(self.play.words_of(self.play.known("name", said, "0,0,0,0,0,0,0,0,0\n")), said)

    @staticmethod
    def offer(mode: str, layouts: list[str], players: list[int]) -> dict[str, object]:
        place = {"map": "90", "mapNumber": 90, "mapName": "Foundry", "insertion": 0, "mission": -1}
        rule = {"mode": mode, "modeNumber": 3, "rule": "x.bin", "ruleName": "", "layouts": layouts, "players": players}
        return {"game": "halo3", "gameName": "Halo 3"} | place | rule

    def test_forge_and_rules_with_a_layout_of_their_own_are_played(self) -> None:  # R26-16
        offered = [self.offer("grifball", ["court.mvar"], [1, 2]), self.offer("forge", ["", "court.mvar"], [1, 2])]
        found = self.play.matches(offered, random.Random(1))
        self.assertEqual({match["kind"] for match in found}, {"versus", "forge"})
        self.assertEqual([match["layout"] for match in found if match["kind"] == "versus"], ["court.mvar"])

    def test_a_replay_leaves_the_saves_of_the_first_run_alone(self) -> None:
        save = self.dir / "private/Saved games/halo3-70.save"
        save.parent.mkdir(parents=True)
        save.write_text("a checkpoint")
        given = []

        def run(command: list[str], **_: object) -> subprocess.CompletedProcess[str]:
            private = Path(command[command.index("--private") + 1])
            given.append((private.parent, private.name == "private", list(private.iterdir())))
            return subprocess.CompletedProcess(command, 75, "", "")

        with unittest.mock.patch.object(self.play.subprocess, "run", run):
            self.play.play(Path("/app"), Path("/copy"), self.dir, ["--engine", "halo3"], 240, 1)
        self.assertEqual(given, [(self.dir, False, [])], "a new and empty folder of its own")
        self.assertTrue(save.exists(), "the first run's saves are gone")
        self.assertEqual(sorted(f.name for f in self.dir.iterdir()), ["box.sb", "private"])

    def test_only_what_the_lobby_offers_is_drawn(self) -> None:  # What it offers: crates/hn-menu/tests/offers.rs
        offered = [self.offer("slayer", ["rico", "court"], [1, 2, 3])]
        drawn = [match for n in range(50) for match in self.play.pick(offered, [], 2, random.Random(n))]
        self.assertEqual({match["layout"] for match in drawn}, {"rico", "court"})
        # Halo 2's Juggernaut "2 on 1": the fourth player would only look on.
        self.assertEqual([self.play.seats(drawn[0], wish) for wish in (1, 2, 3, 4)], [2, 2, 3, 3])
        alone = self.play.matches([self.offer("forge", [""], [1, 2, 3, 4])], random.Random(1))[0]
        self.assertEqual([self.play.seats(alone, wish) for wish in (1, 4)], [1, 4])

    def test_the_lobby_of_the_app_is_asked(self) -> None:
        program = self.file("app", f"""#!/bin/zsh
            [[ $1 == offers ]] || exit 9
            print -r -- '{json.dumps([self.offer("slayer", [""], [2])])}'""")
        program.chmod(0o755)
        self.assertEqual(self.play.offers(program), [self.offer("slayer", [""], [2])])
        for words in ("print -u2 usage; exit 2", "print '[]'"):  # An app from before, and one without games.
            self.file("app", f"#!/bin/zsh\n{words}\n")
            with self.assertRaises(SystemExit):
                self.play.offers(program)

    def test_the_clock_ends_only_a_match_that_played_and_went_back(self) -> None:  # Midnight: the ship crashes again and again.
        def few(played: int, *steps: int) -> bool:
            lines = [f"[app] {5 * n} s: Playing, step {step}, {600 * n} pictures" for n, step in enumerate(steps)]
            end = f"played {played} steps, 9000 pictures in 130.0 s; the time asked for; graphics errors 0"
            return self.play.out_of_time([*lines, end], 1500)[1]

        self.assertFalse(few(7000, 564, 196, 796, 291))
        self.assertTrue(few(900, 564, 196, 300, 100), "it hardly moves")
        self.assertTrue(few(1500, 564, 700, 700, 700), "it stands still")
        self.assertTrue(few(1800, 600, 1200, 300, 900, 900, 900), "it stands still after it went back")
        self.assertFalse(few(1800, 600, 1200, 300, 900, 900, 950), "it loaded for a moment")
        self.assertEqual(self.play.out_of_time(["played 1500 steps, 3 pictures in 9.0 s; the last step asked for;"], 1500), ("", False))

    def test_the_scope_and_every_direction_are_pressed(self) -> None:  # R26-10
        pressed = 0
        for _, _, row in self.play.buttons(0, 6000, random.Random(1)):
            pressed |= int(row.split(",")[0])
        self.assertEqual(pressed & 0xF3EF, 0xF3EF, "all but Start")
