#!/usr/bin/env python3
"""The one visible run for the match's window (work/reports/108-window-at-once.md). Silent, offline, 15 minutes at most.

usage: run.py dry                     shows nothing: files, scripts, limits, and a pretended pass through every scene
       run.py go --screen NAME        ON THE SCREEN, once, only on the leader's word. NAME: builtin (as a word), or an
                                      external screen by its own name, as "DELL S2725QS"

It starts only between 5:30 and 6:40 AM, on that one screen, if it is on, unlocked and nobody's; after three minutes in
which nobody touched the Mac; with no controller connected, no game open and no question of macOS on the screen. It takes
the screen lock, the build lock (--exclusive) and every game slot. It ends by itself at a touch, a new controller, a change
of the screens, a question of macOS, anything of ours that stops unexpectedly, after 15 minutes, and at 6:58 AM. It wakes,
sets and unlocks nothing. Pictures: only of our own windows.
"""

import argparse
import csv
import ctypes
import datetime
import itertools
import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
WORK = ROOT / "build/window"
MAIN = Path.home() / "Desktop/Projects/halo-native/build"
HALO = Path.home() / "Desktop/Projects/Halo"
LOCK = Path.home() / "bin/build-lock.zsh"
APP = WORK / "app/Halo Window Test.app"
PROGRAM = APP / "Contents/MacOS/Halo Native"
LOOK = WORK / "look"
READY = WORK / "ready"
FIRST, LAST_START, HARD_END = datetime.time(5, 30), datetime.time(6, 40), datetime.time(6, 58)
LONGEST = 15 * 60.0
ALONE = 180.0
CG = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
CG.CGEventSourceSecondsSinceLastEventType.argtypes = [ctypes.c_int32, ctypes.c_uint32]
CG.CGEventSourceSecondsSinceLastEventType.restype = ctypes.c_double
CG.CGPreflightScreenCaptureAccess.restype = ctypes.c_bool

A, UP, DOWN, LEFT, MENU, RB = 0x1000, 1, 2, 4, 0x10, 0x200
Press = tuple[int, int, int]  # moment in ms, button, how long it is held
LEAVE = [(0, MENU, 200), (800, UP, 200), (1400, A, 1200)]
RESTART = [(0, MENU, 200), (800, UP, 200), (1200, UP, 200), (1800, A, 1200)]
QUIT = [(0, DOWN, 100), (200, DOWN, 100), (400, LEFT, 100), (600, A, 100), (1000, UP, 100), (1200, A, 1400)]


def at(t: int, what: list[Press]) -> list[Press]:
    return [(t + ms, button, held) for ms, button, held in what]


@dataclass
class Scene:
    name: str
    way: str
    asks: str
    lobby: dict[int, list[Press]]
    match: dict[int, list[Press]]
    ready: int  # So often the lobby is ready, then the scene is over.
    longest: int
    over_at: str = ""
    quits: bool = False
    measure: int = -1  # In this match nothing looks at the screen for 12 s: its pictures are counted.
    shots: tuple[int, ...] = ()
    env: dict[str, str] = field(default_factory=dict)
    restarts: tuple[int, ...] = ()


WAY = "over-direct-minimum-3"
JOIN, PLAY = (1000, A, 200), (15000, A, 200)


def evening(name: str) -> Scene:
    """Loaded ahead, 13 s of play, Restart, Return; loaded ahead again, over by itself; back in the lobby."""
    return Scene(
        name, WAY, "Play loaded ahead, 120 a second, Restart, Return, a match that ends by itself",
        {0: [JOIN, PLAY], 2: [(17000, A, 200)], 3: []},
        {0: at(13000, RESTART), 1: at(3000, LEAVE), 2: []},
        3, 130, over_at="2:300", measure=0, shots=(0,), restarts=(0,),
    )


def short(name: str) -> Scene:
    return Scene(
        name, WAY, "Play loaded ahead and Return once more, with Apple's own display of how the picture gets to the screen",
        {0: [JOIN, PLAY], 1: []}, {0: at(5000, LEAVE)}, 2, 60, shots=(0,), env={"MTL_HUD_ENABLED": "1"},
    )


