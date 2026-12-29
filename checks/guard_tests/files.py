"""The guards of the original recordings and of the pipeline archives. Run by checks/guards.py."""

import hashlib
import json
import subprocess
from pathlib import Path

from .common import HERE, Temporary


class Recordings(Temporary):
    def test_one_changed_byte_in_a_recording_is_refused(self) -> None:  # R28-04
        self.file("ticks.bin", "ticks")
        (self.dir / "films").mkdir()
        self.file("films/a.film", "film")
        one = hashlib.sha256(b"ticks").hexdigest()
        film = hashlib.sha256(b"film").hexdigest()
        whole = hashlib.sha256(f"{film}  films/a.film\n".encode()).hexdigest()
        listed = self.file("list", f"# sums\n{one}  ticks.bin\n{whole}  films/\n")
        words = [HERE / "checks/recordings.py", self.dir, listed]
        self.assertEqual(subprocess.run(words, capture_output=True, check=False).returncode, 0)
        for name in ("ticks.bin", "films/a.film"):
            before = (self.dir / name).read_bytes()
            self.file(name, "changed")
            self.assertEqual(subprocess.run(words, capture_output=True, check=False).returncode, 1, name)
            (self.dir / name).write_bytes(before)


class Archives(Temporary):
    """R26-12: a list that was repaired, and an archive from before."""

    def test_an_archive_that_is_older_than_its_list_is_refused(self) -> None:
        def compute(*names: str) -> str:
            return json.dumps({"pipelines": [{"kind": "compute", "cs": name, "rules": ["x"]} for name in names]})

        for folder in ("lists", "archive/shard-00", "archive/shard-01"):
            (self.dir / folder).mkdir(parents=True)
        for shard in ("shard-00", "shard-01"):
            self.file(f"archive/{shard}/x.package", "x")
        shards = [{"dir": f"shard-0{n}", "pipelines": 1} for n in (0, 1)]
        self.file("archive/manifest.json", json.dumps({"schema": 1, "pipelines": 2, "shards": shards}))
        self.file("archive/shard-00/pipelines.json", compute("a"))
        self.file("archive/shard-01/pipelines.json", compute("b"))
        # The whole list beside the pieces only says what was asked for.
        self.file("archive/pipelines.json", compute("a", "b", "c"))
        words = [HERE / "checks/archives.py", self.dir / "lists", self.dir / "archive"]
        for listed, code in ((("a", "b"), 0), (("a", "b", "c"), 1), ((), 1)):
            self.file("lists/pipelines.json", compute(*listed))
            self.assertEqual(subprocess.run(words, capture_output=True, check=False).returncode, code, listed)

    def test_the_apps_look_up_decides_where_it_is_asked(self) -> None:
        archive = self.played("archive", "ab")
        for name, code in (("yes", 0), ("no", 1)):
            tool = self.dir / name
            tool.write_text(f"#!/bin/zsh\n[[ $1 == finds && $2 == {archive} && $3 == */pipelines.json ]] || exit 9\nexit {code}\n")
            tool.chmod(0o755)
        # A spelling that the archive leaves out, and one that is in the list beside a package but not in the package.
        for tool_name, listed, code in (("yes", "abc", 0), ("no", "abc", 1), ("no", "ab", 1), ("gone", "ab", 1)):
            self.compared(listed)
            words = [HERE / "checks/archives.py", "--finds", self.dir / tool_name, self.dir / "lists", archive]
            ran = subprocess.run(words, capture_output=True, check=False)
            self.assertEqual(ran.returncode, code, (tool_name, listed, ran.stderr))

    def played(self, root: str, parts: str, listed: str = "") -> Path:
        """An archive with a first list and a folder `played` of these parts. The manifest has those of `listed`."""
        shards = []
        for part in parts:
            folder = self.dir / root / "played" / f"shard-{part}"
            (folder / "archive").mkdir(parents=True)
            (folder / "archive" / f"{part}.mtl4archive").write_text(part)
            (folder / "x.package").write_text(part * 40)
            (folder / "pipelines.json").write_text(json.dumps({"pipelines": [{"kind": "compute", "cs": part}]}))
        for part in listed or parts:
            shards.append({"directory": f"shard-{part}", "pipelines": 1, "sha256": part, "package_sha256": root})
        manifest = {"schema": 1, "pipelines": len(shards), "shards": shards}
        self.file(f"{root}/played/manifest.json", json.dumps(manifest))
        self.table(root, listed or parts)
        return self.dir / root

    def table(self, root: str, parts: str, more: bytes = b"") -> None:
        """What the app has of where each pipeline is, as far as it names the packages it was made from."""
        body = bytes(8) + len(parts).to_bytes(4, "little") + bytes(12 - len(more)) + more + bytes(4)
        body += b"".join(part.encode() * 32 + bytes(8) for part in parts)
        (self.dir / root / "pipelines.index").write_bytes(b"HNINDEX1" + hashlib.sha256(body).digest() + body)

    def compared(self, listed: str, *folders: Path) -> int:
        (self.dir / "lists").mkdir(exist_ok=True)
        lists = {"pipelines": [{"kind": "compute", "cs": name} for name in listed]}
        self.file("lists/pipelines.json", json.dumps(lists))
        words = [HERE / "checks/archives.py", self.dir / "lists", *folders]
        return subprocess.run(words, capture_output=True, check=False).returncode

    def test_a_game_that_is_too_large_needs_the_lists_of_its_maps(self) -> None:
        code = (HERE / "crates/hn-metal/src/archive.rs").read_text()
        most = int(code.split("MOST_AHEAD: usize = ")[1].split(";")[0])
        names = [str(n) for n in range(most + 1)]
        for folder, listed in (("at", names[1:]), ("over", names)):
            root = self.dir / folder
            root.mkdir()
            self.file(f"{folder}/x.package", "x")
            # A name that is there twice is one pipeline.
            pipelines = [{"kind": "compute", "cs": name} for name in [*listed, "1"]]
            self.file(f"{folder}/pipelines.json", json.dumps({"pipelines": pipelines}))
        self.assertEqual(self.compared("1", self.dir / "at"), 0)
        self.assertEqual(self.compared("1", self.dir / "over"), 1)
        (self.dir / "over/drawn").mkdir()
        self.file("over/drawn/map-30.txt", "")
        self.assertEqual(self.compared("1", self.dir / "over"), 0)

    def test_a_first_list_that_the_app_leaves_out_does_not_count(self) -> None:
        archive = self.played("archive", "ab")
        old = archive / "shard-000"
        (old / "archive").mkdir(parents=True)
        self.file("archive/shard-000/x.package", "c")
        self.file("archive/shard-000/archive/c.mtl4archive", "c")
        self.file("archive/shard-000/pipelines.json", json.dumps({"pipelines": [{"kind": "compute", "cs": "c"}]}))
        self.file("archive/manifest.json", json.dumps({"pipelines": 1, "shards": [{"directory": "shard-000", "pipelines": 1}]}))
        self.assertEqual(self.compared("ab", archive), 0)
        self.assertEqual(self.compared("abc", archive), 1)
        # The app without it is right, and one that still has it is not made from this archive.
        packed = self.played("packed", "ab")
        self.assertEqual(self.compared("ab", archive, packed), 0)
        (packed / "shard-000/archive").mkdir(parents=True)
        self.file("packed/shard-000/archive/c.mtl4archive", "c")
        self.assertEqual(self.compared("ab", archive, packed), 1)

    def test_a_manifest_in_the_app_that_is_not_that_of_its_parts_is_refused(self) -> None:
        archive = self.played("archive", "ab")
        for n, (parts, listed) in enumerate((("ab", "a"), ("a", "ab"), ("a", "a"), ("abc", "abc"), ("ab", "aa"))):
            self.assertEqual(self.compared("ab", archive, self.played(f"packed{n}", parts, listed)), 1, (parts, listed))
        packed = self.played("packed", "ab")
        self.assertEqual(self.compared("ab", archive, packed), 0)
        for name in ("shard-a/archive/a.mtl4archive", "shard-a/x.package"):
            before = (packed / "played" / name).read_text()
            self.file(f"packed/played/{name}", "another")
            self.assertEqual(self.compared("ab", archive, packed), 1, name)
            self.file(f"packed/played/{name}", before)
        for parts in ("a", "ba", "ac"):
            self.table("packed", parts)
            self.assertEqual(self.compared("ab", archive, packed), 1, parts)
        # Two listed and one different: one of them is in the app for nothing.
        for different, code in ((2, 0), (1, 1)):
            self.table("packed", "ab", different.to_bytes(4, "little") + (2).to_bytes(4, "little"))
            self.assertEqual(self.compared("ab", archive, packed), code, different)
        (packed / "pipelines.index").write_bytes(b"HNINDEX1")
        self.assertEqual(self.compared("ab", archive, packed), 1)
        # Two empty folders have the same names in them, and no archive.
        both = [self.played(f"hollow-{n}", "ab") for n in (1, 2)]
        for root in both:
            (root / "played/shard-a/archive/a.mtl4archive").unlink()
        self.assertEqual(self.compared("ab", *both), 1)
        # An archive's own manifest has to name its parts too.
        self.assertEqual(self.compared("ab", self.played("older", "ab", "a")), 1)
