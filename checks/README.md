# The checks

Run them from the top of the repository. Each file says at its top what it needs and leaves behind.

**Exit codes.** 0: everything passed, or the part you asked for did. 1, or another number from a command that failed: not passed; the scripts stop at the first failure and most print `FAILED: why`. 2: wrong words on the command line, or something needed is missing. 3 (`BOOT-H1-H2`): the user is playing a game. Most checks also fail when macOS wrote a new crash report. These only print `new reports from any program:`, so read that line: `P1.0`, `P1.3`, `P1.4`, `P1.5`, `P1.7`, `P2.2` to `P2.5`, `P5.2`, `P5.5`, `CTRL-PARITY`. 66, 70 and 71 inside a log are planned stops of our own program that a check looks for.
**Careful:** `H4-GH`, `ODST-REACH` and `COOP-4P-RULES` write through `tee`. They still exit with the failing number, because `pipefail` is set. Do the same if you put `| tee` behind any check.

**Lock.**
- **own**: the script takes its locks itself. Start it directly, never inside `build-lock.zsh` or a game slot. `tools/run.zsh` knows this.
- **slot**: takes none, so start it with `tools/run.zsh checks/NAME`, which gives it a `build-lock.zsh --slot`.
  Also the short ones: they compile, and without a place that could happen in the middle of a timed run.

**Time** is the middle and longest of the runs in the build lock's history (24 to 26 December, `/private/tmp/cove-build-locks/history.tsv`), waiting left out. *(says)* is what the script says of itself, not measured here. A cold `target` folder takes longer. "?" is not known.

**Touches.** GPU: draws or loads pipelines. Sound is never opened, except where it says speakers. Only the rows with **SCREEN** show a window. Those need the user to be away.

## The whole app

| File | What it shows | Time | Lock | Touches |
|---|---|---|---|---|
| `final-gate.zsh` | The one app with all seven games: built, sealed referee, tests, every sample match three times. Parts: `build`, `software`, `games [NAME]`, `list` | 10 min all; build 28 s, 88 s; software 47 s, 153 s | own: slot, 4 game slots | GPU, unseen, muted |
| `SCREEN-120HZ.zsh` | 120 new pictures a second at normal speed, ten scenes. `--probe` 15 s each, `--full` 2 x 60 s | probe 4 to 6 min | own: game lock, `--exclusive`, all game slots | **SCREEN**, GPU, speakers at volume 0 |
| `LOBBY-SWITCH.zsh` | Lobby, match, pause menu, lobby, other game | ? | own: game slot; with `--window` game lock, `--exclusive`, all slots | GPU; `--window`: **SCREEN**, speakers at volume 0 |
| `H3-FINAL.zsh` | All of Halo 3 in the finished app, by parts (`program files open blocked modes players saves forge films stress soak memory screen`) | ?, by part | own: game lock or slots; `screen` `--exclusive` | GPU; `screen`: **SCREEN** |

## Starting each game

| File | What it shows | Time | Lock | Touches |
|---|---|---|---|---|
| `BOOT-H1-H2.zsh` | Halo CE and 2 start and play: `build`, `inspect`, `archive`, `attach`, `audit`, `play`, `sweep` | build 10 s to 8 min; `sweep` ? | own: slot, game lock, game slots | GPU, unseen, muted |
| `BOOT-H4-GH.zsh` | Halo 4 and Halo 2 Anniversary play real matches; `sweep` plays every map | ?; `sweep` about 1 h (says) | own: slot, game lock | GPU, unseen, muted |
| `BOOT-ODST-REACH.zsh` | ODST and Reach: `lift`, archives, `build`, `program`, `tests`, `sweep odst\|reach` | build 1 s; lift 3.5 min; archives 1 to 4 min; `sweep` ? | own: slot, game lock | GPU for archives and `sweep`, unseen, muted |
| `P2.6.zsh` | Halo 3, two players on Guardian, against the original's recording | 92 s, 117 s | own: slot, game lock | GPU, unseen, muted |

## One game's parts

