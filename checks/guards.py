#!/usr/bin/env python3
"""Checks the checks: gives each guard a fault that it must refuse. usage: checks/guards.py. Exit 0: all of them do.

Seconds, no lock, no game files and no game. `checks/final-gate.zsh software` runs it first. Every test here stands for a
fault that a check once let through; its number is that of the audit of 27 December 2026.
"""

import re
import struct
import subprocess
import sys
import unittest
import unittest.mock
import zlib
from pathlib import Path

# Also under `python3 -I`, which leaves this file's folder out.
sys.path.append(str(Path(__file__).resolve().parent))
from guard_tests.changed import Changed  # noqa: F401
from guard_tests.common import HERE, Temporary, zsh
from guard_tests.files import Archives, Recordings  # noqa: F401
from guard_tests.gate import Gate  # noqa: F401
from guard_tests.random_play import RandomPlay  # noqa: F401
from guard_tests.rules import Rules  # noqa: F401
from guard_tests.tools import Converter, Leftovers, Run  # noqa: F401


def traps(text: str) -> list[str]:
    """Lines of a zsh or sh script whose failure nobody sees, although the script says `set -e`."""
    found = []
    function = False
    lines = re.sub(r"\\\n", " ", text).splitlines()
    for number, line in enumerate(lines, 1):
        code = line.strip()
        after = lines[number].strip() if number < len(lines) else ""
        if code.startswith("! ") and not re.search(r"\|\||&&|;\s*(then|do)$", code) and not after.startswith(("||", "&&")):
            found.append(f"{number}: set -e does not stop at '!': {code}")
        if re.search(r"(^|[;\s])done\b[^|]*\|\|", code) and " wait " not in code:
            found.append(f"{number}: behind '||' only a loop's last round counts: {code}")
        if re.match(r"(if |! )?\(\s*part_\S+[^)]*\)\s*(\|\||&&|;\s*then)", code):
            found.append(f"{number}: set -e is off inside a part before '||': {code}")
        function = not line.startswith("}") and (function or bool(re.match(r"\w+\(\) \{[^}]*$", line)))
        if function and re.search(r"\btrap\b.*\bEXIT\b", code) and not code.startswith("( trap - EXIT"):
            found.append(f"{number}: `exit` ends a function's trap after the first function it calls: {code}")
    return found


class Shell(Temporary):
    def test_no_script_has_a_line_whose_failure_is_lost(self) -> None:
        names = subprocess.check_output(["git", "-C", str(HERE), "ls-files", "*.zsh", "*.sh"], text=True).split("\n")
        ours = [n for n in names if n and not n.startswith("referee/")]
        self.assertGreater(len(ours), 40)
        found = [f"{name}:{trap}" for name in ours for trap in traps((HERE / name).read_text())]
        self.assertEqual(found, [])

    def test_the_traps_are_recognised(self) -> None:
        for bad in ("! grep x y", "for a in b; do c; done > log || fail", "( part_games ) || bad+=(games)", "f() {\n  trap clean EXIT\n}"):
            self.assertEqual(len(traps(f"true\n{bad}\ntrue\n")), 1, bad)
        for good in ("! grep x y || fail", "! grep x \\\n  y || fail", "part_games || fail", "for a in b; do c || fail; done", "f() {\n  a\n}\ntrap clean EXIT"):
            self.assertEqual(traps(f"true\n{good}\ntrue\n"), [], good)


class Common(Temporary):
    def test_a_crate_under_the_gpl_stops_the_script(self) -> None:  # R26-01
        for licence, code in (("MIT", 0), ("GPL-3.0", 1), ("", 1)):
            crates = self.file("crates", f"hn-app v0.1.0|\nother v1.0.0|{licence}\n")
            done = zsh("licences_ok $1; print went on", crates)
            self.assertEqual((done.returncode, "went on" in done.stdout), (code, code == 0), licence)

    def test_a_way_to_the_network_stops_the_script(self) -> None:  # R26-02
        for call, code in (("getpid", 0), ("socket", 1)):
            source = self.file("a.c", f"int {call}(); int main(void) {{ return {call}(); }}\n")
            subprocess.run(["clang", "-w", "-o", self.dir / "a", source], check=True)
            done = zsh("no_network $1; print went on", self.dir / "a")
            self.assertEqual((done.returncode, "went on" in done.stdout), (code, code == 0), call)

    def test_a_speed_that_is_out_of_range_or_missing_is_refused(self) -> None:  # R30-01
        for text, code in (("1.35 (p95 1.29)", 0), ("1.37 (p95 1.33)", 1), ("1.60", 1), ("1.20", 1)):
            speed = self.file("speed", f"first line\nsolo_better   {text}\n")
            self.assertEqual(zsh("speed_ok $1 1.33 1.36", speed).returncode, code, text)
        self.assertEqual(zsh("speed_ok $1 1.33 1.36", self.file("speed", "")).returncode, 1)


