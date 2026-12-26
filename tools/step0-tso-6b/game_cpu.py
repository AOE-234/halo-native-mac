#!/usr/bin/env python3
"""Measure per-thread CPU time of Halo 3 in a private copy of Halo Couch (hidden, silent, offline).

usage: game_cpu.py NAME LIMIT_SECONDS -- HOST ARGUMENTS
Uses Job 3's runner (idle check, exclusive lock, sandbox) with every path moved to this job's own copy.
"""

import importlib.util
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent / "build/step0-tso-6b"
RUNNER = Path("referee/run.py")


def main() -> None:
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location("job3_run", RUNNER)
    assert spec and spec.loader
    run: Any = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(run)
    run.ROOT, run.APP = ROOT / "game", ROOT / "game/runtime/Apple"
    run.HOST = ROOT / "game/target/match.exe"
    if sys.argv[1] == "--inside-lock":
        state, limit, rest = Path(sys.argv[2]), float(sys.argv[3]), sys.argv[5:]
        sampler = subprocess.Popen([ROOT / "thread_cpu", state / "threads.csv", str(limit), "match.exe", "wine"])
        try:
            sys.exit(run.play(state, rest, limit))
        finally:
            sampler.terminate()
    name, limit, rest = sys.argv[1], sys.argv[2], sys.argv[4:]
    state = run.prepare(name, None)
    give_up = time.time() + 3000
    while time.time() < give_up:
        while run.idle_seconds() < 60 or run.game_processes():
            if time.time() > give_up:
                sys.exit("NOT RUN: the Mac stayed in use or another game was running")
            time.sleep(5)
        inside = [sys.executable, __file__, "--inside-lock", str(state), limit, "--", *rest]
        code = subprocess.run([run.LOCK, "--exclusive", "--wait", "3600", "--", *inside], check=False).returncode
        if code != run.BUSY:  # busy: somebody came back, or another game had started
            sys.exit(code)
    sys.exit("NOT RUN: no quiet moment")


if __name__ == "__main__":
    main()