SCENES = [
    evening("1-evening"),
    Scene(
        "2-other-ways", WAY, "Play at once; while it loads; another game chosen; the lobby quit with a match waiting",
        {
            0: [JOIN, (1600, A, 200)],
            1: [(5500, A, 200)],
            2: [(14000, RB, 200), (29000, A, 200)],
            3: at(17000, QUIT),
        },
        {0: at(2500, LEAVE), 1: at(2500, LEAVE), 2: at(2500, LEAVE)}, 4, 190, quits=True,
    ),
    short("3-display"),
]

out = WORK
began = time.monotonic()
wrong: list[str] = []
mine: list[subprocess.Popen[bytes]] = []


class Stop(Exception):
    """The run ends here."""


def say(words: str) -> None:
    line = f"{time.monotonic() - began:7.2f} s  {words}"
    print(line, flush=True)
    if out != WORK:
        with (out / "time line.txt").open("a") as file:
            file.write(line + "\n")


def check(good: bool, words: str) -> None:
    if not good:
        wrong.append(words)
    say(f"{'yes' if good else 'NOT'}: {words}")


def untouched() -> float:
    return CG.CGEventSourceSecondsSinceLastEventType(1, 0xFFFFFFFF)


def read(file: Path) -> str:
    try:
        return file.read_text(errors="replace")
    except OSError:
        return ""


def looked() -> list[list[str]]:
    said = subprocess.run([LOOK, "once"], check=False, capture_output=True, text=True).stdout
    return [line.split(" ", 2) for line in said.splitlines()]


def screen_facts(rows: list[list[str]]) -> list[str]:
    return [" ".join(row) for row in rows if row[0] == "screen"]


def not_free(screen: str) -> str:
    """Why nothing may be shown now, or nothing."""
    rows = looked()
    there = screen_facts(rows)
    if len(there) != 1:
        return f"not exactly one screen is on: {there}"
    kind = "builtin" if screen == "builtin" else "external"
    if f" {kind} on " not in there[0] + " " or (kind == "external" and not there[0].endswith(f"name {screen}")):
        return f"it is not the screen that was allowed ({screen}): {there[0]}"
    if '"CGSSessionScreenIsLocked"=Yes' in subprocess.run(["ioreg", "-n", "Root", "-d1"], check=False, capture_output=True, text=True).stdout:
        return "the screen is locked"
    for word in ("question", "controller", "full"):
        if found := [" ".join(row[1:]) for row in rows if row[0] == word]:
            return {"question": "macOS asks something", "controller": "a controller is connected", "full": "another app fills the screen"}[word] + f": {found}"
    game = subprocess.run(["zsh", "-c", 'source "$1"; busy_games', "x", ROOT / "checks/lib/common.zsh"], check=False, capture_output=True, text=True).stdout.strip()
    if game:
        return f"a game is open: {game}"
    if halo := [row for row in programs() if re.search(r"/(Halo Native|probe|hn-app)$", row[2])]:
        return f"something of Halo runs: {halo}"
    if untouched() < ALONE:
        return f"somebody used the Mac {untouched():.0f} s ago"
    return ""


def programs() -> list[tuple[int, int, str]]:
    rows = subprocess.check_output(["ps", "-axo", "pid=,ppid=,comm="], text=True).splitlines()
    split = [row.strip().split(None, 2) for row in rows]
    return [(int(r[0]), int(r[1]), r[2]) for r in split if len(r) == 3]


def ours() -> list[int]:
    """Programs of the test app. It has a place of its own, so nobody else's can be among them."""
    return [pid for pid, _, name in programs() if name == str(PROGRAM)]


def end_ours() -> None:
    """Every program here was started by this run: `go` refuses to begin beside another one of this app."""
    lobby = {one.pid for one in mine}

    def there() -> set[int]:
        # Those that were started here by their number, whatever they are called.
        return {*ours(), *(one.pid for one in mine if one.poll() is None)}

    # The matches first: they save and end at once, and the lobby's window is still there.
    order = sorted(there(), key=lambda pid: pid in lobby)
    for pid in order:
        for number in (signal.SIGTERM, signal.SIGCONT):
            try:
                os.kill(pid, number)
            except ProcessLookupError:
                pass
    until = time.monotonic() + 3
    while time.monotonic() < until and there():
        time.sleep(0.05)
    for pid in there():
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    for one in mine:
        try:
            one.wait(3)
        except subprocess.TimeoutExpired:
            say(f"number {one.pid} does not end")
    mine.clear()


