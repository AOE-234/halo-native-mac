# A new helper's first ten minutes

`AGENTS.md` has the rules. `work/now/` in the main folder has where each job stands: read it, only the leader writes it. `docs/app.md` says how the app behaves, `docs/tried.md` what failed already (start with its topic index), `checks/README.md` what each check needs and costs.

## Where things are

| Folder | What |
|---|---|
| `crates/hn-app` | the program: lobby process, match process, `bundle.zsh` |
| `crates/hn-menu` | every page before and during a match, saves, settings |
| `crates/hn-d3d11`, `hn-metal`, `hn-shaders`, `hn-present` | the graphics layer, the archives, the window |
| `crates/hn-input`, `hn-audio` | controllers, sound |
| `crates/hn-h1`, `hn-h2`, `hn-h3`, `hn-odst`, `hn-reach`, `hn-h4`, `hn-groundhog` | what one engine needs; `hn-mcc` what they share |
| `crates/hn-abi`, `hn-image`, `hn-win32`, `hn-eh`, `hn-turn`, `hn-math`, `hn-coop` | the engines' surroundings |
| `convert/` | Intel code to C |
| `offline/` | builds the pipeline lists and archives |
| `checks/`, `referee/` (sealed) | the checks |

Everything heavy lives in the main folder's `build/` (`git rev-parse --git-common-dir`, then `../build`). Read and clone from it; write in your own copy. A warm compile folder is `build/warm-target`, cloned with `clone_warm` of `checks/lib/common.zsh`.

## Repair a page of the lobby

- State and choices: `crates/hn-menu/src/room.rs` and `desk.rs`. Drawing: `src/ui/`.
- `cargo test -p hn-menu` needs no window. `tests/paint.rs` paints every page into memory and refuses text that is cut off; `HN_MENU_PAGES=DIR` keeps the pictures. `tests/by_controller/` walks every page with every kind of controller: a new page has to be named there.
- Then `tools/run.zsh checks/P5.5.zsh`.
- Words that the player reads are written by the model the job page names. Put a plain sentence in and list it: where, when, what it must say, how much room.

## Add a missing graphics piece

- The log of the stopped match ends with exit 71 and says what was asked for.
- The list builders: Halo 3 `offline/hn-pipelines`, ODST and Reach `hn-odst-reach-pipelines`, Halo 4 and Groundhog `hn-h4-gh-pipelines`, Halo CE `hn-h1-pipelines`, Halo 2 `hn-h2-pipelines`.
- A layout is listed as the app asks for it, without what the vertex shader leaves unread (`hn_shaders::state::as_asked`). `hn-build` refuses any other (report 99).
- Write a test in that crate that fails without the rule. Ask what else is left unsaid by the same call: other passes, other surfaces, blending and masks left from the draw before.
- Make the list anew and its archive (`checks/README.md`, "Pipelines and archives"; Halo CE and Halo 2: `BOOT-H1-H2.zsh build`), in your own build folder. Never write over the only copy of an archive. Say which folders the app has to be packed from.
- Then make the archive short: `offline/shorten.zsh` (`docs/app.md`). It goes on where it was stopped.
- What a list leaves out is counted in `checks/left-out/GAME.tsv`, each kind with a reason.
- Commit the failed match in `checks/failed-matches/`; it is played first from then on.

## Run one hidden match

```zsh
checks/random-play.py APP --matches 1 --only halo3-versus     # or --replay FOLDER, --known
```

APP is a finished `Halo Native.app` (default `build/final` of the main folder). The script gives the match a private folder of its own, mutes it, takes a game slot, and allows no network and no writing into the player's folders. It keeps every log in `build/random-play/`.

By hand it is `"APP/Contents/MacOS/Halo Native" play --mute --private DIR ...` (`--help` has the words), through `tools/game-slot.zsh`. **Never start the app without `--private` and a folder of your own: the default holds the player's saves.** Not while the player plays.

## Before you hand over

`cargo fmt --check`, `cargo clippy` with warnings as errors, the tests and checks of what you touched, one commit for each finished thing, and a report that says what was not tested.
