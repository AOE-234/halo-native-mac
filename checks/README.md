# The checks

Run them from the top of the repository. Each file says at its top what it needs and leaves behind.

**Exit codes.** 0: everything passed, or the part you asked for did. 1, or another number from a command that failed: not passed; the scripts stop at the first failure and most print `FAILED: why`. 2: wrong words on the command line, or something needed is missing. 3 (`BOOT-H1-H2`): the player is playing a game. 3 (`final-gate.zsh`, `steady.py`): the Mac was too slow to judge a match; not passed, and no fault of the app. Play it again. Most checks also fail when macOS wrote a new crash report. `P1.0`, `P1.3`, `P1.4`, `P1.5`, `P1.7`, `P2.2` to `P2.5`, `P5.2`, `P5.5` and `CTRL-PARITY` print every new report, of any program, and fail only for programs of ours: read the `new reports from any program:` line for the others. 66, 70 and 71 inside a log are planned stops of our own program that a check looks for.
**Careful:** `H4-GH`, `ODST-REACH` and `COOP-4P-RULES` write through `tee`. They still exit with the failing number, because `pipefail` is set. Do the same if you put `| tee` behind any check.

**Lock.**
- **own**: the script takes its locks itself. Start it directly, never inside `build-lock.zsh` or a game slot. `tools/run.zsh` knows this.
- **slot**: takes none, so start it with `tools/run.zsh checks/NAME`, which gives it a `build-lock.zsh --slot`.
  Also the short ones: they compile, and without a place that could happen in the middle of a timed run.

**Time** is the middle and longest of the runs in the build lock's history (24 to 26 December, `/private/tmp/cove-build-locks/history.tsv`), waiting left out. *(says)* is what the script says of itself, not measured here. A cold `target` folder takes longer. "?" is not known.

**Touches.** GPU: draws or loads pipelines. Sound is never opened, except where it says speakers. Only the rows with **SCREEN** show a window. Those need the player to be away.

## The whole app

| File | What it shows | Time | Lock | Touches |
|---|---|---|---|---|
| `final-gate.zsh` | The one app with all seven games, once for each version: `all`. Its parts stand in the next table. One run at a time for all copies of the project, and only with the app built from this copy. What has passed with this very app is not done again. **Its last lines say the minutes of each part and what was not checked.** Alone: `build`, `software`, `archives`, `recordings`, `games [NAME]`, `list` | 45 min at most | own: slot, 4 game slots (`HN_PLACES=3`) | GPU, unseen, muted |
| `random-play.py` | Nothing stops, stays silent or stands still when one to four players scope, throw, shoot and turn at random, in random matches of all seven games, Forge too. First the matches that once failed (`failed-matches/`); `--known`: only those. `--plan`: the matches that `changed.py` picked, until the time is over. `--all`: every map. It draws from what the app's own lobby offers (`hn-app offers`), so APP has to have that word; `--known` and `--replay` work with any app. Every log is kept; a match that stops is written into the list, to be committed | 8 matches 2 min, the known ones 5 min; `--all` over an hour | own: 4 game slots | GPU, unseen, muted |
| `SCREEN-120HZ.zsh` | 120 new pictures a second at normal speed, ten scenes. `--probe` 15 s each, `--full` 2 x 60 s | probe 4 to 6 min | own: game lock, `--exclusive`, all game slots | **SCREEN**, GPU, speakers at volume 0 |
| `SAVES.zsh` | Nobody loses a checkpoint by PLAY AGAIN, Continue or Restart, and Continue goes on where the checkpoint was made, for one and for two players (Halo 2 only for one, and the lobby says so): the lobby's own code without its window, and the app's own matches, in six games | about 4 min a game, 2 at a time | own: slot, game slots | GPU, unseen, muted |
| `LOG-OUT.zsh` | A checkpoint outlives a log-out in the middle of a mission, and a match goes on when nothing can be saved | about 2 min | own: game slots | GPU, unseen, muted |
| `STRICT.py` | Every check, script and test that plays a game says `--strict`, so that a missing piece of the picture ends it; the app that the player starts does not. Only reads files; `final-gate.zsh` runs it too | 1 s | none | nothing |
| `LOBBY-SWITCH.zsh` | Lobby, match, pause menu, lobby, other game; a mission begun anew keeps the old checkpoint | ? | own: game slot; with `--window` game lock, `--exclusive`, all slots | GPU; `--window`: **SCREEN**, speakers at volume 0 |
| `H3-FINAL.zsh` | All of Halo 3 in the finished app (`--app PATH`; without it the old app with Halo 3 alone), by parts (`program files open blocked modes players saves forge films stress soak memory screen`) | ?, by part | own: game lock or slots; `screen` `--exclusive` | GPU; `screen`: **SCREEN** |

### The release check, part by part

`checks/final-gate.zsh all` runs these side by side, four games at a time. `changed.py` compares the app with the last version that passed (`last-passed.json`) and picks the games from that. A game in which nothing changed is left out, and the output names it. Shared code changes all seven.