def reports() -> set[str]:
    folders = (Path.home() / "Library/Logs/DiagnosticReports", Path("/Library/Logs/DiagnosticReports"))
    return {f.name for folder in folders for f in folder.glob("*") if re.match(r"(?i).*(halo|probe|hn[-_]|metal|MTLCompiler|gpu|WindowServer)", f.name)}


def moments(text: str, what: str) -> list[int]:
    return [int(t) for t in re.findall(rf"{what} at (\d+)", text)]


def rows(script: dict[int, list[Press]]) -> str:
    text = ""
    for epoch, presses in script.items():
        text += f"{epoch}, 0, 0, 0x0000\n"
        text += "".join(f"{epoch}, {t}, 0, {b:#06x}\n{epoch}, {t + held}, 0, 0x0000\n" for t, b, held in presses)
    return text


def prepare(scene: Scene, folder: Path) -> list[str]:
    """The scene's files and its command."""
    folder.mkdir(parents=True)
    private = folder / "private"
    subprocess.run(["cp", "-cR", READY, private], check=True)
    (folder / "lobby.csv").write_text(rows(scene.lobby))
    (folder / "match.csv").write_text(rows(scene.match))
    box = folder / "box.sb"
    box.write_text(
        f'(version 1) (allow default) (deny network*)\n(deny file-write* (subpath "{HALO}") (subpath "{Path.home()}/Desktop/Games") '
        f'(subpath "{Path.home()}/Library/Application Support/Halo Native"))'
    )
    parts = APP / "Contents/Resources"
    words = ["sandbox-exec", "-f", box, PROGRAM, "lobby", "--strict", "--mute", "--yield", "--private", private]
    words += ["--game", HALO / "Library/Halo The Master Chief Collection", "--archive", parts / "Pipelines", "--fonts", parts / "Fonts", "--menu", parts]
    words += ["--lobby-script", folder / "lobby.csv", "--pause-script", folder / "match.csv", "--screen-mode", scene.way, "--log", private / "pictures.csv"]
    words += ["--over-at", scene.over_at] if scene.over_at else []
    # If this script and its watchdog were both gone, the lobby would still end by itself.
    return [str(w) for w in [*words, "--seconds", str(scene.longest + 10)]]


class Tracker:
    """`look track`: what covers the screen."""

    def __init__(self, file: Path) -> None:
        self.file = file
        self.one = subprocess.Popen([LOOK, "track", file], stdin=subprocess.PIPE)
        self.on = False

    def tell(self, line: str) -> None:
        if self.one.stdin:
            self.one.stdin.write((line + "\n").encode())
            self.one.stdin.flush()

    def set(self, on: bool, why: str = "") -> None:
        if on != self.on:
            self.on = on
            self.tell(f"on {why}" if on else "off")

    def close(self) -> None:
        if self.one.stdin:
            self.one.stdin.close()
        self.one.wait(3)


class Guard:
    """Ends the run. Asked all the time, but for the slow looks."""

    def __init__(self, screen: str) -> None:
        self.at_first = screen_facts(looked()) if screen else []
        self.end = min(time.monotonic() + LONGEST, time.monotonic() + seconds_to(HARD_END))
        self.next = 0.0

    def look(self, calm: bool) -> None:
        if untouched() < time.monotonic() - began:
            raise Stop("somebody touched the Mac")
        if time.monotonic() > self.end:
            raise Stop("the time is over")
        if calm or time.monotonic() < self.next:
            return
        self.next = time.monotonic() + 1.0
        now = looked()
        if screen_facts(now) != self.at_first:
            raise Stop(f"the screens have changed: {screen_facts(now)}")
        if there := [row for row in now if row[0] in ("question", "controller")]:
            raise Stop(f"macOS asks something, or a controller came: {there}")


