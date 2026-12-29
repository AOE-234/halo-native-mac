"""The guards of what a check leaves behind, of the shader converter's build and of tools/run.zsh. Run by checks/guards.py."""

import hashlib
import re
import subprocess

from .common import HERE, Temporary, zsh


class Leftovers(Temporary):
    """What a check leaves behind, and what it takes from what another one left."""

    def test_a_check_removes_the_metal_caches_of_its_own_app_copies(self) -> None:  # R29-01: 152 of them, 1.8 GB
        ours, older, app = "local.halonative.job2b.1.2.3", "local.halonative.job2b.1.2.4", "native.halo.app"
        for name in ("checks/H1.zsh", "checks/H3-FINAL.zsh", "checks/BOOT-H4-GH.zsh", "offline/hn-h2-pipelines/archive.zsh"):
            text = (HERE / name).read_text()
            made = len(re.findall(r"\$\(\"?\$fresh\"? make ", text))
            self.assertGreater(made, 0, name)
            self.assertEqual(len(re.findall(r"\bmade\+?=\(\"\$", text)), made, f"{name}: a copy that nobody notes")
            trap = re.search(r"^ *trap '.*clean_metal_cache.*' EXIT$", text, re.MULTILINE)
            assert trap, name
            for end in ("true", "fail"):
                for folder in (ours, older, app):
                    (self.dir / folder).mkdir(exist_ok=True)
                done = zsh(f"""unset HN_KEEP_METAL_CACHE; getconf() {{ print {self.dir}/ }}; fail() {{ exit 1 }}
                    made=()\n{trap[0]}\nmade+=("/a folder/{ours}.app" "/a folder/{app}.app")\n{end}""")
                self.assertEqual(done.returncode, int(end == "fail"), done.stderr)
                self.assertEqual(sorted(f.name for f in self.dir.iterdir()), [older, app], name)

    def test_the_timed_check_builds_from_the_headers_of_this_copy(self) -> None:  # R30-02
        part = re.search(r"^part_step0\(\) \{.*?^\}", (HERE / "checks/P1.3.zsh").read_text(), re.MULTILINE | re.DOTALL)
        assert part
        for name in ("old/gen", "bench", "step0"):
            (self.dir / name).mkdir(parents=True)
        self.file("old/gen/base.c", "")
        self.file("bench/cases.bin", "made already")
        self.file("step0/build2.sh", "#!/bin/zsh\nprint -r -- tools: ${2:A}\ncat $2/{order,cases,table}.h > /dev/null\n").chmod(0o755)
        done = zsh(f"""here={HERE} main={self.dir}/main/.git work={self.dir} old={self.dir}/old step0={self.dir}/step0
            step() {{ }}; stat() {{ print 78808920 }}\n{part[0]}\npart_step0""")
        self.assertEqual((done.returncode, done.stdout), (0, f"tools: {HERE}/tools/step0-code/bench\n"), done.stderr)


