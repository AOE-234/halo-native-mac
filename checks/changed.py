#!/usr/bin/env python3
"""Says which games changed since the last version that passed, and picks the matches of the release check from that.

usage: checks/changed.py plan APP OUT --seed N LIBRARY...     writes OUT/{games,saves,halo3,matches,digests,said.txt}
       checks/changed.py passed OUT COMMIT DONE               writes the version down: checks/last-passed.json, to commit
`checks/final-gate.zsh all` runs both. LIBRARY are the converted engines, each in the folder of its game.

A game changed if one of these did. If more than its pieces did, one match of it starts three times:
  its pieces     every pipeline of its archive with its shaders, byte for byte. Only more of them: one match of each kind.
                 One gone or other than before: every map
  its engine     the converted library. Every map
  its own code   the crates that only this game or a few use. One match of each kind
  shared code    everything else in crates/, and every file that nobody knows here: all seven games, each kind once
Not in the app, so never a reason: checks, tools, documents, tests. offline/ makes the pieces, which are compared themselves.
What is left out is named in OUT/said.txt. A map that the time did not reach is owed: it comes first in the next round.
Without a record, or without the record's list of pieces, everything counts as changed.
"""

import argparse
import hashlib
import json
import mmap
import random
import re
import struct
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass, field
from itertools import zip_longest
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent.parent
RECORD = HERE / "checks/last-passed.json"
KNOWN = HERE / "checks/failed-matches"
CRATES = {
    "halo1": "hn-h1",
    "halo2": "hn-h2",
    "halo3": "hn-h3",
    "halo3odst": "hn-odst",
    "haloreach": "hn-reach",
    "halo4": "hn-h4",
    "groundhog": "hn-groundhog",
}
ENGINES = {
    "h1-objs": "halo1",
    "h2-objs": "halo2",
    "h3-objs": "halo3",
    "odst-objs": "halo3odst",
    "reach-objs": "haloreach",
    "h4-objs": "halo4",
    "gh-objs": "groundhog",
}
# The match of each game that starts three times, at last without Apple's compiler, and its kind. Others in final-gate.zsh.
OTHERS = 40  # matches with random buttons for the games that are not played on every map, those that once failed among them
THRICE = {
    "halo1": ("h1-mp-4p", "versus"),
    "halo2": ("h2-33-view", "campaign"),
    "halo3": ("h3-coop-4p", "campaign"),
    "halo3odst": ("odst-ff-4p", "firefight"),
    "haloreach": ("reach-mp-4p", "versus"),
    "halo4": ("h4-mp-4p", "versus"),
    "groundhog": ("gh-mp-4p", "versus"),
}
# Their kinds count as played too: the recording of the original game, Forge maps saved and loaded.
HALO3 = {"versus", "forge"}
SAVES = (("halo1", "halo2"), ("halo3", "halo3odst", "haloreach", "halo4"))  # steps by the clock; steps by the app


@dataclass
class Change:
    """Why a game is played, in words, and whether all its maps are."""

    why: list[str] = field(default_factory=list)
    every_map: bool = False
    engine: bool = False
    code: bool = False


@dataclass
class Plan:
    games: list[str] = field(default_factory=list)  # names in final-gate.zsh
    saves: list[str] = field(default_factory=list)
    matches: list[tuple[str, str]] = field(default_factory=list)  # known, must, owed or more; and which


# --- What changed -----------------------------------------------------------------------------------------------------