def seconds_to(when: datetime.time) -> float:
    now = datetime.datetime.now()
    return (now.replace(hour=when.hour, minute=when.minute, second=0) - now).total_seconds()


def window_of(track: Path, pids: set[int]) -> int:
    """The number of the newest window that covers the screen and is one of these programs'."""
    for line in reversed(read(track).splitlines()):
        if (m := re.search(r"covered by (\d+) window (\d+)", line)) and int(m[1]) in pids:
            return int(m[2])
    return 0


def play(scene: Scene, guard: Guard, instead: list[str] | None = None) -> None:
    folder = out / scene.name
    command = prepare(scene, folder)
    command = instead or command
    private = folder / "private"
    log, track = folder / "lobby.log", folder / "track.txt"
    say(f"--- {scene.name}: {scene.asks}")
    tracker = Tracker(track)
    started = time.monotonic()
    (folder / "started.txt").write_text(str(int(time.time() * 1000)))
    with log.open("wb") as file:
        env = {**os.environ, **scene.env}
        lobby = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=file, stderr=subprocess.STDOUT, start_new_session=True, env=env)
    mine.append(lobby)
    tracker.set(True, "the lobby comes")
    known: list[int] = []
    shot: set[int] = set()
    asked = 0.0
    try:
        while True:
            time.sleep(0.02)
            said = read(log)
            done = len(moments(said, r"\[lobby\] ready"))
            launched = len(moments(said, r"\[lobby\] launch \w+ mode=\d+"))
            measured = read(private / f"match-{scene.measure}.log") if scene.measure >= 0 else ""
            frame = (moments(measured, r"\[app\] first game frame") or [0])[0]
            since = time.time() * 1000 - frame if frame else -1.0
            calm = 1200 <= since < 12700
            guard.look(calm)
            if calm:
                time.sleep(0.1)
            tracker.set(not calm, f"{launched} matches started, the lobby was ready {done} times")
            if not calm and time.monotonic() - asked > 0.1:
                asked = time.monotonic()
                if (now := ours()) != known:
                    known = now
                    tracker.tell("ours " + " ".join(map(str, now)))
            for n in scene.shots:
                first = moments(read(private / f"match-{n}.log"), r"\[app\] first game frame")
                wait = 12750 if n == scene.measure else 3000
                if first and n not in shot and time.time() * 1000 - first[0] > wait:
                    shot.add(n)
                    if window := window_of(track, set(known) - {lobby.pid}):
                        subprocess.run(["/usr/sbin/screencapture", "-x", "-o", "-t", "jpg", f"-l{window}", folder / f"match-{n}.jpg"], check=False)
            if lobby.poll() is not None:
                if scene.quits and done >= scene.ready:
                    break
                raise Stop(f"the lobby ended with {lobby.returncode}")
            if bad := re.search(r"it starts again|could not be loaded ahead: .*|the match ahead does not hear.*", said):
                check(False, f"the lobby says: {bad[0]}")
            if not scene.quits and done >= scene.ready and time.time() * 1000 - moments(said, r"\[lobby\] ready")[-1] > 2500:
                break
            if time.monotonic() - started > scene.longest:
                raise Stop(f"{scene.name} takes longer than {scene.longest} s")
        if scene.quits:
            check(lobby.poll() == 0, f"the lobby was quit with a match waiting, and ended with {lobby.poll()}")
            time.sleep(1)
            check(not ours(), "nothing of it runs any more")
            check(not (private / "Loaded ahead").exists(), "what the waiting match had written is gone")
    finally:
        tracker.close()
        end_ours()
    if new := reports() - before_reports:
        raise Stop(f"new crash reports: {sorted(new)}")


before_reports: set[str] = set()


def spans(track: str, start: int, end: int) -> tuple[int, list[str], int]:
    """ms without cover between two moments, what lay above ours, and changes."""
    lines = [line.split(" ", 1) for line in track.splitlines()]
    seen = [(int(t), words) for t, words in lines]
    bare, above, changes = 0, set[str](), 0
    for k, (t, words) in enumerate(seen):
        until = seen[k + 1][0] if k + 1 < len(seen) else end
        low, high = max(t, start), min(until, end)
        if high <= low or words.startswith("=="):
            continue
        changes += 1
        if words.startswith("NOT COVERED"):
            bare += high - low
        elif m := re.search(r"above it: ([^;]+);", words):
            above.update(m[1].split(","))
    return bare, sorted(above - {"-", ""}), changes


