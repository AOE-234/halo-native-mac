#!/usr/bin/env python3
"""Plays matches with random buttons, unseen and silent, to find stops before a player does. Exit 0: every match ended well.

usage: checks/random-play.py [APP] [--matches 8 | --all] [--only TEXT]... [--steps 1500] [--players N] [--seed N]
       checks/random-play.py [APP] --known             only the matches that once failed (checks/failed-matches)
       checks/random-play.py [APP] --replay FOLDER     the same match with the same buttons once more
       checks/random-play.py [APP] --plan FILE         these matches in this order, as checks/changed.py picks them
       checks/random-play.py [APP] --list              every map and kind there is, by name. Plays nothing
       --workers N    how many at a time, 1 to 4 (4)
       --until TIME   seconds since 1970: after that only the plan's `known` and `must` begin; what is left is named
       --done FILE    names of matches that have passed. They are left out, and those that pass now are added
APP is a finished `Halo Native.app` (default: build/final). The other checks stand still or follow one short script. This
one scopes, throws, shoots, drives and turns at the wrong moment, as people do (report 96).

Every match has a random kind, rule, layout, graphics quality and number of players, one to four. Four are played at a time, each worker
with an app copy, private folders and a game slot of its own, no network, no Rosetta and no right to write into the
player's folders. Nothing is timed. A match fails if it does not end well, and also if it was silent, stood still or drew
with errors (`judged` in checks/lib/common.zsh). Every log stays in build/random-play/SEED/NAME, of a failed match also
its buttons. The same --seed gives the same matches and buttons. Eight matches take about two minutes; --all plays every
map of every game once in each of versus, Firefight, campaign, Spartan Ops and Forge: once before a release.
--only takes the matches whose name contains TEXT, such as haloreach-firefight-211, and goes round again with other
buttons until there are enough. What is drawn, the app's own lobby offers.
In a mission of Halo CE or Halo 2 player 1 also presses View twice, which changes the graphics, with a picture after each.

A match that stops the game is written into checks/failed-matches, words and buttons. Those are played first, every time,
so a second try with other matches cannot pass over it. Commit the new file with the repair; never take one out.
Nothing here is expected to crash: a stop is an exit code.
"""

import argparse
import json
import os
import random
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from itertools import pairwise, zip_longest
from pathlib import Path
from queue import Empty, Queue
from typing import Any

# Also when this file is loaded from another place, as checks/guards.py does.
sys.path.append(str(Path(__file__).resolve().parent))
from lib import random_buttons

HERE = Path(__file__).resolve().parent.parent
HALO = Path.home() / "Desktop/Projects/Halo"
COLLECTION = HALO / "Library/Halo The Master Chief Collection"
FRESH = HERE / "tools/step0-shaders/fresh-app.sh"
COMMON = HERE / "checks/lib/common.zsh"
KNOWN = HERE / "checks/failed-matches"
WORKERS = 4
buttons, script = random_buttons.buttons, random_buttons.script  # checks/guards.py reads both here

# Missions whose opening film lasts minutes mostly begin at a later rally point, as in checks/final-gate.zsh. One in three
# begins with the film: Halo 4 stopped where a match ended in one (report 92), and no check had ever stood in a film.
LONG_FILMS = ("halo3odst", "haloreach", "halo4")
TWO_GRAPHICS = ("halo1", "halo2")
VIEWS = (900, 1200)
QUALITIES = (0, 1, 2)  # all that the lobby offers: Options::QUALITY_NAMES in crates/hn-menu/src/catalog.rs


def build_folder() -> Path:
    # HN_BUILD: another build folder, for work beside others.
    if own := os.environ.get("HN_BUILD"):
        return Path(own).resolve()
    git = ["git", "-C", str(HERE), "rev-parse", "--path-format=absolute", "--git-common-dir"]
    return Path(subprocess.check_output(git, text=True).strip()).parent / "build"


