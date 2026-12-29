#!/usr/bin/env python3
"""Run Halo 3 once in the private copy of Halo Couch.

  run.py NAME [--input FILE] [--limit SECONDS] [--wait SECONDS] [--timing] [--visible] [--idle SECONDS]
         -- HOST ARGUMENTS

Every run gets a fresh clone of the same starting profile in runs/NAME and uses
Halo Couch's own sandbox (no network, no Rosetta, writes only to that profile
and Wine's socket folder in /private/tmp). One run at a time, by GAME_LOCK.

Hidden (the usual kind): no window, silent, right or wrong only. It takes one of
the Mac's three build slots and may run while the player uses the Mac, but not while he
plays: it waits for his game to end and stops at once when he starts one.
Careful (--timing or --visible, or a host argument that means the same): it
waits until nobody has used the Mac for two minutes or more, takes the Mac's
exclusive lock, and stops at once if somebody comes back.
"""

import contextlib
import fcntl
import json
import os
import plistlib
import re
import shutil
import signal
import subprocess
import sys
import time
from collections.abc import Generator
from pathlib import Path

ROOT = Path.home() / "Desktop/Projects/halo-native/build/step0-reference"
HALO = Path.home() / "Desktop/Projects/Halo"
LOCK = str(Path.home() / "bin/build-lock.zsh")
HOST = ROOT / "target/arm64ec-pc-windows-msvc/release/match.exe"
APP = ROOT / "runtime/Apple"
DISABLED = (
    "nsiproxy.sys,winebus.sys,wineusb.sys,winebth.sys,mscoree,mshtml,winegstreamer,"
    "winemenubuilder.exe,winebrowser.exe,winedbg.exe=;dxgi,d3d11,d3d10core,winemetal=b;user32=n,b"
)
BUSY = 75
GAME_LOCK = ROOT.parent / "halo-game.lock"
CAREFUL_IDLE = 120.0
# Host arguments that measure time or show a window.
TIMED, SHOWN = {"--benchmark", "--response"}, {"--fullscreen"}
DESKTOP = Path.home() / "Desktop"
GAME_FOLDERS = tuple(
    f"{DESKTOP / place}/"
    for place in (
        "Games",
        *(f"Projects/{n}" for n in ("Halo", "Smash Native", "Smash Couch", "BO2", "BO2 Mac Port")),
    )
)
GAME_NAMES = ("HaloCouch", "wineserver", "Ryujinx", ".exe")


def text(*cmd: str) -> str:
    return subprocess.run(cmd, check=False, capture_output=True, text=True).stdout


def idle_seconds() -> float:
    """Seconds since the last key, click or pointer move. A locked screen counts as idle."""
    root = plistlib.loads(
        subprocess.run(
            ["ioreg", "-a", "-n", "Root", "-d", "1"], check=False, capture_output=True
        ).stdout
    )
    if root.get("IOConsoleLocked"):
        return 1e9
    m = re.search(r'"HIDIdleTime" = (\d+)', text("ioreg", "-c", "IOHIDSystem", "-r", "-d", "1"))
    if not m:
        sys.exit("Cannot tell whether the Mac is in use")
    return int(m[1]) / 1e9


def is_game(program: str) -> bool:
    """Halo Couch, any other Windows program, and every app in the folders that hold the player's games."""
    in_app = "/wine.app/" in program or ".app/Contents/" in program and program.startswith(GAME_FOLDERS)
    return in_app or program.endswith(GAME_NAMES)


def game_processes() -> list[str]:
    lines = [line.strip() for line in text("ps", "-Axo", "pid=,comm=").splitlines()]
    return [line for line in lines if is_game(line.split(None, 1)[-1])]


def elis_games() -> list[str]:
    """Games that began beside a run. The run's own programs come from ROOT, or have only a Windows name; before it
    began there were none of either kind. The player's are started by an app outside ROOT."""
    programs = [(p, p.split(None, 1)[-1]) for p in game_processes()]
    return [p for p, name in programs if name.startswith("/") and not name.startswith(f"{ROOT}/")]