def pictures(file: Path, hz: float) -> str:
    """How even the pictures came, and how long one takes from the hand-over to the glass."""
    if not file.is_file():
        return "no list of pictures"
    lines = [line for line in file.read_text().splitlines() if not line.startswith("#")]
    shown = sorted((float(r["presented"]), float(r["committed"])) for r in csv.DictReader(lines) if float(r["presented"] or 0) > 0)
    if len(shown) < 200:
        return f"only {len(shown)} pictures on the glass"
    start = shown[0][0] + 1.5
    inside = [(p, c) for p, c in shown if start <= p <= start + 10]
    if len(inside) < 200:
        return f"only {len(inside)} pictures in the ten seconds"
    gaps = [b[0] - a[0] for a, b in itertools.pairwise(inside)]
    held = [max(1, int(g * hz + 0.51)) for g in gaps]
    way = sorted((p - c) * 1e3 for p, c in inside)
    first = [round((b[0] - a[0]) * 1e3) for a, b in itertools.pairwise(shown[:13])]
    return (
        f"{len(gaps) / (inside[-1][0] - inside[0][0]):.2f} a second, {sum(held) - len(held)} of {sum(held)} refreshes missed, longest row {max(held) - 1}; "
        f"hand-over to the glass {statistics.median(way):.2f} ms (99%: {way[int(len(way) * 0.99)]:.2f}); the first gaps {first} ms"
    )


def judge(scene: Scene, folder: Path, hz: float) -> None:
    said, track = read(folder / "lobby.log"), read(folder / "track.txt")
    began_at = int(read(folder / "started.txt") or 0)
    ready = moments(said, r"\[lobby\] ready")
    launches = moments(said, r"\[lobby\] launch \w+ mode=\d+")
    tops, fronts = moments(said, r"\[lobby\] on top"), moments(said, r"\[lobby\] in front")
    if not ready:
        return check(False, "the lobby was ready")
    covered = next((int(line.split()[0]) for line in track.splitlines() if " covered by " in line), 0)
    say(f"{scene.name} ({scene.way}): from the start of the program to its window {covered - began_at} ms, until it can be used {ready[0] - began_at} ms")
    for line in re.findall(r"\[lobby\] \d+ turns.*|\[lobby\] the match ahead .*", said):
        say(f"  {line}")

    def after(times: list[int], moment: int) -> int:
        return next((t for t in times if t >= moment), 0)

    restarted = {n + 1 for n in scene.restarts}
    for n, log in sorted((int(f.stem.split("-")[1]), read(f)) for f in (folder / "private").glob("match-*.log")):
        glass, frame = moments(log, r"\[app\] on the glass"), moments(log, r"\[app\] first game frame")
        if not frame:
            check(False, f"match {n} shows a picture: {log.splitlines()[-1:]}")
            continue
        # The page that lies over the game goes with `frame`.
        seen = max([*glass[:1], frame[0]])
        if n in restarted:
            pressed, what = moments(read(folder / f"private/match-{n - 1}.log"), r"\[app\] restart")[0], "Restart"
        else:
            pressed, what = max((t for t in launches if t <= frame[0]), default=0), "Play"
        bare, above, _ = spans(track, pressed, seen + 1000)
        loaded = re.search(r"Play: the match .*", log)
        say(f"  match {n}: {what} to the first picture seen {seen - pressed} ms (on the glass {(glass or [0])[0] - pressed}); {loaded[0] if loaded else 'an ordinary start'}")
        say(f"    {bare} ms without a window of ours, above ours: {above or 'nothing'}")
        if n == scene.measure:
            say(f"    {pictures(folder / f'private/pictures-{n}.csv', hz)}")
        left = moments(log, r"\[app\] return to lobby") or moments(log, r"\[app\] over")
        if left and not moments(log, r"\[app\] restart"):
            top, front = after(tops, left[0]), after(fronts, left[0])
            bare, above, _ = spans(track, left[0], front + 1500)
            what = "Return" if moments(log, r"\[app\] return to lobby") else "over by itself"
            say(f"  match {n}: {what} to the lobby on top {top - left[0]} ms, in front {front - left[0]} ms; {bare} ms without a window of ours, above: {above or 'nothing'}")
        if "stop 0: the Mac logs out" in log and "MISSING" not in log:
            say(f"  match {n}: this script ended it before it had counted its graphics errors")
        elif " graphics errors 0;" not in log or "MISSING" in log:
            check(n in (k - 1 for k in restarted) or "played " in log, f"match {n} drew without errors")
    before = [0, *launches]
    # A Restart is a launch without a lobby that was ready before it.
    plays = [t for t, last in zip(launches, before, strict=False) if any(last < at < t for at in ready)]
    for k, launch in enumerate(plays):
        # In front of the players there was the lobby and nothing else until they pressed Play.
        since = [t for t in ready if t < launch][-1:]
        pids = {m for line in track.splitlines() if since and since[0] + 2500 <= int(line.split()[0]) < launch for m in re.findall(r"(\d+):\d+", line)}
        check(len(pids) <= 1, f"before Play {k + 1} only the lobby had a window")