def offers(program: Path) -> list[dict[str, Any]]:
    """What the lobby of this app offers, one rule on one map each, with its layouts and numbers of players. By the
    lobby's own code, so that nothing is played here that a player cannot choose (crates/hn-menu/src/offers.rs)."""
    with tempfile.TemporaryDirectory(prefix="offers-") as private:
        ask = [program, "offers", "--game", COLLECTION, "--private", private]
        done = subprocess.run([str(w) for w in ask], check=False, capture_output=True, text=True)
    found = json.loads(done.stdout) if done.returncode == 0 else []
    if not found:
        why = (done.stderr.strip().splitlines() or ["no words"])[0]
        sys.exit(f"{program} does not say what its lobby offers (older than 28 December 2026?): {why}")
    return found


def matches(offered: list[dict[str, Any]], rng: random.Random) -> list[dict[str, Any]]:
    """Every map of every game once as versus, Firefight, mission, Spartan Ops and Forge, each with a random rule."""
    places: dict[tuple[str, str, str], list[dict[str, Any]]] = {}
    for offer in offered:
        places.setdefault((offer["game"], offer["mode"], offer["map"]), []).append(offer)
    found: dict[tuple[str, str, str], list[dict[str, Any]]] = {}
    for (game, mode, place), rules in places.items():
        rule = rng.choice(rules)
        kind = "versus" if rule["modeNumber"] == 3 and mode != "forge" else mode
        late = mode == "campaign" and game in LONG_FILMS and rng.random() < 2 / 3
        match = {
            "name": f"{game}-{kind}-{place}",
            "game": game,
            "kind": kind,
            "mode": rule["modeNumber"],
            "map": rule["mapNumber"],
            "insertion": 1 if late else rule["insertion"],
            "variant": rule["rule"],
            "layout": rng.choice(rule["layouts"]),
            "mission": rule["mission"],
            "players": rule["players"],
            "said": f"{rule['gameName']}, {rule['mapName']}, {rule['ruleName']}",
        }
        found.setdefault((game, kind, place), []).append(match)
    return [rng.choice(same) for same in found.values()]


def seats(match: dict[str, Any], wish: int) -> int:
    """How many play: the wish, or the nearest number that the lobby offers. Nobody plays versus alone here."""
    alone = match["kind"] != "versus"
    return min((n for n in match["players"] if n > 1 or alone), key=lambda n: abs(n - wish))


def pick(offered: list[dict[str, Any]], only: list[str], count: int, rng: random.Random) -> list[dict[str, Any]]:
    """`count` matches, the games in turn, each game's maps in a random order. Round again with other rules if too few."""
    picked: list[dict[str, Any]] = []
    while len(picked) < count:
        piles: dict[str, list[dict[str, Any]]] = {}
        for match in wanted(offered, only, rng):
            piles.setdefault(match["game"], []).append(match)
        turns = [rng.sample(pile, len(pile)) for pile in rng.sample(list(piles.values()), len(piles))]
        picked += [match for turn in zip_longest(*turns) for match in turn if match]
    return picked[:count]


def wanted(offered: list[dict[str, Any]], only: list[str], rng: random.Random) -> list[dict[str, Any]]:
    found = [m for m in matches(offered, rng) if not only or any(text in m["name"] for text in only)]
    if not found:
        sys.exit(f"no match is called {' or '.join(only)}")
    return found


def words(match: dict[str, Any], players: int, steps: int, seed: int, quality: int) -> list[str]:
    said = ["--engine", match["game"], "--smooth", "--mode", match["mode"], "--map", match["map"]]
    said += ["--insertion", match["insertion"], "--mission", match["mission"], "--players", players]
    said += ["--seed", seed, "--end-tick", steps, "--width", 1280, "--height", 720, "--quality", quality]
    if match["game"] in TWO_GRAPHICS and match["kind"] == "campaign" and steps > VIEWS[1] + 200:
        said += ["--shots", ",".join(str(view + 180) for view in VIEWS)]
    if match["variant"]:
        said += ["--variant", match["variant"]]
    if match["layout"]:
        said += ["--layout", match["layout"]]
    return [str(w) for w in said]


def known(name: str, said: list[str], buttons: str) -> str:
    """One match as it stands in checks/failed-matches, without the names of shaders. The game leaves out lines with #."""
    name = re.sub(r"\b[0-9a-f]{32}\b", "...", name)[:200]
    return f"# {name}\n# words: {shlex.join(said)}\n{buttons}"


