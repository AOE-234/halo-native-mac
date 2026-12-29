"""Rules of AGENTS.md that a script can hold, looked for in our own scripts and sources. Run by checks/guards.py."""

import re
import subprocess

from .common import HERE, Temporary

# The tests themselves name what they forbid.
OWN = ("checks/guards.py", "checks/guard_tests/")


def ours(*patterns: str) -> list[tuple[str, str]]:
    """Name and text of each of our own files that git knows and that matches."""
    names = subprocess.check_output(["git", "-C", str(HERE), "ls-files", *patterns], text=True).split("\n")
    wanted = [n for n in names if n and not n.startswith(("referee/", "refs/", *OWN))]
    return [(name, (HERE / name).read_text()) for name in wanted]


def code(text: str) -> list[tuple[int, str]]:
    """The lines that are not comments, with their numbers. A line that ends in a backslash goes on."""
    lines = re.sub(r"\\\n", " ", text).splitlines()
    return [(n, line) for n, line in enumerate(lines, 1) if not line.strip().startswith(("#", "//"))]


def ends_by_name(text: str) -> list[str]:
    """Lines that end a program by its name or by a search for text."""
    word = re.compile(r"\b(pkill|killall)\b|\bkill\b.*\bpgrep\b|\bpgrep\b.*\bkill\b")
    return [f"{n}: {line.strip()}" for n, line in code(text) if word.search(line)]


def empty_words_lost(text: str) -> list[str]:
    """Uses of a zsh array that holds an empty word and is not written as "${name[@]}": zsh drops the empty word."""
    found: list[str] = []
    holds: set[str] = set()
    for n, line in code(text):
        for name, words in re.findall(r"(?:^|[\s;])(\w+)\+?=\((.*?)\)", line):
            if re.search(r"""(^|\s)(""|'')(\s|$)""", words):
                holds.add(name)
            elif not re.search(rf"\b{name}\+=", line):
                holds.discard(name)
        found += [f"{n}: {line.strip()}" for name in holds if re.search(rf'(?<!")\$\{{?{name}\b', line)]
        if line.startswith("}"):
            holds.clear()
    return found


def cache_by_pattern(text: str) -> list[str]:
    """Removals in the user's cache folder, which holds every program's cache, that do not name one cache exactly."""
    found = []
    for n, line in code(text):
        for words in re.findall(r"\brm\s+(?:-\w+\s+)*([^;&|]+)", line):
            after = re.split(r"DARWIN_USER_CACHE_DIR\)|\$\{?caches\b\}?", words)
            if len(after) > 1 and (re.search(r"[*?]", after[-1]) or "$" not in after[-1]):
                found.append(f"{n}: {line.strip()}")
    return found


class Rules(Temporary):
    def refused(self, rule, bad: tuple[str, ...], good: tuple[str, ...]) -> None:
        for text in bad:
            self.assertEqual(len(rule(text)), 1, text)
        for text in good:
            self.assertEqual(rule(text), [], text)

    # 28 December, 1:08 AM: another project's `pkill` ended every program with the user's name in its path.
    def test_no_script_ends_a_program_by_name_or_text(self) -> None:
        self.refused(
            ends_by_name,
            ('pkill -f "check.zsh"', "killall Halo", 'kill $(pgrep -f halo)', 'Command::new("pkill")'),
            ("kill $watcher", "# never pkill", "// no killall here"),
        )
        found = [f"{name}:{line}" for name, text in ours("*.zsh", "*.sh", "*.py", "*.rs") for line in ends_by_name(text)]
        self.assertEqual(found, [])

    # 27 December: LOBBY-SWITCH.zsh lost the empty word after --variant, and its mission never began.
    def test_no_script_drops_an_empty_word(self) -> None:
        self.refused(
            empty_words_lost,
            ('mission=(play --strict --variant "" --players 1)\nstep $mission', "a=(x '')\nrun ${a[@]}"),
            ('m=(--variant "")\nstep "${m[@]}"', 'm=(--variant "")\nstep "$m[@]" $#m', "m=(x)\nrun $m",
             'f() {\n  m=(--variant "")\n}\ng() {\n  run $m\n}'),
        )
        found = [f"{name}:{line}" for name, text in ours("*.zsh") for line in empty_words_lost(text)]
        self.assertEqual(found, [])

    # No break so far. The rule is the player's own: shader caches are never deleted, and that folder holds everybody's.
    def test_a_cache_is_removed_by_its_exact_name_only(self) -> None:
        folder = '"$(getconf DARWIN_USER_CACHE_DIR)'
        self.refused(
            cache_by_pattern,
            (f'rm -rf {folder}"local.halonative.*', f'rm -rf {folder}"', 'rm -rf "$caches"', "rm -rf $caches*"),
            (f'rm -rf {folder}${{a:t:r}}"', 'rm -rf "$caches$id"', 'rm -rf $mine "$logs"',
             f'for a in $tmp/*.app; do rm -rf {folder}${{a:t:r}}"; done'),
        )
        found = [f"{name}:{line}" for name, text in ours("*.zsh", "*.sh") for line in cache_by_pattern(text)]
        self.assertEqual(found, [])