| Part | What it alone catches | When | Minutes of one place |
|---|---|---|---|
| build, seal, program | an app that is not this commit; a changed referee; a library, a right or a network call that does not belong; a licence | always | 1.5 |
| software, guards | a broken rule of our own code, 1,133 tests; a check that lets a fault through | always | 2 |
| archives, recordings | a repaired list whose archive nobody built; a changed recording of the original | always | 1 |
| games | something compiled while playing, memory both written and run, Rosetta: one match a game, three launches. `referee`: Halo 3 plays other than the original. `h2-33-still`: things that come and go in the picture | each game whose code changed; the last two also when only its pieces did | 2.4 a game, 1.2 each for the last two |
| saves | a checkpoint lost between two matches | the games with another engine; else two, one of each way to count steps | 3.5 a game |
| log-out | a checkpoint lost at a log-out; a match that ends because the disk is full | once | 2 |
| halo3 | a Forge map or a film that does not come back | Halo 3's code changed | 4 |
| random: `known` | a fault that has been there before | each changed game | 10.5 for all 12 |
| random: `must` | a stop, silence, a missing piece, in the kinds that no match above plays | each changed game | 0.7 a match |
| random: `owed` | the same on every map: pieces are gone or other, or the engine is. Also Anniversary graphics in all missions of Halo CE and Halo 2 (View twice, a picture after each) | that game; and maps that the last round did not reach | 0.7 a match |
| random: `more` | what nobody thought of: other maps, rules and buttons each time | the changed games that are not played on every map: 40 matches together with the rows above | 0.7 a match |

A match with random buttons plays 1,500 steps, 25 seconds. Of the real faults of 27 and 28 December the latest showed at step 1,486; with 900 steps two would have been missed.

If the time ends before every `owed` map was played, the round passes, says so and writes them into `last-passed.json`: they come first next time. Everything above `owed` is always played.

A missing graphics piece is asked from the lists (`ARCHIVES.zsh`), not looked for by playing. The part checks `P1.*`, `P2.*` and `P5.*` are not in the round: whoever changes a part runs its check while working.

Gone since 28 December, because another part catches the same: the 20 other match runs (four players, co-op, Spartan Ops, single maps: `random`), the ten Halo CE missions with View (`owed`), Halo 3's own `saves` part (`saves` and `log-out`), `LOBBY-SWITCH` without a window (`saves` starts four matches after each other), 28 drawn matches and the sweep of games whose pieces are the same byte for byte (`random`).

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
| `ARCHIVES.zsh` | Every game's archive has what this commit's rules list, and the app has these archives and a table (`pipelines.index`) made from them. Builds none | 65 s, up to 5 GB of memory | own: slot | nothing |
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
| `guards.py`, `guard_tests/` | Gives the checks' own guards a fault that each must refuse. Looks through every script for lines whose failure nobody would see, and for rules of `AGENTS.md` (no program ended by name, no empty word lost in a zsh list, a shader cache removed only by its exact name). Seconds, no lock; `final-gate.zsh software` runs it first |
| `failed-matches/` | The matches that once stopped the game, words and buttons. `random-play.py` plays them first and adds to them. Never take one out |
| `left-out/` | What each list builder leaves out, by kind, with the reason (`left-out.py` reads them) |
| `lib/random_buttons.py` | What the players' thumbs do in a random match |
| `recordings.py`, `original-recordings.sha256` | The original game's recordings are still the ones that were made (3 s). `final-gate.zsh` runs it |
| `archives.py` | Compares one list with one archive, for `ARCHIVES.zsh`. `hn-build finds` asks the packages with the app's own look-up |
| `changed.py`, `last-passed.json` | Which games changed since the last version that passed, and the matches picked from that. The lists of pieces it compares lie in `build/final/pieces`; without them every game counts as changed. `final-gate.zsh all` runs it, and commits nothing: do that with the version. 4 s, no lock |
| `lib/gate.zsh` | What `final-gate.zsh` knows about its app, and its last lines |
| `off-turn.py` | Shows from the engines' code that some pieces may run beside the turn. Under a minute (says), slot, only reads. Exit 2: unknown engine. `--self-test` needs no game files |
| `screen-120hz-judge.py` | Judges one frame log of `SCREEN-120HZ.zsh` and names the cause. Seconds, no lock. `--self-test` |
| `steady.py` | A player who stands still sees nearly the same picture again and again: nothing comes and goes. One picture from before View must show that the graphics changed, and each that no film runs. `final-gate.zsh games` runs it on Halo 2's Metropolis with Anniversary graphics (`h2-33-still`). Seconds, no lock |
| `vision.py` | Halo 4's list has every depth-only shape for Promethean Vision too. `H4-GH-PIPELINES.zsh` runs it. Seconds, no lock |
| `left-out.py` | What each list builder leaves out, by kind, is no more than somebody has looked at and accepted with a reason in `left-out/GAME.tsv`. The list checks and `BOOT-H1-H2.zsh build` run it. Seconds, no lock |
| `offline/hn-h1-pipelines/maps.py` | Every piece of every Halo CE map has pipelines that read it where it lies, and every near material its shader. `BOOT-H1-H2.zsh build h1` runs it. 10 s, no lock |
| `h3-frames.py` | Judges one frame log of `H3-FINAL.zsh screen`. Seconds, no lock. Exit 1: a limit is missed |
| `h3-tour.csv` | Controller input for four players, read by the matches |
| `lib/common.zsh` | Functions the checks share: crash reports, network, licences, warm targets. `source` it, it does nothing alone |
| `P1.0-hooks/` (`Cargo.toml`, `Cargo.lock`, `src/lib.rs`) | A second hook library that `P1.0.zsh` links, to show that hooks can be swapped |

The sealed checks are in `referee/`: read and run them, never change them.