def in_the_way(careful: bool, need: float) -> str:
    """Why a run may not start now, or nothing."""
    if found := game_processes():
        return f"a game is running: {found[0]}"
    if careful and (idle := idle_seconds()) < need:
        return f"the Mac is in use (idle {idle:.0f} s)"
    return ""


def must_stop(careful: bool) -> str:
    if careful and idle_seconds() < 2:
        return "someone is using the Mac"
    return "someone started a game" if elis_games() else ""


def lock_command(careful: bool) -> list[str]:
    return [LOCK, *(["--exclusive"] if careful else ["--slot", "--max", "3"]), "--wait", "3600", "--"]


@contextlib.contextmanager
def only_game(give_up: float, path: Path = GAME_LOCK) -> Generator[None]:
    """Held for the whole run. macOS gives it back when this process ends, however it ends."""
    with open(path, "a+") as f:
        while True:
            try:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                if time.time() > give_up:
                    f.seek(0)
                    print(f"NOT RUN: another run has the game: {f.read().strip()}")
                    sys.exit(BUSY)
                time.sleep(1)
        f.truncate(0)
        f.write(f"{os.getpid()} {' '.join(sys.argv[1:2])}\n")
        f.flush()
        yield


def prepare(name: str, recording: str | None) -> Path:
    state = ROOT / "runs" / name
    if state.exists():
        sys.exit(f"Run {name} already exists")
    subprocess.run(["cp", "-cR", ROOT / "runtime/Players", state], check=True)
    couch = state / "Game/drive_c/Couch"
    shutil.copyfile(HOST, couch / "match.exe")
    if recording:
        shutil.copyfile(recording, couch / "input.csv")
    game = (state / "Game/dosdevices/g:").resolve()
    if game != (HALO / "Library/Halo The Master Chief Collection").resolve():
        sys.exit("Wrong game library link")
    for p in (state, APP, couch):
        if not p.resolve().is_relative_to(ROOT):
            sys.exit(f"{p} is outside the private copy")
    return state


def play(state: Path, args: list[str], limit: float, careful: bool, visible: bool) -> int:
    if in_the_way(careful, 5):
        return BUSY
    game = (ROOT / "Library/Halo The Master Chief Collection").resolve()
    env = {k: os.environ[k] for k in ("USER", "LOGNAME", "SHELL") if k in os.environ}
    env |= {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "LANG": "en_US.UTF-8",
        "HOME": str(state / "Home"),
        "CFFIXED_USER_HOME": str(state / "Home"),
        "TMPDIR": f"{state}/tmp/",
        "WINEPREFIX": str(state / "Game"),
        "WINEDEBUG": "-all",
        "WINEARCH": "win64",
        "WINEDLLPATH": str(APP / "Quiet"),
        "WINEDLLOVERRIDES": DISABLED,
        "MVK_CONFIG_LOG_LEVEL": "0",
        "WINEESYNC": "0",
        "WINEFSYNC": "0",
        "DXMT_SHADER_CACHE_PATH": str(state / "shaders"),
        "DXMT_LOG_PATH": str(state / "Logs"),
        "DXMT_LOG_LEVEL": "error",
    }
    sandbox = ["/usr/bin/sandbox-exec"]
    for key, value in {
        "APP": APP,
        "GAMEDIR": game,
        "STATE": state,
        "WTMP": f"/private/tmp/.wine-{os.getuid()}",
    }.items():
        sandbox += ["-D", f"{key}={value}"]
    sandbox += ["-f", str(ROOT / "Halo Couch.app/Contents/Resources/wine.sb")]
    command = [*sandbox, str(APP / "wine/bin/wine"), r"C:\Couch\match.exe", *([] if visible else ["--background"]), *args]
    began, stopped, outside, seen = time.time(), "", set(), False
    with open(state / "Logs/match.log", "wb") as log:
        child = subprocess.Popen(
            command,
            cwd=state / "Game/drive_c/Couch",
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=log,
            start_new_session=True,
        )
        while child.poll() is None:
            time.sleep(0.5)
            age = time.time() - began
            stopped = must_stop(careful) or ("time limit" if age > limit else "")
            if stopped:
                os.killpg(child.pid, signal.SIGTERM)
                break
            if age > 8 and not seen:
                seen = True
                outside = open_for_writing()
        subprocess.run(
            [*sandbox, str(APP / "wine/bin/wineserver"), "-k"],
            env=env,
            check=False,
            capture_output=True,
        )
        try:
            code = child.wait(15)
        except subprocess.TimeoutExpired:
            os.killpg(child.pid, signal.SIGKILL)
            code = child.wait()
    result = {
        "arguments": args,
        "careful": careful,
        "exit": code,
        "stopped": stopped,
        "seconds": round(time.time() - began, 1),
        "written_outside_private_copy": sorted(outside),
        "left_running": game_processes(),
    }
    (state / "result.json").write_text(json.dumps(result, indent=1))
    print(json.dumps(result))
    return BUSY if stopped.startswith("someone") else code


