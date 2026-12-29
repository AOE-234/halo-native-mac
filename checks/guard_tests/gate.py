"""The guards of checks/lib/gate.zsh, which checks/final-gate.zsh uses. Run by checks/guards.py."""

import fcntl
import subprocess

from .common import HERE, Temporary, zsh


class Gate(Temporary):
    """What final-gate.zsh knows about the app it tests, with a made-up app and a made-up copy of the project."""

    def setUp(self) -> None:
        super().setUp()
        for name in ("project/crates", "w/logs", "w/Halo Native.app"):
            (self.dir / name).mkdir(parents=True)
        self.source = self.file("project/crates/a.rs", "fn main() {}")
        self.program = self.file("w/Halo Native.app/program", "built")
        self.file("w/recorder", "recorder")
        subprocess.run(["git", "init", "-q", self.dir / "project"], check=True)
        self.assertEqual(self.gate("built_from").returncode, 0)

    def gate(self, text: str) -> subprocess.CompletedProcess[str]:
        # Inside the release check this is set, and `alone` would think that it has the lock already.
        head = f"""unset HN_GATE_ALONE; source {HERE}/checks/lib/gate.zsh; W={self.dir}/w; here={self.dir}/project; logs=$W/logs
            app="$W/Halo Native.app"; program=$app/program; recorder=$W/recorder; self=$W/self
            fail() {{ print -r -- "FAILED: $*"; exit 1 }}
        """
        return zsh(head + text)

    def test_the_app_that_was_built_here_is_taken(self) -> None:
        done = self.gate("same_app")
        self.assertEqual(done.returncode, 0, done.stdout)

    def test_a_program_that_changes_during_the_run_is_noticed(self) -> None:  # R26-15
        self.program.write_text("other")
        self.assertEqual(self.gate("same_app").returncode, 1)

    def test_an_app_from_other_sources_is_refused(self) -> None:  # R26-15
        self.source.write_text("fn main() { other() }")
        self.assertIn("other sources", self.gate("same_app").stdout)

    def test_only_one_run_at_a_time(self) -> None:  # R26-15
        script = self.file("w/self", "#!/bin/zsh\nprint ran\n")
        script.chmod(0o755)
        self.assertIn("ran", self.gate("alone games").stdout)
        with (self.dir / "w/gate.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            done = self.gate("alone games")
        self.assertIn("another copy", done.stdout)
        self.assertNotIn("ran", done.stdout)

    def test_a_match_that_nobody_could_judge_leaves_the_round_open(self) -> None:
        def round_of(name: str, code: int) -> tuple[int, str]:
            done = self.gate(f"bad=() slow=(); ended {name} zsh -c 'exit {code}'; (( ! $#bad )) || fail $bad; judged_all games; print PASSED")
            return done.returncode, done.stdout

        self.assertEqual(round_of("h2-33-still", 0), (0, "PASSED\n"))
        code, said = round_of("h2-33-still", 3)
        self.assertEqual((code, "NOT JUDGED" in said, "PASSED" in said), (3, True, False))
        self.assertEqual(round_of("games", 3)[0], 3, "the round as a whole")
        # Everything else that ends with 3 is a fault, and so is every other number.
        for name, wrong in (("h3-coop-4p", 3), ("saves", 3), ("h2-33-still", 1), ("h2-33-still", 75)):
            self.assertEqual(round_of(name, wrong), (1, f"FAILED: {name}\n"))

    def test_only_what_has_passed_is_not_done_again(self) -> None:
        def round_of(code: int) -> tuple[int, str]:
            done = self.gate(f"""passed=$W/passed; mkdir -p $passed; bad=() slow=(); begin saves zsh -c 'print played; exit {code}'
                [[ -z ${{begun[saves]:-}} ]] || collect saves; times; (( ! $#bad )) || fail $bad""")
            return done.returncode, done.stdout

        code, said = round_of(1)
        self.assertEqual((code, "played" in said, "FAILED: saves" in said), (1, True, True))
        code, said = round_of(0)
        self.assertEqual((code, "played" in said, "0.0  saves" in said), (0, True, True), "once more after a fault")
        code, said = round_of(1)
        self.assertEqual((code, "played" in said, "passed before" in said), (0, False, True))

    def test_the_last_lines_name_what_was_left_out(self) -> None:
        self.file("w/logs/tests.log", "test good ... ok\ntest needs_the_files ... ignored, needs the player's files\n")
        said = self.gate("unchecked software games").stdout
        for word in ("parts left out: archives recordings saves random", "needs_the_files", "sound", "Halo 3, Guardian"):
            self.assertIn(word, said)