def words_of(text: str) -> list[str]:
    line = next(line for line in text.splitlines() if line.startswith("# words: "))
    return shlex.split(line.removeprefix("# words: "))


def box(run: Path) -> Path:
    file = run / "box.sb"
    file.write_text(
        "(version 1) (allow default) (deny network*)\n"
        "(deny process-exec* file-read-data"
        ' (subpath "/Library/Apple/usr/libexec/oah") (subpath "/usr/libexec/rosetta"))\n'
        f'(deny file-write* (subpath "{HALO}") (subpath "{Path.home() / "Desktop/Games"}"))\n'
    )
    return file


def out_of_time(lines: list[str], steps: int) -> tuple[str, bool]:
    """Of a match that the clock ended: what to say, and whether it is bad (too few steps in all, never back at an
    earlier step, or standing still at the end). The app writes its step every five seconds."""
    played = next((m for line in lines if (m := re.match(r"played (\d+) .*; the time asked for;", line))), None)
    if not played:
        return "", False
    seen = [int(step) for step in re.findall(r"Playing, step (\d+)", "\n".join(lines))]
    back = sum(b < a for a, b in pairwise(seen))
    still = len(set(seen[-3:])) < 2
    said = f"ended by the clock, {played[1]} steps, went back {back} times{', then stood still' * still}"
    return said, int(played[1]) < steps or not back or still


def judged(engine: str, log: Path) -> str:
    """What is wrong with a match that ended well, or nothing. The same rules as in the other checks."""
    words = ["zsh", "-c", 'source "$1"; judged "$2" "$3"', "judged", str(COMMON), engine, str(log)]
    done = subprocess.run(words, check=False, capture_output=True, text=True)
    return "" if done.returncode == 0 else (done.stdout + done.stderr).strip() or "not judged"


def play(app: Path, copy: Path, run: Path, said: list[str], limit: int, workers: int) -> tuple[bool, str, bool]:
    """Plays `run`/input.csv. Whether it was good, the program's own last words, and whether the game itself stopped."""
    # A new one for every match, and gone after it. One that lies there already is somebody's, with saves in it.
    with tempfile.TemporaryDirectory(prefix="private-", dir=run, ignore_cleanup_errors=True) as private:
        return play_in(Path(private), app, copy, run, said, limit, workers)


def play_in(
    private: Path, app: Path, copy: Path, run: Path, said: list[str], limit: int, workers: int
) -> tuple[bool, str, bool]:
    parts = app / "Contents/Resources"
    command = ["perl", "-e", "alarm shift; exec @ARGV", limit, FRESH, "run", copy, run / "out", box(run)]
    command += ["play", "--strict", "--mute", "--game", COLLECTION, "--private", private]
    command += ["--archive", parts / "Pipelines", "--fonts", parts / "Fonts"]
    # The same buttons may kill after every checkpoint, for ever.
    command += ["--input", run / "input.csv", *said, "--seconds", limit - 195]
    if "--shots" in said:
        command += ["--frames", run / "frames"]
    slot = ["zsh", HERE / "tools/game-slot.zsh", "--max", workers, "--wait", 7200, "--"]
    code = subprocess.run([str(w) for w in slot + command], check=False, capture_output=True, text=True).returncode
    log = run / "out.log"
    lines = log.read_text(errors="replace").splitlines() if log.exists() else []
    end = next((s for s in reversed(lines) if re.match(r"(stop|stopped|FAIL|\[app\] [A-Z])", s)), "no words")
    # Out of lives or time, or at the end of a mission: the app takes that as an ordinary end too (hn-app, `watch`), and
    # tells its last figures as after any other.
    # The highest step, not the last: behind a mission's end Halo 4 counts from the beginning again.
    steps = max(map(int, re.findall(r"Playing, step (\d+)", "\n".join(lines))), default=0)
    itself = end.strip() == "stopped: the match ended by itself, reason 0" and steps >= 600
    if code == 0 or itself:
        wrong = judged(said[said.index("--engine") + 1], log)
        again, bad = out_of_time(lines, int(said[said.index("--end-tick") + 1]))
        return not (wrong or bad), wrong or again or end, False
    # 75: no game slot, so nothing was played.
    return False, end if code != 142 else f"did not end within {limit} s; {end}", code != 75 and bool(lines)