def go(screen: str) -> int:
    global out, began, before_reports
    if os.environ.get("HN_WINDOW_LOCKED") != "1":
        said = ""
        while reason := (("it is not 5:30 yet" if seconds_to(FIRST) > 0 else "") or not_free(screen)):
            if seconds_to(LAST_START) <= 0:
                print(f"NOT STARTED: {reason}")
                return 75
            if re.sub(r"\d+ s ago", "", reason) != said:
                said = re.sub(r"\d+ s ago", "", reason)
                print(f"waits: {reason}", flush=True)
            time.sleep(5)
        left = int(seconds_to(LAST_START))
        if left <= 0:
            print("NOT STARTED: it is later than 6:40")
            return 75
        print("free; now the locks", flush=True)
        words = ["/usr/bin/lockf", "-k", "-t", left, MAIN / "halo-game.lock", LOCK, "--exclusive", "--wait", left, "--"]
        words += ["zsh", ROOT / "tools/game-slot.zsh", "--drain", "--wait", left, "--", "env", "HN_WINDOW_LOCKED=1", sys.executable, "-I", __file__, "go", "--screen", screen]
        text = [str(w) for w in words]
        os.execv(text[0], text)
    # The locks may have taken a while, and a hidden run may still be ending.
    patience = time.monotonic() + 180
    while reason := not_free(screen):
        if seconds_to(LAST_START) <= 0 or time.monotonic() > patience:
            print(f"NOT STARTED: {reason}")
            return 75
        time.sleep(2)
    if seconds_to(LAST_START) <= 0:
        print("NOT STARTED: it is later than 6:40")
        return 75
    if why := unready():
        print(f"NOT STARTED: {why}")
        return 2
    out = WORK / "runs" / time.strftime("%m%d-%H%M%S")
    out.mkdir(parents=True)
    began = time.monotonic()
    before_reports = reports()
    guard = Guard(screen)
    hz = float(guard.at_first[0].split()[6])
    say(f"the screen: {guard.at_first[0]}")
    front = [row for row in looked() if row[0] == "front"]
    # Keeps a screen that is on from going off. It wakes none, and ends with this program.
    awake = subprocess.Popen(["/usr/bin/caffeinate", "-d", "-w", str(os.getpid())])
    dog = subprocess.Popen([sys.executable, "-I", __file__, "watchdog", str(os.getpid()), str(time.time() + guard.end - time.monotonic() + 20)], start_new_session=True)
    code = 0
    done: list[Scene] = []
    signal.signal(signal.SIGTERM, lambda *_: (_ for _ in ()).throw(Stop("this script was told to end")))
    try:
        for scene in SCENES:
            if guard.end - time.monotonic() < scene.longest:
                say(f"NOT CHECKED: {scene.name}, no time is left for it")
                continue
            done.append(scene)
            play(scene, guard)
    except (Stop, KeyboardInterrupt) as e:
        say(f"STOPPED: {e or 'by hand'}")
        code = 75
    finally:
        end_ours()
        awake.terminate()
        say(f"the screen is free again; before: {front}, now: {[row for row in looked() if row[0] == 'front']}")
    for scene in done:
        try:
            judge(scene, out / scene.name, hz)
        except (ValueError, IndexError, KeyError) as e:
            check(False, f"{scene.name} could be judged: {e!r}")
    if done and hz > 119 and (file := out / done[0].name / "private/pictures-0.csv").is_file():
        for scene in done[:1]:
            file = out / scene.name / "private/pictures-0.csv"
            verdict = subprocess.run([sys.executable, "-I", ROOT / "checks/screen-120hz-judge.py", "--seconds", "10", file], check=False, capture_output=True, text=True)
            say(f"{scene.way}: {verdict.stdout.strip()}")
    check(not (new := reports() - before_reports), f"no new crash report {sorted(new)}")
    dog.terminate()
    say(f"{'AS IT SHOULD BE' if not wrong and not code else 'LOOK AT: ' + '; '.join(wrong)}. All of it: {out}")
    return code or int(bool(wrong))