class Converter(Temporary):
    """R12-02: a first build of the shader converter that was stopped left every later one on the unpatched converter."""

    def setUp(self) -> None:
        super().setUp()
        shader = "src/airconv/shaders/air_tessellation.metal"
        for name in (f"build/step0-shaders/vendor/dxmt/{shader}", "here/x", "bin/x"):
            (self.dir / name).parent.mkdir(parents=True)
        dxmt = self.dir / "build/step0-shaders/vendor/dxmt"
        (dxmt / shader).write_text("one\n")
        (dxmt / "a.cpp").write_text("unpatched\n")
        git = ["git", "-C", str(dxmt), "-c", "user.name=x", "-c", "user.email=x", "-c", "core.hooksPath=/dev/null"]
        for words in (["init", "-q"], ["add", "."], ["commit", "-qm", "x"]):
            subprocess.run([*git, *words], check=True)
        head = subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip()
        (dxmt / shader).write_text("two\n")
        self.patch = self.file("here/ahead-of-time.patch", "--- a/a.cpp\n+++ b/a.cpp\n@@ -1 +1 @@\n-unpatched\n+patched\n")
        text = (HERE / "offline/hn-build/airconv/build.zsh").read_text()
        self.assertIn("589adb780354b461645b29999cefaf533594ee99", text)
        self.file("here/build.zsh", text.replace("589adb780354b461645b29999cefaf533594ee99", head))
        self.file("here/env.zsh", (HERE / "offline/hn-build/airconv/env.zsh").read_text())
        # meson and ninja: the one makes the build folder it is told, the other both libraries from the source.
        self.file("bin/uvx", '#!/bin/zsh\nmkdir -p ${@[-1]}/meson-info; touch ${@[-1]}/build.ninja\n').chmod(0o755)
        self.file("bin/ninja", """#!/bin/zsh
            [[ -f $2/build.ninja && ! -e $2/broken ]] || exit 1
            for one in $@[3,-1]; do mkdir -p $2/${one:h}; cp a.cpp $2/$one; done\n""").chmod(0o755)
        sum_of = hashlib.sha256(self.patch.read_bytes()).hexdigest()
        self.folder = self.dir / f"build/opt-airconv-{sum_of[:12]}"

    def asked(self) -> tuple[int, str]:
        """What a check gets that takes its converter from env.zsh, and what that was made of."""
        done = zsh(f"""unset AIRCONV_BUILD LLVM15 HN_AIRCONV_ALONE; path=({self.dir}/bin $path)
            source {self.dir}/here/env.zsh {self.dir}/build
            print -r -- $AIRCONV_BUILD; cat $AIRCONV_BUILD/src/airconv/darwin/libairconv.a""")
        return done.returncode, done.stdout

    def test_a_build_that_was_stopped_is_made_again(self) -> None:
        good = (0, f"{self.folder}/airconv-build\npatched\n")
        self.assertEqual(self.asked(), good)
        self.assertEqual(self.asked(), good)
        (self.folder / "patch.sha256").unlink()
        (self.folder / "dxmt/a.cpp").write_text("half\n")
        self.assertEqual(self.asked(), good, "stopped before the sum was written")
        for name in ("build.ninja", "src/airconv/darwin/libairconv.a"):
            (self.folder / "airconv-build" / name).unlink()
        self.assertEqual(self.asked(), good, "stopped inside meson")

    def test_a_converter_that_cannot_be_built_stops_the_caller(self) -> None:
        self.file("bin/uvx", "#!/bin/zsh\nexit 1\n")
        code, said = self.asked()
        self.assertEqual((code != 0, said), (True, ""))


class Run(Temporary):
    """tools/run.zsh with a stand-in for the build lock, which only says that it was asked."""

    def asked(self, *words: object) -> str:
        lock = self.file("build-lock.zsh", '#!/bin/zsh\nprint -r -- "LOCK slot=${HN_HAS_SLOT:-}"\nwhile [[ $1 != -- ]]; do shift; done; shift; exec "$@"\n')
        lock.chmod(0o755)
        text = (HERE / "tools/run.zsh").read_text()
        text, count = re.subn(r"^lock=.*$", f'lock="{lock}"', text, flags=re.MULTILINE)
        self.assertEqual(count, 1)
        run = self.file("run.zsh", text)
        return subprocess.check_output(["zsh", str(run), *map(str, words)], text=True)

    def test_a_lock_that_only_a_comment_names_is_still_taken(self) -> None:  # R29-02
        script = self.file("heavy.zsh", "# Run it through build-lock.zsh\nprint done\n")
        self.assertIn("LOCK", self.asked("zsh", script))

    def test_a_script_that_locks_itself_is_left_alone(self) -> None:
        script = self.file("own.zsh", "#!/bin/zsh\nlock=/x/build-lock.zsh\nprint done\n")
        script.chmod(0o755)
        for words in ((script,), ("zsh", script), ("env", "A=1", "zsh", script)):
            self.assertNotIn("LOCK", self.asked(*words))

    def test_who_has_a_place_does_not_ask_for_a_second_one(self) -> None:  # R29-04
        script = self.file("heavy.zsh", 'print "has=${HN_HAS_SLOT:-}"\n')
        self.assertIn("has=1", self.asked("zsh", script))

    def test_a_second_reconversion_stops_if_its_caller_holds_a_place(self) -> None:  # R29-05
        copy = self.dir / "tools/relift.zsh"
        for folder in (copy.parent, self.dir / "build"):
            folder.mkdir()
        copy.write_text((HERE / "tools/relift-coop-engines.zsh").read_text())
        subprocess.run(["git", "init", "-q", self.dir], check=True)
        # The lock is held by lockf itself while this runs: the copy must end with lockf's "somebody has it", and at once.
        words = ["lockf", "-k", self.dir / "build/relift.lock", "env", "HN_HAS_SLOT=1", "zsh", copy, self.dir / "build", "h3"]
        done = subprocess.run([str(w) for w in words], capture_output=True, text=True, check=False, timeout=20)
        self.assertEqual(done.returncode, 75, done.stderr)