MATCH = """[app] 9 s: Loading(0.0), step 0, 0 pictures
[app] 14 s: Playing, step 214, {first} pictures
[app] 19 s: Playing, step 514, {second} pictures
played 900 steps, 477 pictures in 24.0 s; the last step asked for; graphics errors {errors}; sound TurnReport {{ passes: 2099 }}; heard {heard}
stop 0: the match is over
"""


class Matches(Temporary):
    """What every match has to show, whichever check played it."""

    def judged(self, engine: str = "halo1", **changed: object) -> tuple[int, str]:
        ways = "XAudio2: 1986720 frames, loudest 0.0000, 6 gaps + WASAPI: 1987200 frames, loudest 0.3127, 2 gaps"
        said = MATCH.format(**({"first": 172, "second": 320, "errors": 0, "heard": ways} | changed))
        done = zsh("judged $1 $2", engine, self.file("log", said))
        return done.returncode, done.stdout

    def test_an_ordinary_match_is_good(self) -> None:
        self.assertEqual(self.judged(), (0, ""))

    def test_a_silent_match_is_refused(self) -> None:  # R26-09: Halo CE was silent, and the release check said PASS
        # Only the game's own way counts: the films of Halo CE and Halo 2 go another way.
        own = {"halo1": "WASAPI", "halo2": "waveOut 1", "halo3": "XAudio2", "halo4": "XAudio2"}
        good, quiet = "1987200 frames, loudest 0.3127, 2 gaps", "1987200 frames, loudest 0.0000, 2 gaps"
        for engine, way in own.items():
            film = "a film" if way == "XAudio2" else "XAudio2"
            self.assertEqual(self.judged(engine, heard=f"{film}: {quiet} + {way}: {good}"), (0, ""), engine)
            short = "20000 frames, loudest 0.3127, 2 gaps"
            for silent in (f"{film}: {good} + {way}: {quiet}", f"{film}: {good} + {way}: {short}", f"{film}: {good}", ""):
                code, said = self.judged(engine, heard=silent)
                self.assertEqual((code, said.startswith("silent: ")), (1, True), f"{engine}: {silent}")

    def test_a_match_that_ended_by_itself_is_judged_like_the_others(self) -> None:
        for errors, loudest, code in ((0, "0.3127", 0), (3, "0.3127", 1), (0, "0.0000", 1)):
            said = MATCH.format(first=172, second=320, errors=errors, heard=f"WASAPI: 1987200 frames, loudest {loudest}, 2 gaps")
            said = said.replace("the last step asked for", "the match ended by itself, reason 0 ")
            said = said.replace("stop 0: the match is over", "stopped: the match ended by itself, reason 0 ")
            self.assertEqual(zsh("judged halo1 $1", self.file("log", said)).returncode, code, (errors, loudest))

    def test_a_game_that_stands_still_is_refused(self) -> None:  # R26-11
        code, said = self.judged(second=172)
        self.assertEqual(code, 1)
        self.assertIn("stood still", said)
        # Halo 2 says that it plays five seconds before its opening film is there.
        for pictures, good in (((257, 257, 611, 900), True), ((257, 257, 257, 611), False), ((257, 611, 900, 900), False)):
            log = "".join(f"[app] {5 * n} s: Playing, step {300 * n}, {many} pictures\n" for n, many in enumerate(pictures))
            self.assertEqual(zsh("moves $1", self.file("log", log)).returncode == 0, good, pictures)

    def test_graphics_errors_are_refused(self) -> None:
        self.assertEqual(self.judged(errors=3)[0], 1)


