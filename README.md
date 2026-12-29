# Halo Native (macOS Apple Silicon + Metal)

Source code and build tools for running **Halo: The Master Chief Collection** natively on Apple Silicon Macs with Metal, covering all seven games in one app: Halo: Combat Evolved, Halo 2, Halo 2: Anniversary multiplayer, Halo 3, Halo 3: ODST, Halo: Reach, and Halo 4.

The tools convert the x86-64 game engines and Direct3D 11 shaders from your own copy ahead of time, so matches run offline and on one Mac without Wine, Rosetta, MoltenVK, Vulkan, or runtime JIT.

> **No game files included.** This repository contains only source code, conversion and pipeline tooling, verification scripts, and notes. It contains no game binaries, DLLs, maps, shaders, textures, audio, or copyrighted assets. You must supply your own legally owned copy of Halo: The Master Chief Collection. Not affiliated with Microsoft, Xbox Game Studios, or Halo Studios.
>
> **Status:** Work in progress. This is source code for people comfortable building software from the command line, not a download-and-play app. A complete `Halo Native.app` cannot be built from a fresh checkout today because several local build inputs (menu assets, fonts, companion archives, and pre-compiled startup shaders) are not in this repository; meanwhile you can convert the engines from your own copy, build the Rust crates and run the tests that do not need game files or `Content.json` (433 passed without them; 156 need those files, plus 2 need `cargo build -p hn-menu --examples`), or help fill those gaps. Built and tested on one M5 Pro Mac; other Macs are untested.

## Setup

See [SETUP.md](SETUP.md) for the full step-by-step guide from a fresh Mac to a built app, including tool versions, where your game files go, what inputs are still missing from the repository today, and a ready-to-paste prompt if you want an AI agent to walk through the setup for you.

## What is new

- **Match loaded ahead in the lobby:** After your selection settles, the lobby preloads the chosen match in the background so Play opens it faster.
- **Faster return to the lobby:** Leaving or restarting a match finishes the engine unseen while still writing its film and latest checkpoint.
- **Controller-only use:** Every screen in the app can be operated with a controller alone (macOS system dialogs and launching the app still need a mouse).
- **Screen and sound choice:** Picks the highest-resolution connected display at startup, supports moving between displays, and follows macOS audio output (preferring connected headphones or display speakers over built-in speakers until you choose otherwise).
- **Checkpoints kept:** Starting a new run moves the previous mission checkpoint into `Saved games/older` instead of deleting it.
- **Random-match checker:** [checks/random-play.py](checks/random-play.py) runs automated random matches across all seven games and records any failing match for replay.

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

- **`crates/`** — Rust workspace: app (`hn-app`), lobby and saves (`hn-menu`), Windows/CRT/exception/fiber layers (`hn-abi`, `hn-hooks-default`, `hn-win32`, `hn-image`, `hn-eh`, `hn-turn`, `hn-math`), Direct3D 11 to Metal layer (`hn-d3d11`, `hn-metal`, `hn-shaders`, `hn-present`), audio and controllers (`hn-audio`, `hn-input`), shared MCC host and co-op (`hn-mcc`, `hn-coop`), and per-engine crates (`hn-h1`, `hn-h2`, `hn-groundhog`, `hn-h3`, `hn-odst`, `hn-reach`, `hn-h4`).
- **`convert/`** — Ahead-of-time x86-64 engine conversion tools.
- **`offline/`** — Offline shader, pipeline-list, and archive builders (not linked into the app).
- **`checks/` & `referee/`** — Automated checks ([checks/README.md](checks/README.md)) and reference comparison harness.
- **`tools/`** — Measurement, PGO, slot, and window-run scripts.
- **`docs/`** — App behavior ([docs/app.md](docs/app.md)), contributor guide ([docs/helpers.md](docs/helpers.md)), architecture plan ([docs/plan.md](docs/plan.md)), measured facts ([docs/measured-facts.md](docs/measured-facts.md)), and failed approaches ([docs/tried.md](docs/tried.md)).

## License

- Original code in this repository is under the MIT License; see [LICENSE](LICENSE).
- Third-party code and Rust crates keep their own licenses; see [NOTICES.md](NOTICES.md). Every crate linked into the app uses only MIT, Apache-2.0, BSD, or Zlib licenses.