| File | What it shows | Time | Lock | Touches |
|---|---|---|---|---|
| `H1.zsh` | Halo CE's parts, and its archive loads with the compiler blocked. Stops if the Mac was used in the last minute | 9 s, 59 s; load 10 s | own: slot | GPU |
| `H2.zsh` | Halo 2's parts and shaders. Fails with exit 1 under 100 GB free, without a word | 16 s, 71 s | own: slot | GPU |
| `CLASSIC-MCC.zsh` | The shared host and its extension for Halo CE and 2 | ? | slot | no window; GPU not checked |
| `ODST-REACH.zsh` | ODST's and Reach's engines are whole; `lift` converts them again | 8 s, 21 s; lift 3 to 5 min | own: slot | nothing |
| `H4-GH.zsh` | Halo 4's and Groundhog's engines, lists and tests | 9 s, 17 s | own: slot | nothing |
| `COOP-4P-RULES.zsh` | 3 and 4 players, status flags, waiting loops; `full` converts all engines | 13 to 101 s; `full` 15 min (says) | slot | nothing |

## Pipelines and archives

| File | What it shows | Time | Lock | Touches |
|---|---|---|---|---|
| `P1.7.zsh` | Halo 3's pipeline list from the map files | about 20 s (says) | slot | nothing |
| `P2.7.zsh` | Halo 3's archives, all 38 maps | build 95 s, 233 s; load 18 s | own: slot | GPU |
| `ODST-REACH-PIPELINES.zsh` | The lists of ODST and Reach; `make` writes them anew | 17 s, 89 s | own: slot | nothing |
| `ODST-FULL-ARCHIVE.zsh` | ODST's archive | build 61 s, 78 s; load 14 s | own: slot | GPU |
| `H4-GH-PIPELINES.zsh` | The lists of Halo 4 and Groundhog | 51 s, 99 s | own: slot | nothing |
| `SHARDED-ARCHIVES.zsh` | The archives of `reach`, `gh` or `h4`, one game at a time | build up to 189 s; load 19 to 72 s | own: slot | GPU |

## Building blocks

| File | What it shows | Time | Lock | Touches |
|---|---|---|---|---|
| `P1.0.zsh` | The skeleton builds, one arm64 program, stops loudly | 6 s, 15 s | own: slot | nothing |
| `P1.1.zsh` | The converter, against the original code | 135 s, 159 s | own: slot | nothing |
| `P1.2.zsh` | Exceptions and setjmp. With `HN_PARTS` it is never a pass | 112 s, 252 s | own: slot | nothing |
| `P1.3.zsh` | Turns, threads and fibers, with sanitizers, then timed | 90 s (says) | own: slot, then `--exclusive` and all game slots | nothing |
| `P1.4.zsh` | The loader and the Windows functions | 15 s (one run) | slot | nothing |
| `P1.5.zsh` | The numbers: maths and reciprocals | about 20 s (says) | slot | nothing |
| `P1.6.zsh` | Shaders, the Metal 4 archive, the warm-up | 43 s, 52 s | own: slot | GPU |
| `P2.1.zsh` | Direct3D 11 on Metal 4: 763 recorded draws | 74 s, 570 s | own: slot | GPU, unseen |
| `P2.2.zsh` | The Windows functions joined to turns, sound and folders, under ThreadSanitizer | 39 s, 51 s | own: slot | nothing, muted |
| `P2.3.zsh` | The match host and Halo 3's own numbers | under 20 s (says) | slot | nothing |
| `P2.4.zsh` | Window, pacing and frame log | 19 s, 24 s | own: slot | GPU, no window |
| `P2.5.zsh` | Sound | under 1 min (says) | slot | nothing, muted |
| `P5.2.zsh` | Controllers, keyboard, mouse, rumble | about 15 s (says) | slot | listens for controllers for 1 s, no rumble |
| `P5.5.zsh` | The menu, painted into memory | 12 s, 17 s | slot | no window |
| `CTRL-PARITY.zsh` | Every controller that Smash Native knows | under 1 min (says) | slot | listens for controllers for 2 s, no rumble |

## Helpers, not checks of their own

| File | What it is |
|---|---|
| `off-turn.py` | Shows from the engines' code that some pieces may run beside the turn. Under a minute (says), slot, only reads. Exit 2: unknown engine. `--self-test` needs no game files |
| `screen-120hz-judge.py` | Judges one frame log of `SCREEN-120HZ.zsh` and names the cause. Seconds, no lock. `--self-test` |
| `h3-frames.py` | Judges one frame log of `H3-FINAL.zsh screen`. Seconds, no lock. Exit 1: a limit is missed |
| `h3-tour.csv` | Controller input for four players, read by the matches |
| `lib/common.zsh` | Functions the checks share: crash reports, network, licences, warm targets. `source` it, it does nothing alone |
| `P1.0-hooks/` (`Cargo.toml`, `Cargo.lock`, `src/lib.rs`) | A second hook library that `P1.0.zsh` links, to show that hooks can be swapped |

The sealed checks are in `referee/`: read and run them, never change them.