def pieces(file: Path) -> set[bytes]:
    """Each pipeline of one package: how it draws and its shaders, without its name, which may hold a running number.
    The file: crates/hn-shaders/src/package.rs."""
    with file.open("rb") as opened, mmap.mmap(opened.fileno(), 0, access=mmap.ACCESS_READ) as data:
        if data[:8] != b"HNSHADE1":
            raise ValueError(f"{file}: not a package that this script can read")
        at = 40

        def u32() -> int:
            nonlocal at
            at += 4
            return struct.unpack_from("<I", data, at - 4)[0]

        def skip(count: int) -> None:
            nonlocal at
            at += count

        def option(count: int) -> None:
            skip(1 + count * data[at])

        functions = []
        for _ in range(u32()):
            skip(u32())  # the name
            begin = at
            skip(16 + 6 * 4 + 2 * 4)
            skip(16 * u32())
            skip(u32())
            functions.append(hashlib.sha256(data[begin:at]).digest())
        found = set()
        for _ in range(u32()):
            for _ in range(u32()):
                skip(u32())
            begin = at
            skip(1)
            if data[at - 1] == 0:
                skip(16)
            else:
                skip(16)
                option(16)
                for _ in range(u32()):
                    skip(u32())
                    skip(5 * 4 + 1)
                skip(4 * u32())
                skip(4 * 4 + 2)
                skip((1 + 7 * 4) * u32())
                skip(1)
            drawn = data[begin:at]
            skip(1)
            if data[at - 1] == 0:
                shaders = [functions[u32()]]
                rest = b""
            else:
                shaders = [functions[u32()]]
                skip(1)
                if data[at - 1]:
                    shaders.append(functions[u32()])
                begin = at
                skip((1 + 8 * 4) * u32())
                skip(2 * 4 + 1)
                rest = data[begin:at]
            found.add(hashlib.sha256(b"".join([drawn, *shaders, rest])).digest()[:8])
        if at != len(data):
            raise ValueError(f"{file}: read to {at} of {len(data)} bytes")
        return found


def digest(folder: Path) -> bytes:
    """All pieces of one game, sorted, eight bytes each."""
    files = sorted(folder.rglob("*.package"))
    if not files:
        raise ValueError(f"{folder}: no package")
    return b"".join(sorted(set().union(*map(pieces, files))))


def compared(old: bytes | None, new: bytes) -> tuple[int, int]:
    """How many pieces are gone, and how many are new. Without the old list: all are gone."""
    if old is None:
        return len(new) // 8, 0
    was, now = ({all_of[k : k + 8] for k in range(0, len(all_of), 8)} for all_of in (old, new))
    return len(was - now), len(now - was)


def crate_users() -> dict[str, set[str]]:
    """The games whose own crate is this one or needs it."""
    needs = {f.parent.name: set(re.findall(r"^(hn-[a-z0-9-]+)", f.read_text(), re.MULTILINE)) for f in HERE.glob("crates/*/Cargo.toml")}
    own = set(CRATES.values())
    users: dict[str, set[str]] = {crate: set() for crate in own}
    for game, crate in CRATES.items():
        todo = [crate]
        while todo:
            one = todo.pop()
            if one in own and game not in users[one]:
                users[one].add(game)
                todo += needs.get(one, ())
    return users


def touched(path: str, users: dict[str, set[str]]) -> set[str]:
    """The games that a changed file can change. A file that nobody knows here changes all of them."""
    parts = path.split("/")
    if parts[0] in ("checks", "docs", "offline", "referee", "tools", "work", ".githooks") or path in (
        *("AGENTS.md", "CLAUDE.md", "PROMPT.md", "README.md", ".gitignore"),
    ):
        return set()
    if parts[0] == "crates" and len(parts) > 2:
        if {"tests", "examples"} & set(parts[2:-1]) or parts[-1] == "tests.rs" or parts[-1] == "README.md":
            return set()
        return set(users.get(parts[1], CRATES))
    return set(CRATES)


def changed_files(commit: str) -> list[str] | None:
    """Everything that is not as it was at `commit`, committed or not. None: that commit is not here."""
    git = ["git", "-C", str(HERE)]
    since = subprocess.run([*git, "diff", "--name-only", "--no-renames", commit, "--"], check=False, capture_output=True, text=True)
    new = subprocess.run([*git, "ls-files", "--others", "--exclude-standard"], check=True, capture_output=True, text=True)
    return None if since.returncode else sorted({*since.stdout.splitlines(), *new.stdout.splitlines()})