def reports() -> set[str]:
    # Restarts of the graphics chip are reported in the system's folder.
    folders = (Path.home() / "Library/Logs/DiagnosticReports", Path("/Library/Logs/DiagnosticReports"))
    ours = re.compile(r"(probe|hn-|Halo Native|MTLCompiler|gpuEvent)")
    return {f.name for folder in folders for f in folder.glob("*") if ours.match(f.name)}


def clean(copy: Path) -> None:
    """The app copy that this run made, and its Metal cache, by their exact names."""
    cache = subprocess.check_output(["getconf", "DARWIN_USER_CACHE_DIR"], text=True).strip()
    if copy.suffix == ".app" and copy.stem.startswith("local.halonative."):
        shutil.rmtree(Path(cache) / copy.stem, ignore_errors=True)
        shutil.rmtree(copy, ignore_errors=True)


def planned(plan: str, offered: list[dict[str, Any]], rng: random.Random) -> tuple[list[str], list[tuple[str, dict[str, Any]]]]:
    """Of a plan: the matches that once failed, and the others in their order. A name that the lobby does not have stops."""
    lines = [line.split() for line in plan.splitlines()]
    there = {match["name"]: match for match in matches(offered, rng)}
    old = [name for kind, name in lines if kind == "known"]
    new = [(kind, name) for kind, name in lines if kind != "known"]
    if strange := [name for _, name in new if name not in there] + [name for name in old if not (KNOWN / f"{name}.csv").is_file()]:
        sys.exit(f"no match is called {' or '.join(strange)}")
    return old, [(kind, there[name]) for kind, name in new]


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    parser.add_argument("app", nargs="?", type=Path)
    parser.add_argument("--matches", type=int, default=8)
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--steps", type=int, default=1500)
    parser.add_argument("--seed", type=int, default=int(time.time()))
    parser.add_argument("--only", action="append", default=[])
    parser.add_argument("--players", type=int, choices=range(1, 5))
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--known", action="store_true")
    parser.add_argument("--plan", type=Path)
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--until", type=float, default=float("inf"))
    parser.add_argument("--done", type=Path)
    parser.add_argument("--workers", type=int, choices=range(1, WORKERS + 1), default=WORKERS)
    asked = parser.parse_args()
    app: Path = (asked.app or build_folder() / "final/Halo Native.app").resolve()
    program = app / "Contents/MacOS/Halo Native"
    if not program.is_file():
        parser.error(f"no app at {app}")

    if asked.list:
        print(*sorted({match["name"] for match in matches(offers(program), random.Random(asked.seed))}), sep="\n")
        return 0

    out = build_folder() / "random-play" / str(asked.seed)
    out.mkdir(parents=True, exist_ok=True)
    before = reports()
    todo: Queue[tuple[Path, list[str], str, str, bool]] = Queue()
    done = set(asked.done.read_text().split()) if asked.done and asked.done.is_file() else set()

    def add(name: str, said: list[str], rows: str, about: str = "", mark: str = "", late: bool = True) -> None:
        run = out / name
        run.mkdir(parents=True, exist_ok=True)
        (run / "input.csv").write_text(rows)
        (run / "words.txt").write_text("\n".join(said) + "\n")
        todo.put((run, said, name + about, mark, late))

    rng = random.Random(asked.seed)
    offered = [] if asked.replay or asked.known else offers(program)
    plan: list[tuple[str, dict[str, Any]]] = []
    old = [] if asked.replay or asked.only else sorted(KNOWN.glob("*.csv"))
    if asked.plan:
        names, plan = planned(asked.plan.read_text(), offered, rng)
        old = [KNOWN / f"{name}.csv" for name in names if name not in done]
        plan = [(kind, match) for kind, match in plan if match["name"] not in done]
        if not old and not plan and done:
            print("RESULT: PASS, every match of the plan has passed before")
            return 0
    for file in old:
        text = file.read_text()
        add(f"known-{file.stem}", words_of(text), text, mark=file.stem, late=False)
    played = ""
    if asked.replay:
        folder = asked.replay.resolve()
        todo.put((folder, (folder / "words.txt").read_text().splitlines(), folder.name, "", False))
    elif not asked.known:
        every = len(matches(offered, random.Random(asked.seed)))
        if asked.plan:
            chosen = [match for _, match in plan]
        else:
            chosen = wanted(offered, asked.only, rng) if asked.all else pick(offered, asked.only, asked.matches, rng)
        must = {match["name"] for kind, match in plan if kind == "must"}
        played = f", {len({match['name'] for match in chosen})} of {every} maps and kinds"
        for k, match in enumerate(chosen):
            players = seats(match, asked.players or rng.choice([1, 2, 3, 4]))
            quality = rng.choice(QUALITIES)
            name = f"{k:03}-{match['name']}-quality{quality}-{players}p"
            said = words(match, players, asked.steps, rng.randint(1, 2**31), quality)
            views = VIEWS if "--shots" in said else ()
            rows = script(players, asked.steps, f"{asked.seed}/{name}", views)
            add(name, said, rows, f" ({match['said']})", match["name"], match["name"] not in must)
    total = todo.qsize()
    # Nothing that went wrong, because nothing was played, is no pass. The kept matches are in git and never taken out.
    if not total or not (old or asked.replay or asked.only or asked.plan):
        print(f"RESULT: FAIL, nothing to play: {total} matches, {len(old)} that once failed in {KNOWN}")
        return 1
    print(f"{total} matches of {app}, {len(old)} that once failed first, seed {asked.seed}{played}", flush=True)

    failed: list[str] = []
    ended: list[str] = []
    late_ones: list[str] = []
    said_lock = threading.Lock()

    def worker() -> None:
        made = subprocess.check_output([str(FRESH), "make", str(out), str(program)], text=True)
        copy = Path(made.strip())
        try:
            while True:
                try:
                    run, said, name, mark, late = todo.get_nowait()
                except Empty:
                    return
                if late and time.time() > asked.until:
                    late_ones.append(mark)
                    shutil.rmtree(run)  # only the buttons that nobody pressed
                    continue
                steps = int(said[said.index("--end-tick") + 1])
                good, end, stopped = play(app, copy, run, said, 240 + steps // 20, asked.workers)
                with said_lock:
                    ended.append(name)
                    why = "" if good and not end.startswith(("stopped", "ended")) else ": " + end[:400]
                    print(f"{'PASS' if good else 'FAIL'} {name}{why}", flush=True)
                    if not good:
                        failed.append(name)
                    elif asked.done and mark:
                        with asked.done.open("a") as passed:
                            passed.write(f"{mark}\n")
                if asked.replay:
                    continue
                if good:
                    # The log stays, for whoever wants to look up sound, pictures or pace. Seed and words give the buttons.
                    for left in ("input.csv", "box.sb", "out.compiles.txt"):
                        (run / left).unlink(missing_ok=True)
                elif stopped and not run.name.startswith("known-"):
                    file = KNOWN / f"{run.name[4:]}-{asked.seed}.csv"
                    KNOWN.mkdir(exist_ok=True)
                    file.write_text(known(f"{app.parent.name}, {end}", said, (run / "input.csv").read_text()))
                    print(f"     now in {file.relative_to(HERE)}: commit it with the repair", flush=True)
        finally:
            clean(copy)

    workers = [threading.Thread(target=worker) for _ in range(min(asked.workers, total))]
    for one in workers:
        one.start()
    for one in workers:
        one.join()
    for folder in (out / "apps", out):
        if folder.is_dir() and not any(folder.iterdir()):
            folder.rmdir()
    time.sleep(2)
    new = sorted(reports() - before)
    if new:
        print("new crash reports:", *new)
    if late_ones:
        print(f"not begun, the time was over: {len(late_ones)} matches")
    if len(ended) + len(late_ones) != total or not ended:
        print(f"RESULT: FAIL, only {len(ended)} of {total} matches were played. See above for why.")
        return 1
    if failed or new:
        print(f"RESULT: FAIL, {len(failed)} of {total}. Kept in {out}; once more: --replay {os.path.relpath(out)}/NAME")
        return 1
    print(f"RESULT: PASS, {len(ended)} matches, {len(old)} of them once failed{played}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
