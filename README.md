# Halo Native (macOS Apple Silicon + Metal)

Source code and build tools for running **Halo: The Master Chief Collection** natively on Apple Silicon Macs with Metal, covering all seven games in one app: Halo: Combat Evolved, Halo 2, Halo 2: Anniversary multiplayer, Halo 3, Halo 3: ODST, Halo: Reach, and Halo 4.

The tools convert the x86-64 game engines and Direct3D 11 shaders from your own copy ahead of time, so matches run offline and on one Mac without Wine, Rosetta, MoltenVK, Vulkan, or runtime JIT.

> **No game files included.** This repository contains only source code, conversion and pipeline tooling, verification scripts, and notes. It contains no game binaries, DLLs, maps, shaders, textures, audio, or copyrighted assets. You must supply your own legally owned copy of Halo: The Master Chief Collection. Not affiliated with Microsoft, Xbox Game Studios, or Halo Studios.
>
> **Status:** Work in progress. This is source code for people comfortable building software from the command line, not a download-and-play app. A complete `Halo Native.app` cannot be built from a fresh checkout today because several local build inputs (menu assets, fonts, companion archives, and pre-compiled startup shaders) are not in this repository; meanwhile you can convert the engines from your own copy, build the Rust crates and run the tests that do not need game files or `Content.json` (1060 passed; the remaining tests need your own game files, `Content.json`, or other build files not in this repository and fail without them), or help fill those gaps. Built and tested on one M5 Pro Mac; other Macs are untested. The author's own full build of this code, not a fresh checkout, passed automated tests and hidden matches in all seven games, but the new screens, voice typing, and in-app controller connection have not yet been tried by hand with real controllers and a microphone.

## Setup

See [SETUP.md](SETUP.md) for the full step-by-step guide from a fresh Mac to a built app, including tool versions, where your game files go, what inputs are still missing from the repository today, and a ready-to-paste prompt if you want an AI agent to walk through the setup for you.

## What is new

- **New main screen:** Shows the game, mode, and map on one side and one card for each player's controller on the other, with each controller picture moving with the real sticks and buttons.
- **Controls page:** Shows each player what every button does in the chosen game on a picture of their own kind of controller; during a match, the pause menu lists the buttons.
- **Controllers connected inside the app:** Finds and connects Xbox, PlayStation, Switch Pro, Joy-Con pairs, and Switch 2 controllers inside the app without sending you to macOS settings. Controllers that support wired play can also be used with a cable.
- **Player names:** Type names on an on-screen keyboard or speak them aloud. Speech is understood on the Mac itself, audio is never saved or sent, and the names appear in the match.
- **Multi-player Continue:** Continuing with 2 to 4 players resumes from the last checkpoint in Halo 3, Halo 3: ODST, Halo: Reach, and Halo 4 (for as many players as the checkpoint has). In Halo 2, multi-player runs start the mission again while keeping the old checkpoint.
- **Faster Halo 2 starts:** The first picture of a multi-player mission in Halo 2 appears about 0.26 seconds after loading finishes, instead of 6.2 seconds.
- **Smoother menus:** Pages are painted in the background and follow the screen's own rhythm. In a hidden 4K run, the longest stretch of main-thread work in one screen refresh fell from 164 to about 1 thousandth of a second, though a new page can still take up to about 0.17 seconds to appear the first time.
- **Playing past a missing piece:** A normal match plays on if one prepared piece of the picture is missing; the automated checks still stop there.
- **Earlier updates:** Background match preloading in the lobby, faster return to the lobby while still writing films and checkpoints, controller-only navigation across all app screens (macOS dialogs and launching the app still need a mouse), automatic display and audio-output selection, old mission checkpoints kept in `Saved games/older`, and the random-match checker in [checks/random-play.py](checks/random-play.py).

## How it works

- **Ahead-of-time conversion:** Converts the seven x86-64 engines to ARM64 ahead of time (`convert/`) and builds Metal shaders and pipeline archives offline (`offline/`).
- **No runtime shader compilation:** Graphics pipelines are prepared before the menu opens, and rebuilt once after a macOS update.
- **Offline, same-Mac play:** No online play, anti-cheat, or game server connections. Targets 120 fps on 120 Hz displays with native macOS controllers (`GCController`) and Core Audio (`XAudio2` translation).

## Before you build

- **Install the lock helper:** Scripts call `~/bin/build-lock.zsh`. Copy the included stand-in once before building (keep your own if you already have one):
  ```zsh
  mkdir -p ~/bin && cp -n tools/build-lock.zsh ~/bin/ && chmod +x ~/bin/build-lock.zsh
  ```
- **Adjust default paths:** Scripts and docs default to `~/Desktop/Projects/...` for the workspace and game library and `~/Desktop/Games` for the installed app. Update those paths for your Mac.
- **Machine-specific settings:** Build flags in `.cargo/config.toml` and `convert/compile.py` currently target Apple M5 (`apple-m5`) and have only been tested on one M5 Pro Mac.

## Repository layout

- **`crates/`** — Rust workspace: app (`hn-app`), lobby and saves (`hn-menu`), Windows/CRT/exception/fiber layers (`hn-abi`, `hn-hooks-default`, `hn-win32`, `hn-image`, `hn-eh`, `hn-turn`, `hn-math`), Direct3D 11 to Metal layer (`hn-d3d11`, `hn-metal`, `hn-shaders`, `hn-present`), audio and controllers (`hn-audio`, `hn-input`), spoken names (`hn-voice`), shared MCC host and co-op (`hn-mcc`, `hn-coop`), and per-engine crates (`hn-h1`, `hn-h2`, `hn-groundhog`, `hn-h3`, `hn-odst`, `hn-reach`, `hn-h4`).
- **`convert/`** — Ahead-of-time x86-64 engine conversion tools.
- **`offline/`** — Offline shader, pipeline-list, and archive builders (not linked into the app).
- **`checks/` & `referee/`** — Automated checks ([checks/README.md](checks/README.md)) and reference comparison harness.
- **`tools/`** — Measurement, PGO, slot, and window-run scripts.
- **`docs/`** — App behavior ([docs/app.md](docs/app.md)), contributor guide ([docs/helpers.md](docs/helpers.md)), architecture plan ([docs/plan.md](docs/plan.md)), measured facts ([docs/measured-facts.md](docs/measured-facts.md)), and failed approaches ([docs/tried.md](docs/tried.md)).

## License

- Original code in this repository is under the MIT License; see [LICENSE](LICENSE).
- Third-party code and Rust crates keep their own licenses; see [NOTICES.md](NOTICES.md). Every crate linked into the app uses only MIT, Apache-2.0, BSD, or Zlib licenses.