def watchdog(parent: int, end: float) -> int:
    """If the script itself is gone or hangs, the screen is given back all the same."""
    while time.time() < end:
        try:
            os.kill(parent, 0)
        except ProcessLookupError:
            break
        time.sleep(0.5)
    end_ours()
    return 0


def unready() -> str:
    for file in (PROGRAM, LOOK, READY / "Lobby.json", LOCK, APP / "Contents/Resources/Content.json"):
        if not file.exists():
            return f"{file} is not there"
    info = subprocess.run(["plutil", "-extract", "CFBundleIdentifier", "raw", APP / "Contents/Info.plist"], check=False, capture_output=True, text=True).stdout.strip()
    if not info.startswith("local.halonative.window."):
        return f"the test app has the name of another one: {info}"
    if subprocess.run(["codesign", "--verify", "--strict", APP], check=False, capture_output=True).returncode:
        return "the test app is damaged"
    if not CG.CGPreflightScreenCaptureAccess():
        return "this program may not take pictures of its windows, and must not ask"
    if shutil.disk_usage("/").free < 100e9:
        return "less than 100 GB are free"
    return ""


def dry() -> int:
    """Nothing is shown. The scenes' files are made and read, and the judge reads made-up logs of a good pass."""
    global out, before_reports
    before_reports = reports()
    if why := unready():
        print(f"NOT READY: {why}")
        return 1
    print("app, helper, folder of the test: there. The Mac now:")
    for row in looked():
        print("   ", " ".join(row))
    for screen in ("builtin", "DELL S2725QS"):
        print(f"   {screen}: {not_free(screen) or 'free'}")
    out = WORK / "dry"
    if out.exists():
        shutil.rmtree(out)
    total = 0
    for scene in SCENES:
        command = prepare(scene, out / scene.name)
        # The same words for the list of what the lobby offers, which opens nothing: it says what it does not know.
        words = ["offers", *command[5:]]
        said = subprocess.run([PROGRAM, *words], check=False, capture_output=True, text=True, timeout=20)
        check(said.returncode == 0, f"{scene.name}: the app knows every word ({said.stderr.strip()[:200]})")
        pretend(scene, out / scene.name)
        judge(scene, out / scene.name, 120.0)
        total += scene.longest
    # The loop itself, with a lobby that only writes. Nothing is on the screen but what is there anyway.
    guard = Guard("dry")
    for scene in SCENES[:2]:
        shutil.rmtree(out / scene.name)
        try:
            play(scene, guard, [sys.executable, "-I", __file__, "pretend", str(out / scene.name), scene.name])
        except Stop as e:
            check(False, f"the loop went through {scene.name}: {e}")
        track = read(out / scene.name / "track.txt")
        check("NOT COVERED" in track and "== " in track, f"{scene.name}: the window list was watched")
        if scene.measure >= 0:
            quiet = [int(a.split()[0]) for a in track.splitlines() if a.endswith("== off")]
            check(len(quiet) >= 1, "nobody looked while the pictures are counted")
    print(f"longest, all scenes: {total} s; the script ends after {LONGEST:.0f} s")
    print("DRY: " + ("as it should be" if not wrong else "LOOK AT " + "; ".join(wrong)))
    return int(bool(wrong))