def png(path: Path, bright: list[int], way: int, blue: range) -> Path:
    """160 x 96, its columns of 8 pixels as bright as `bright` says, those of `blue` also blue, every line packed the given way."""
    line = bytes(v for x in range(160) for v in (0, bright[x // 8 % len(bright)], 200 * (x in blue)))
    packed, above = b"", bytes(len(line))
    for _ in range(96):
        left = bytes(3) + line[:-3]
        guess = {0: bytes(len(line)), 1: left, 2: above, 3: bytes((a + b) // 2 for a, b in zip(left, above, strict=True))}[way]
        packed += bytes([way]) + bytes((v - g) & 255 for v, g in zip(line, guess, strict=True))
        above = line
    out = b"\x89PNG\r\n\x1a\n"
    for kind, body in ((b"IHDR", struct.pack(">IIBBBBB", 160, 96, 8, 2, 0, 0, 0)), (b"IDAT", zlib.compress(packed)), (b"IEND", b"")):
        out += struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    path.write_bytes(out)
    return path


# How bright a view is in classic graphics, and in six pictures of the new ones.
OLD = [30, 40, 50, 60, 20, 10, 15, 120, 130, 140]
CALM = [[100 + n, 120, 140, 160, 90, 80, 70, 200, 210, 220] for n in range(6)]


class Steady(Temporary):
    """Halo 2's Anniversary weapon and trees were drawn somewhere else in every picture, and no check said a word."""

    def judged(self, *pictures: list[int], film: int = -1, blue: range = range(0)) -> int:
        """`film`: the number of the picture without the weapon's display, but with `blue`."""
        files = [png(self.dir / f"{n}.png", bright, n % 4, blue if n == film else range(140, 150)) for n, bright in enumerate(pictures)]
        return subprocess.run(["python3", "-I", HERE / "checks/steady.py", *files], capture_output=True, check=False).returncode

    def test_what_comes_and_goes_is_refused(self) -> None:
        self.assertEqual(self.judged(OLD, *CALM), 0)
        self.assertEqual(self.judged(OLD, *CALM[:3], [100, 120, 17, *CALM[0][3:]], *CALM[3:]), 1)
        self.assertEqual(self.judged(OLD, *[CALM[0]] * 6), 1, "one picture again and again shows nothing")

    def test_a_mac_that_is_too_slow_is_neither_a_pass_nor_a_fault(self) -> None:
        def asked(numbers: list[int], pictures: list[list[int]]) -> int:
            """One file for each of ten moments, as the app writes them, and the picture that each of them has."""
            files = [png(self.dir / f"tick-{n:04}.png", bright, 2, range(140, 150)) for n, bright in enumerate([OLD, *pictures])]
            lines = [f"picture {number} at step {n}: {file}" for n, (number, file) in enumerate(zip([1, *numbers], files, strict=True))]
            words = [HERE / "checks/steady.py", self.file("out.log", "\n".join(lines)), *files]
            return subprocess.run(["python3", "-I", *words], capture_output=True, check=False).returncode

        late = [CALM[n // 4] for n in range(10)]
        self.assertEqual(asked([867 + n // 4 for n in range(10)], late), 3, "three pictures for ten moments")
        self.assertEqual(asked(list(range(867, 877)), late), 1, "ten were drawn, and they stand still")
        self.assertEqual(asked(list(range(867, 877)), [CALM[n % 6] for n in range(10)]), 0)

    def test_classic_graphics_do_not_pass_for_the_new_ones(self) -> None:
        self.assertEqual(self.judged(CALM[0], *CALM), 1, "View did nothing")
        self.assertEqual(self.judged([200, 30, *CALM[0][2:]], *CALM), 1, "View did nothing, but a tank drove up")
        self.assertEqual(self.judged(OLD, *CALM, film=0), 1, "the film still ran before View")
        self.assertEqual(self.judged(OLD, *CALM, film=0, blue=range(160)), 1, "a film with a blue sky")
        self.assertEqual(self.judged(OLD, *CALM, film=3), 1, "a film ran after View")


if __name__ == "__main__":
    unittest.main()
