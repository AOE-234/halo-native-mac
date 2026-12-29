#!/usr/bin/env python3
"""Checks how run.py shares the Mac: which lock, when it waits and when it stops. Starts no game."""

import subprocess
import sys
import tempfile
import time
from pathlib import Path
from unittest import mock

import run

HERE = Path(__file__).parent
COUCH = f"{run.DESKTOP}/Games/Halo Couch.app/Contents/MacOS/HaloCouch"
OURS = [f"{run.ROOT}/runtime/Apple/wine/bin/wineserver", r"C:\Couch\match.exe"]


def mac(idle: float, *programs: str):
    """Stands in for the real one."""
    lines = "".join(f"{n} {p}\n" for n, p in enumerate(("/sbin/launchd", *programs), 1))
    return mock.patch.multiple(run, idle_seconds=lambda: idle, text=lambda *_: lines)


for program in (
    COUCH,
    f"{run.DESKTOP}/Games/Smash.app/Contents/MacOS/Smash",
    f"{run.DESKTOP}/Games/BO2 Couch.app/Contents/MacOS/BO2Couch",
    f"{run.DESKTOP}/Projects/Smash Couch/work/Ryujinx.app/Contents/MacOS/Ryujinx",
    r"C:\Program Files\t6mp.exe",
    *OURS,
):
    assert run.is_game(program), program
for program in (
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    f"{run.DESKTOP}/Projects/Smash Native/target/debug/build-script-build",
    f"{run.DESKTOP}/Projects/prev Pan Fix/tools/build-lock.zsh",
    "/usr/bin/python3",
):
    assert not run.is_game(program), program

# Hidden runs do not mind the player at the keyboard. They mind his games, before and during the run.
with mac(0):
    assert run.in_the_way(False, 180) == "" and run.must_stop(False) == ""
    assert "in use" in run.in_the_way(True, 120) and "using" in run.must_stop(True)
with mac(119):
    assert "in use" in run.in_the_way(True, 120)
with mac(121):
    assert run.in_the_way(True, 120) == ""
with mac(1e9, COUCH):
    for careful in (False, True):
        assert "game is running" in run.in_the_way(careful, 120)
        assert run.must_stop(careful) == "someone started a game"
with mac(0, *OURS):
    assert run.in_the_way(False, 0) and run.must_stop(False) == ""
with mac(0, *OURS, COUCH):
    assert run.must_stop(False) == "someone started a game"

assert "--exclusive" not in run.lock_command(False) and run.lock_command(False)[1:4] == ["--slot", "--max", "3"]
assert run.lock_command(True)[1] == "--exclusive" and run.CAREFUL_IDLE >= 120

with tempfile.TemporaryDirectory() as d:
    lock = Path(d) / "game.lock"
    code = f"import sys,time;sys.path.insert(0,{str(HERE)!r});import run\nfrom pathlib import Path\nwith run.only_game(time.time()+1,Path({str(lock)!r})):print('has it')"
    other = [sys.executable, "-c", code]
    with run.only_game(time.time(), lock):
        held = subprocess.run(other, check=False, capture_output=True, text=True)
    free = subprocess.run(other, check=False, capture_output=True, text=True)
    assert held.returncode == run.BUSY and "another run has the game" in held.stdout, held
    assert free.returncode == 0 and free.stdout == "has it\n", free

loud = subprocess.run([sys.executable, HERE / "run.py", "x", "--", "--title", "halo3"], check=False, capture_output=True, text=True)
assert loud.returncode == 1 and "silent" in loud.stderr, loud
print("run checks passed")