def changes(
    was: dict[str, dict[str, str]], now: dict[str, dict[str, str]], counts: dict[str, tuple[int, int]], files: list[str] | None
) -> dict[str, Change]:
    found = {game: Change() for game in CRATES}
    users = crate_users()
    own: dict[str, int] = {}
    shared = 0
    for path in files or []:
        games = touched(path, users)
        shared += games == set(CRATES)
        for game in games if games != set(CRATES) else ():
            own[game] = own.get(game, 0) + 1
    for game, change in found.items():
        gone, more = counts[game]
        if gone:
            change.why.append(f"{gone:,} pieces gone or other than before")
        if more:
            change.why.append(f"{more:,} new pieces")
        if was.get(game, {}).get("engine") != now[game]["engine"]:
            change.why.append("another converted engine")
            change.engine = True
        change.every_map = bool(gone) or change.engine
        change.code = change.engine or game in own or bool(shared) or files is None
        if game in own:
            change.why.append(f"{own[game]} files of its own code")
        if shared:
            change.why.append(f"{shared} files of shared code")
        if files is None:
            change.why.append("nobody knows the code of the last version")
            change.every_map = True
    return found


# --- What is played ---------------------------------------------------------------------------------------------------


def kind_of(name: str) -> tuple[str, str]:
    """halo4-spartan-ops-148: Halo 4, Spartan Ops."""
    game, kind = name.split("-")[:2]
    return game, "spartan-ops" if kind == "spartan" else kind


def pick(found: dict[str, Change], maps: list[str], known: list[str], owed: list[str], rng: random.Random) -> Plan:
    """`maps`: GAME-KIND-MAP, everything the lobby offers. Each kind of each changed game is in the plan, or this stops."""
    plan = Plan()
    games = [game for game, change in found.items() if change.why]
    code = [game for game in games if found[game].code]
    for game in games:
        plan.games += [THRICE[game][0]] if game in code else []
        plan.games += {"halo2": ["h2-33-still"], "halo3": ["referee"]}.get(game, [])
    old = [name for name in known if name.split("-")[0] in games]
    plan.matches += [("known", name) for name in old]
    seen = {kind_of(name) for name in old} | {(game, THRICE[game][1]) for game in code}
    if "halo3" in code:
        seen |= {("halo3", kind) for kind in HALO3}
    left = rng.sample(sorted(maps), len(maps))
    chosen = [name for name in owed if name in maps]
    seen_after = seen | {kind_of(name) for name in chosen}
    for game, kind in sorted({kind_of(name) for name in maps}):
        if game in games and (game, kind) not in seen_after:
            one = next(name for name in left if name.startswith(f"{game}-{kind}-"))
            plan.matches.append(("must", one))
    must = {name for _, name in plan.matches}
    plan.matches += [("owed", name) for name in chosen]
    every = [name for name in left if found[name.split("-")[0]].every_map]
    plan.matches += [("owed", name) for name in every if name not in must and name not in chosen]
    there = {name for _, name in plan.matches}
    piles = [[name for name in left if name.startswith(f"{game}-") and name not in there] for game in games]
    others = [name for turn in zip_longest(*piles) for name in turn if name]  # the games in turn
    already = sum(not found[name.split("-")[0]].every_map for _, name in plan.matches)
    plan.matches += [("more", name) for name in others[: max(OTHERS - already, 10)]]
    # A checkpoint: the engine makes it, shared code keeps it. crates/hn-h1 and the other games' own have no part in it.
    plan.saves = [game for game in games if found[game].engine and any(game in way for way in SAVES)]
    for way in SAVES if games else ():
        if not set(way) & set(plan.saves):
            plan.saves.append(rng.choice(way))
    covered = seen_after | {kind_of(name) for kind, name in plan.matches if kind != "more"}
    lost = [f"{game}-{kind}" for game, kind in {kind_of(m) for m in maps} if game in games and (game, kind) not in covered]
    lost += [game for game in games if not any(m.startswith(f"{game}-") for m in maps)]
    if lost:
        raise SystemExit(f"FAILED: a changed game would be left out: {', '.join(sorted(lost))}")
    return plan


def said(found: dict[str, Change], plan: Plan, since: str) -> str:
    lines = [f"since {since}:"]
    for game, change in found.items():
        lines.append(f"  {game}: {'; '.join(change.why) or 'nothing changed'}{', so every map' * change.every_map}")
    count = {kind: sum(k == kind for k, _ in plan.matches) for kind in ("known", "must", "owed", "more")}
    lines.append(f"started three times: {' '.join(plan.games) or 'nothing'}; checkpoints: {' '.join(plan.saves) or 'nothing'}")
    lines.append(
        f"random buttons: {count['known']} that once failed, {count['must']} for kinds nobody else plays, "
        f"{count['owed']} owed, {count['more']} others"
    )
    same = [game for game, change in found.items() if not change.why]
    lines.append(f"LEFT OUT, because nothing in them changed: {' '.join(same) or 'no game'}")
    part = [game for game, change in found.items() if change.why and not change.every_map]
    lines.append(f"LEFT OUT, because no old piece and no engine changed: the sweep of every map of {' '.join(part) or 'no game'}")
    return "\n".join(lines) + "\n"