def open_for_writing() -> set[str]:
    """Regular files the game's processes hold open for writing outside the private copy."""
    pids = [p.split()[0] for p in game_processes()]
    if not pids:
        return set()
    bad, mode, kind = set(), "", ""
    for line in text("lsof", "-nP", "-Fatn", "-p", ",".join(pids)).splitlines():
        if line[0] == "a":
            mode = line[1:]
        elif line[0] == "t":
            kind = line[1:]
        elif (
            line[0] == "n"
            and mode.strip() in ("w", "u")
            and kind == "REG"
            and not line[1:].startswith(str(ROOT))
        ):
            bad.add(line[1:])
    return bad


def take(own: list[str], flag: str) -> bool:
    if flag in own:
        own.remove(flag)
        return True
    return False


def main() -> None:
    own, rest = sys.argv[1:], []
    if "--" in own:
        cut = own.index("--")
        own, rest = own[:cut], own[cut + 1 :]
    visible = take(own, "--visible") or bool(SHOWN & set(rest))
    careful = take(own, "--timing") or visible or bool(TIMED & set(rest))
    if own and own[0] == "--inside-lock":
        sys.exit(play(Path(own[1]), rest, float(own[2]), careful, visible))
    if not own or own[0].startswith("-") or len(own) % 2 == 0:
        sys.exit(__doc__)
    if not careful and "--mute" not in rest:
        sys.exit("A hidden run has to be silent: add --mute to the host arguments")
    name, options = own[0], dict(zip(own[1::2], own[2::2]))
    if unknown := options.keys() - {"--input", "--idle", "--limit", "--wait"}:
        sys.exit(f"Unknown option {', '.join(sorted(unknown))}")
    need = max(CAREFUL_IDLE, float(options.get("--idle", 180)))
    limit = options.get("--limit", "150")
    give_up = time.time() + float(options.get("--wait", 1500))
    flags = [f for f, on in (("--timing", careful), ("--visible", visible)) if on]
    with only_game(give_up):
        state = prepare(name, options.get("--input"))
        while True:
            while why := in_the_way(careful, need):
                if time.time() > give_up:
                    print(f"NOT RUN: {why}")
                    shutil.rmtree(state)
                    sys.exit(BUSY)
                time.sleep(5)
            inside = [sys.executable, __file__, "--inside-lock", str(state), limit, *flags, "--", *rest]
            code = subprocess.run([*lock_command(careful), *inside], check=False).returncode
            if code != BUSY:
                sys.exit(code)
            state.rename(state.with_name(f"{name}-interrupted-{int(time.time())}"))
            state = prepare(name, options.get("--input"))


if __name__ == "__main__":
    main()
