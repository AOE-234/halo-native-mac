#!/usr/bin/env python3
"""Check: every check, script and test that plays a game ends at the first missing piece of the picture (--strict), and the
app that the player starts does not. Reads files only: a second, no lock. Exit 0: passed.

usage: checks/STRICT.py

A match that somebody plays leaves out what was not built ahead and goes on. A check that did the same would pass over a
gap without a word. So wherever a program is told to `play`, or to open the `lobby`, the next word has to be --strict.
"""

import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
# Whoever starts programs: everything but the notes and what is built into the app.
SCRIPTS = (".zsh", ".sh", ".py", ".rs")
# `play` or `lobby` where a command has its first word: with an option, a variable or more of a list behind it, or as a
# Rust `Command` has it, `.arg("play").arg(...)`.
VERB = re.compile(
    r"""(?<![\w.$/{-])(["']?)(play|lobby)\1(?:,?\s+(?=["'(]*(?:--|[$*]))|\)\s*\.args?\(&?\[?)(["']?--strict\b)?"""
)
# These have no gentle way at all: they never call `leave_out`, which is looked at below.
OWN_PROGRAMS = {
    "checks/BOOT-H1-H2.zsh": "boot_h1_h2",
    "checks/BOOT-H4-GH.zsh": "boot_h4_gh",
    "checks/BOOT-ODST-REACH.zsh": "boot_odst_reach",
}
# A file's own tests are not in the app.
TESTS = re.compile(r"^#\[cfg\(test\)\]\nmod \w+ \{\n.*?^\}\n", re.MULTILINE | re.DOTALL)
# The only ways to the gentle kind, and where they may be called.
GENTLE = re.compile(r"\.leave_out\(|\bOTHERWISE\s*\.\s*(?:set|get_or_init)\(")
ALLOWED = {
    "crates/hn-app/src/play.rs",  # `if !o.strict`
    "crates/hn-app/src/left_out.rs",  # called there, too
    "crates/hn-d3d11/src/lib.rs",  # the way itself
    "crates/hn-d3d11/tests/left_out.rs",  # the test of it
    "crates/hn-h1/boot/texts_asked.rs",  # `discover`, which records and cannot pass
    "crates/hn-h1/tests/guest.rs",  # the test of it
}


def starts(text: str) -> list[tuple[int, str, bool]]:
    """Line, words and whether it is strict, for each place where a program is told to play."""
    # A command may go on in the next line. Comments start nothing.
    lines = [re.sub(r"^\s*(#|//).*", "", line) for line in text.split("\n")]
    joined = re.sub(r"\\\n", "  ", "\n".join(lines))
    found = []
    for m in VERB.finditer(joined):
        line = joined.count("\n", 0, m.start()) + 1
        found.append((line, joined[m.start() : m.start() + 60].split("\n")[0], m[3] is not None))
    return found


def prove_the_reader() -> None:
    """The reader itself, on made-up lines: what it must find, what it must call strict, what is no start at all."""
    for text, wanted in [
        ("$program play $where --mute", [False]),
        ("$program play --engine halo3", [False]),
        ('"$program" play --strict --engine halo3', [True]),
        ("$program lobby $where --seconds 5", [False]),
        ("$program play \\\n  --engine halo3", [False]),
        ('command += ["play", "--mute"]', [False]),
        ('command += ["play", "--strict", "--mute"]', [True]),
        ("mission=(play --engine halo3)", [False]),
        ("command = [app, 'play', *words]", [False]),
        ('Command::new(app).arg("play").arg("--mute")', [False]),
        ('Command::new(app).arg("play").args(["--strict", "--mute"])', [True]),
        ('note!("ended after play, {pictures} pictures")', []),
        ("run play --mute --strict", [False]),
        ("$program play $where; $program play --strict $where", [False, True]),
        ("# $program play $where", []),
        ("print 'how to play' $x", []),
        ("play() { # app", []),
        ("$tools/play-script $tmp/in.csv", []),
        ("fn play(o: &Options)", []),
    ]:
        got = [strict for _, _, strict in starts(text)]
        assert got == wanted, f"the reader itself is wrong: {text!r} gives {got}, not {wanted}"


def main() -> int:
    prove_the_reader()
    listed = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard"], cwd=HERE, check=True, capture_output=True, text=True
    )
    bad, strict, gentle = [], 0, set()
    for name in sorted(set(listed.stdout.splitlines())):
        path = HERE / name
        if not name.endswith(SCRIPTS) or not path.is_file() or path == Path(__file__).resolve():
            continue
        text = path.read_text(errors="replace")
        if name.endswith(".rs") and GENTLE.search(TESTS.sub("", text)):
            gentle.add(name)
        if name in OWN_PROGRAMS or name.startswith("crates/") and "/src/" in name:
            continue
        for line, words, is_strict in starts(text):
            strict += is_strict
            if not is_strict:
                bad.append(f"{name}:{line}: a game without --strict: {words}")
    bad += [f"{name}: calls the gentle way and is not known here" for name in sorted(gentle - ALLOWED)]
    play = (HERE / "crates/hn-app/src/play.rs").read_text()
    if len(re.findall(r"if !o\.strict \{\s*(?:direct3d\.leave_out|left_out::begin)\(", play)) != 2:
        bad.append("crates/hn-app/src/play.rs: the gentle way does not hang on `!o.strict`")
    if play.count("leave_out(") + play.count("left_out::begin(") != 2:
        bad.append("crates/hn-app/src/play.rs: another way to the gentle kind")
    # The app that the player starts: nothing in the bundle or the lobby adds the word. That the app without words, and a match
    # from its lobby, are not strict is tested in options.rs and lobby.rs.
    if "--strict" in re.sub(r"codesign[^\n]*", "", (HERE / "crates/hn-app/bundle.zsh").read_text()):
        bad.append("crates/hn-app/bundle.zsh: the app that the player starts would be strict")
    lobby = (HERE / "crates/hn-app/src/lobby.rs").read_text().split("#[cfg(test)]")[0]
    if not re.search(r'if options\.strict \{\s*command\.arg\("--strict"\);\s*\}', lobby) or lobby.count("--strict") != 1:
        bad.append("crates/hn-app/src/lobby.rs: a match has to be as strict as its lobby")
    # Reading nothing must not look like passing.
    if strict < 12:
        bad.append(f"only {strict} strict starts found, at least 12 are known")
    for line in bad:
        print(f"FAILED: {line}")
    if not bad:
        print(f"PASS: {strict} starts of a game in checks, scripts and tests, all strict; the app that the player starts is not")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