def pretended_lobby(folder: Path, scene: Scene) -> int:
    """Writes what a lobby and its matches write, in a quarter of the time but for the match that is measured."""

    def now() -> int:
        return int(time.time() * 1000)

    time.sleep(0.3)
    print(f"[lobby] ready at {now()}", flush=True)
    epochs = sorted(scene.match)
    for n in epochs:
        time.sleep(0.3)
        if n - 1 not in scene.restarts:
            print(f"[lobby] launch halo3 mode=3 at {now()}", flush=True)
        time.sleep(0.2)
        log = folder / f"private/match-{n}.log"
        log.write_text(f"[app] on the glass at {now()}\n[app] first game frame at {now()}\n")
        time.sleep(13.3 if n == scene.measure else 0.5)
        with log.open("a") as file:
            file.write(f"[app] {'restart' if n in scene.restarts else 'return to lobby'} at {now()}\nplayed 60 steps; graphics errors 0;\n")
        if n not in scene.restarts:
            print(f"[lobby] on top at {now()}\n[lobby] in front at {now()}\n[lobby] ready at {now()}", flush=True)
    time.sleep(0.5 if scene.quits else 60)
    return 0


def pretend(scene: Scene, folder: Path) -> None:
    """Logs as the app writes them, with round numbers, for the judge."""
    t = 1_800_000_000_000
    (folder / "started.txt").write_text(str(t))
    lobby, track = [f"[lobby] ready at {t + 500}"], [f"{t + 1} == the lobby comes", f"{t + 1} NOT COVERED; above it: -; ours: ", f"{t + 200} covered by 1 window 11 layer 0; above it: ; ours: 1:11"]
    t += 15500
    epochs = sorted(scene.match)
    for n in epochs:
        lines = []
        restarted = n - 1 in scene.restarts
        if not restarted:
            lobby += ["[lobby] 1800 turns, 0 later than 16.7 ms, the longest 9.0 ms", f"[lobby] launch halo3 mode=3 at {t}"]
            lines.append("[app] Play: the match is loaded already")
        lines += [f"[app] on the glass at {t + 100}", f"[app] first game frame at {t + 90}"]
        track.append(f"{t + 60} covered by {n + 2} window {n + 20} layer 0; above it: ; ours: 1:11,{n + 2}:{n + 20}")
        t += 10000
        if n in scene.restarts:
            lines += [f"[app] restart at {t}", f"[app] over at {t + 400}"]
        else:
            lines += [f"[app] return to lobby at {t}" if scene.match[n] else f"[app] over at {t}", "played 600 steps; graphics errors 0;"]
            lobby += [f"[lobby] on top at {t + 20}", f"[lobby] in front at {t + 60}", f"[lobby] ready at {t + 20}"]
        track.append(f"{t + 20} covered by 1 window 11 layer 3; above it: ; ours: 1:11,{n + 2}:{n + 20}")
        track.append(f"{t + 400} covered by 1 window 11 layer 0; above it: ; ours: 1:11")
        (folder / f"private/match-{n}.log").write_text("\n".join(lines) + "\n")
        t += 20000
    (folder / "lobby.log").write_text("\n".join(lobby) + "\n")
    (folder / "track.txt").write_text("\n".join(track) + "\n")


def main() -> int:
    if sys.argv[1:2] == ["watchdog"]:
        return watchdog(int(sys.argv[2]), float(sys.argv[3]))
    if sys.argv[1:2] == ["pretend"]:
        return pretended_lobby(Path(sys.argv[2]), next(s for s in SCENES if s.name == sys.argv[3]))
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ask.add_argument("what", choices=["dry", "go", "scripts"])
    ask.add_argument("--screen", default="builtin")
    words = ask.parse_args()
    if words.what == "scripts":
        print(json.dumps([[s.name, rows(s.lobby), ",".join(map(str, s.restarts))] for s in SCENES]))
        return 0
    return dry() if words.what == "dry" else go(words.screen)


if __name__ == "__main__":
    sys.exit(main())