def make(app: Path, out: Path, seed: int, libraries: list[Path]) -> None:
    """OUT is build/final/passed/APP/plan. The lists of pieces lie in build/final/pieces, by their sums."""
    sys.path.append(str(HERE / "checks"))
    offers = subprocess.run(
        [sys.executable, HERE / "checks/random-play.py", app, "--list"], check=True, capture_output=True, text=True
    ).stdout.split()
    record: dict[str, Any] = json.loads(RECORD.read_text()) if RECORD.is_file() else {"commit": "", "games": {}, "owed": []}
    out.mkdir(parents=True, exist_ok=True)
    with ProcessPoolExecutor(4) as pool:
        digests = dict(zip(CRATES, pool.map(digest, [app / "Contents/Resources/Pipelines" / game for game in CRATES]), strict=True))
    engines: dict[str, list[str]] = {game: [] for game in CRATES}
    for file in sorted(libraries):
        whose = next((ENGINES[p] for p in file.parts if p in ENGINES), None)
        for game in [whose] if whose else CRATES:
            engines[game].append(hashlib.sha256(file.read_bytes()).hexdigest())
    now, counts = {}, {}
    for game, new in digests.items():
        now[game] = {"pieces": hashlib.sha256(new).hexdigest(), "engine": hashlib.sha256("".join(engines[game]).encode()).hexdigest()}
        was = record["games"].get(game, {}).get("pieces", "")
        kept = out.parents[2] / "pieces" / was[:16]
        old = kept.read_bytes() if was and kept.is_file() else None
        counts[game] = compared(old if old is not None and hashlib.sha256(old).hexdigest() == was else None, new)
        mine = out.parents[2] / "pieces" / now[game]["pieces"][:16]
        mine.parent.mkdir(exist_ok=True)
        mine.write_bytes(new)
    found = changes(record["games"], now, counts, changed_files(record["commit"]) if record["commit"] else None)
    plan = pick(found, offers, sorted(f.stem for f in KNOWN.glob("*.csv")), record["owed"], random.Random(seed))
    (out / "games").write_text("\n".join(plan.games))
    (out / "saves").write_text("\n".join(plan.saves))
    (out / "halo3").write_text("forge\nfilms" if found["halo3"].code else "")
    (out / "matches").write_text("".join(f"{kind} {name}\n" for kind, name in plan.matches))
    (out / "digests").write_text(json.dumps(now))
    (out / "said.txt").write_text(said(found, plan, record["commit"][:7] or "nothing"))
    print((out / "said.txt").read_text(), end="")


def owed(matches: str, done: str) -> list[str]:
    return [line.split()[1] for line in matches.splitlines() if line.startswith("owed ") and line.split()[1] not in done.split()]


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    todo = parser.add_subparsers(dest="todo", required=True)
    one = todo.add_parser("plan")
    one.add_argument("app", type=Path)
    one.add_argument("out", type=Path)
    one.add_argument("--seed", type=int, required=True)
    one.add_argument("libraries", type=Path, nargs="+")
    two = todo.add_parser("passed")
    two.add_argument("out", type=Path)
    two.add_argument("commit")
    two.add_argument("done", type=Path)
    asked = parser.parse_args()
    if asked.todo == "plan":
        make(asked.app, asked.out, asked.seed, asked.libraries)
        return 0
    left = owed((asked.out / "matches").read_text(), asked.done.read_text())
    record = {"commit": asked.commit, "games": json.loads((asked.out / "digests").read_text()), "owed": left}
    RECORD.write_text(json.dumps(record, indent=1) + "\n")
    print(f"written down as passed: {asked.commit[:7]}, {RECORD.relative_to(HERE)}: commit it. Maps owed to the next round: {' '.join(left) or 'none'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
