# Setting up Halo Native on a Mac

> **Current limit:** A complete `Halo Native.app` cannot be built from a fresh checkout today because several local inputs (menu assets, fonts, companion archives, and pre-compiled startup shaders; see Section 4) are not in this repository. Meanwhile, you can convert the game engines from your own copy, build the Rust crates and run the tests that do not need game files or `Content.json` (1060 passed; the remaining tests need your own game files, `Content.json`, or other build files not in this repository and fail without them; `HN_HALO_FOLDER` points `hn-menu` and most of `hn-app` to another folder), and help fill those gaps.

This guide walks through building **Halo Native** from source on a Mac, starting from nothing installed. It traces the scripts in this repository as they exist today and lists the external files that are not yet included in the repository.

> **Bring your own legal copy.** This repository contains no game files, binaries, maps, shaders, fonts, or art. You must supply your own legally owned Windows copy of **Halo: The Master Chief Collection**. Never download copyrighted game files or bypass copy protection.

## 1. Requirements

- **Mac:** Apple Silicon Mac. Built and tested on one **Apple M5 Pro** (48 GB RAM, macOS 27.3.1, Xcode 27.3, Metal 4; see [docs/measured-facts.md](docs/measured-facts.md)). Other Apple Silicon Macs are untested.
  - `Info.plist` sets `LSMinimumSystemVersion` to `26.0` (`arm64` only).
  - `.cargo/config.toml` and `convert/compile.py` currently pass `apple-m5` CPU flags; on an M1–M4 Mac you must change those flags to match your chip.
- **Free disk space:** At least **100 GB free** (most build scripts refuse to start with less than 100 GB free).
- **Your own game files:** A legally owned Windows installation of **Halo: The Master Chief Collection** (tested with build `2025.08.16.178512.1-Release`).

## 2. Install the tools

1. **Xcode and Command Line Tools:** Install Xcode from the App Store or Apple Developer, open it once to accept the license, and select it:
   ```zsh
   sudo xcode-select -s /Applications/Xcode.app
   ```
2. **Homebrew packages** (`cmake`, `ninja`, `jq`, `imagemagick` for `magick`):
   ```zsh
   brew install cmake ninja jq imagemagick
   ```
3. **Rust toolchain** (edition 2024, `rust-version = "1.100"`, tested with `1.100.1`):
   ```zsh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```
4. **`uv` (Python runner)** — used for `unicorn==2.1.4`, `capstone==5.0.9`, `pefile==2024.8.26`, `meson==1.9.1`, `numpy==2.6.0`, `pillow==13.0.0`, and `opencv-python-headless==5.1.0.95`:
   ```zsh
   curl -LsSf https://astral.sh/uv/install.sh | sh
   ```
5. **Install the build-lock helper** included in this repository (scripts expect it at `~/bin/build-lock.zsh`; `cp -n` keeps an existing helper if you already have one):
   ```zsh
   mkdir -p ~/bin && cp -n tools/build-lock.zsh ~/bin/ && chmod +x ~/bin/build-lock.zsh
   ```
   This stand-in runs the command after `--` immediately, so run only one heavy build at a time.
6. **Warm Cargo and `uv` caches** (because several scripts set `CARGO_NET_OFFLINE=true` and `uv run --offline`, including `tools/lobby-art/pictures.py`):
   ```zsh
   cargo fetch --locked
   uv run --no-project --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python -c "import unicorn, capstone, pefile"
   uv run --no-project --with numpy==2.6.0 --with pillow==13.0.0 --with opencv-python-headless==5.1.0.95 python -c "import numpy, PIL, cv2"
   uvx --from meson==1.9.1 meson --version
   ```

## 3. Where your game files go

Scripts default to reading your Master Chief Collection folder (read-only) at:

```text
~/Desktop/Projects/Halo/Library/Halo The Master Chief Collection/
```

If you keep it elsewhere, update the path in the scripts (or symlink/place your read-only copy there). Inside that folder, the scripts read:

- `d3dcompiler_47.dll`
- `MCC/Binaries/Win64/bink2w64.dll`
- `MCC/Binaries/Win64/xaudio2_9redist.dll`
- `halo1/halo1.dll` and `halo1/maps/`
- `halo2/halo2.dll`, `halo2/MOPP.dll`, and `halo2/maps/`
- `groundhog/groundhog.dll` and `groundhog/maps/`
- `halo3/halo3.dll`, `halo3/waves/{L360,Q10,WaveShell-Xbox,WavesLibDLL}.dll`, and `halo3/maps/`
- `halo3odst/halo3odst.dll` and `halo3odst/maps/`
- `haloreach/haloreach.dll` and `haloreach/maps/`
- `halo4/halo4.dll` and `halo4/maps/`

Nothing in this repository modifies your game folder.

## 4. What is missing today

This repository grew on one Mac and contains source code only. Before you can finish a full seven-game `Halo Native.app` from scratch, be aware of the inputs that scripts expect on disk and that are **not** in this repository:

- **Menu assets (`Content.json`, `Assets/`, `Fonts/Blender.ttf`, `Fonts/BlenderThick.ttf`):** `crates/hn-app/bundle.zsh:117-155` and `checks/final-gate.zsh:76` copy these from `~/Desktop/Projects/Halo/work/build` (another project's build folder). Without `MENU`, `bundle.zsh` can still pack a command-line test app, but double-clicking it has no lobby UI (`crates/hn-app/bundle.zsh:8-9`).
- **Four UI fonts (`Eurostile.ttf`, `TVNord.ttf`, `TVNordBold.ttf`, `Mono.ttf`):** `crates/hn-app/bundle.zsh:116` and `checks/final-gate.zsh:63` copy these from `build/step0-reference/runs/fix1/Game/drive_c/Couch/Fonts`.
- **App icon (`build/icon-round-2/b.icns`):** `crates/hn-app/bundle.zsh:18-21` requires this file in the main checkout and stops without it; it is not in this repository. Any `.icns` file of your own at that path works.
- **Controller pictures:** `tools/lobby-art/controllers.zsh` (called at `crates/hn-app/bundle.zsh:131`) reads seven PNG files from Smash Native's public `assets/guide` folder (https://github.com/AOE-234/smash-native). Point `HN_PAD_GUIDE` to that folder, or place it where the script looks.
- **Shared companion static libraries (`build/shared-objs/*.a`) and extra Halo 1/2 companion archives:** `checks/final-gate.zsh:38-40,65` links 17 archives (the 7 engines, `libmopp.a`, `build/shared-objs/lib{bink2w64,waves_l360,waves_q10,waves_waveshell_xbox,waves_waveslibdll}.a`, plus additional archives under `build/h1-objs/slots11-13/*.a` and `build/h2-objs/slots10-14-16/*.a`). `tools/relift-coop-engines.zsh` converts the 7 engines and `mopp`, but no single script in the repo builds `build/shared-objs/` or those extra companion archives.
- **Pre-compiled HLSL/DXBC startup shaders (`build/odst-reach/texts`, `build/odst-reach/compiled`, `build/p1-6/texts`):** Required by `checks/P2.7.zsh:4,47`, `checks/BOOT-ODST-REACH.zsh:41`, `checks/ODST-FULL-ARCHIVE.zsh:4,36`, `checks/ODST-REACH-PIPELINES.zsh:7,19`, `checks/H4-GH-PIPELINES.zsh:4`, and `checks/SHARDED-ARCHIVES.zsh:5,57-62`.
- **MinGW cross-compiler (`build/toolchain/bin/x86_64-w64-mingw32-clang`) and Wine reference runtime (`build/step0-reference/{Halo Couch.app,runtime}`):** Required by `offline/hn-h2-pipelines/compile_texts.zsh:13,20-35` (called from `checks/BOOT-H1-H2.zsh:36`) to compile Halo CE / Halo 2 shader variants with `d3dcompiler_47.dll`.
- **Initial Halo 1 / Halo 2 archive trees and baseline pipeline lists:** `checks/BOOT-H1-H2.zsh:29-31,49-57` expects pre-existing `build/h1-archive`, `build/h2-archive` (with `SHA256SUMS`), `build/boot-h1-h2/texts`, and `build/h2`. `checks/ODST-FULL-ARCHIVE.zsh:37` and `checks/SHARDED-ARCHIVES.zsh:65` compare newly generated lists against pre-existing `build/{odst,reach,gh,h4}/pipelines.json`.
- **Original game captures and reference recordings (`build/step0-reference/captures`, `build/step0-reference` recordings):** Required by `checks/P1.7.zsh:9,30`, `checks/P2.7.zsh:4,27`, and `checks/final-gate.zsh:114-118` (`checks/recordings.py`).

Because of those missing build artifacts, a fresh checkout cannot complete `checks/final-gate.zsh build` end-to-end without supplying or recreating those inputs.

## 5. Build steps in order

Run all commands from the root of the repository, one heavy job at a time.

### Step 1: Build the offline shader converter (DXMT v0.80 + LLVM 15.0.7)

Downloads and builds pinned LLVM `15.0.7` and DXMT `v0.80` (`airconv`) inside `build/step0-shaders/vendor` (nothing is installed system-wide):

```zsh
~/bin/build-lock.zsh --slot --max 3 --wait 3600 -- zsh tools/step0-shaders/setup.sh "$PWD/build/step0-shaders"
```

When pipeline scripts later source `offline/hn-build/airconv/env.zsh`, it automatically applies `offline/hn-build/airconv/ahead-of-time.patch` into a sibling folder and builds `libairconv.a`.

### Step 2: Generate the game inventory (needed by Halo CE conversion)

`offline/hn-h1-pipelines/convert.py` reads `build/games-prep/inventory.json` (`tools/relift-coop-engines.zsh:34`). Create it with:

```zsh
mkdir -p build/games-prep && uv run tools/games-prep/inventory.py "$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection" build/games-prep/inventory.json
```

### Step 3: Convert the seven engines to ARM64 static libraries

Convert all seven game engines plus Halo 2's `MOPP.dll` (`convert/README.md`, `tools/relift-coop-engines.zsh`):

```zsh
mkdir -p build
tools/relift-coop-engines.zsh build
```

You can also convert a single engine (`h3`, `odst`, `reach`, `h4`, `gh`, `h1`, `h2`, or `mopp`), or convert Halo 3 alone with `crates/hn-app/objects.zsh` (about 1 minute).

| Game | DLL(s) converted | Converter driver | Output archive |
| --- | --- | --- | --- |
| Halo: CE (`h1`) | `halo1/halo1.dll` | `offline/hn-h1-pipelines/convert.py` | `build/h1-objs/slots11-13/libhalo1.a` |
| Halo 2 (`h2`, `mopp`) | `halo2/halo2.dll`, `halo2/MOPP.dll` | `offline/hn-h2-pipelines/h2lift.py` | `build/h2-objs/slots10-14-16/libhalo2.a`, `libmopp.a` |
| Halo 2: Anniversary MP (`gh`) | `groundhog/groundhog.dll` | `offline/hn-h4-gh-pipelines/convert.py` | `build/gh-objs/libgroundhog.a` |
| Halo 3 (`h3`) | `halo3/halo3.dll` | `convert/engine.py` | `build/h3-objs/libhalo3.a` |
| Halo 3: ODST (`odst`) | `halo3odst/halo3odst.dll` | `offline/hn-odst-reach-pipelines/engine_with_tables.py` | `build/odst-objs/libhalo3odst.a` |
| Halo: Reach (`reach`) | `haloreach/haloreach.dll` | `offline/hn-odst-reach-pipelines/engine_with_tables.py` | `build/reach-objs/libhaloreach.a` |
| Halo 4 (`h4`) | `halo4/halo4.dll` | `offline/hn-h4-gh-pipelines/convert.py` | `build/h4-objs/libhalo4.a` |

Success prints `RELIFT DONE:` with 0 unconverted instructions and 0 untraced jumps.

### Step 4: Build pipeline lists and Metal 4 archives for each game

Each game has its own offline pipeline list builder (`offline/`) and archive script (`checks/README.md`). Times below are from `checks/README.md`:

| Game | List builder crate | Commands | Output | Typical time |
| --- | --- | --- | --- | --- |
| Halo 3 | `offline/hn-pipelines` | `tools/run.zsh checks/P1.7.zsh` then `checks/P2.7.zsh` | `build/halo3-archive` | ~20 s + 95–233 s |
| Halo 3: ODST | `offline/hn-odst-reach-pipelines` | `checks/ODST-REACH-PIPELINES.zsh make` then `checks/ODST-FULL-ARCHIVE.zsh` | `build/odst-archive` | 17–89 s + 61–78 s |
| Halo: Reach | `offline/hn-odst-reach-pipelines` | `checks/ODST-REACH-PIPELINES.zsh make` then `checks/SHARDED-ARCHIVES.zsh reach` | `build/reach-archive` | up to 189 s |
| Halo 4 | `offline/hn-h4-gh-pipelines` | `checks/H4-GH-PIPELINES.zsh` then `checks/SHARDED-ARCHIVES.zsh h4` | `build/h4-archive` | 51–99 s + up to 189 s |
| Halo 2: Anniversary MP | `offline/hn-h4-gh-pipelines` | `checks/H4-GH-PIPELINES.zsh` then `checks/SHARDED-ARCHIVES.zsh gh` | `build/gh-archive` | up to 189 s |
| Halo: CE & Halo 2 | `offline/hn-h1-pipelines`, `offline/hn-h2-pipelines` | `checks/BOOT-H1-H2.zsh build` | `build/h1-archive/played`, `build/h2-archive/played` | 10 s – 8 min |

Optional: `HN_BUILD_TOOL=<path/to/hn-build> offline/shorten.zsh FROM TO` strips pipelines that runtime lookup never selects.

### Step 5: Build and pack `Halo Native.app`

Once all 17 static libraries, all 7 `*-archive` folders, the fonts, and the menu folder are in place:

```zsh
checks/final-gate.zsh build
```

This compiles `hn-app` with `HN_GAME_LIBS` and runs `crates/hn-app/bundle.zsh PROGRAM ARCHIVE FONTS APP MENU COLLECTION`, which copies pipelines, generates `pipelines.index`, embeds notices and licences, writes `Info.plist`, and ad-hoc signs `build/final/Halo Native.app`.

Expect `PASS one app: build/final/Halo Native.app, ...`.

### Step 6: Verify the app

- Check archives against the current commit (~65 s, up to 5 GB RAM):
  ```zsh
  checks/ARCHIVES.zsh --app "build/final/Halo Native.app"
  ```
- Run random hidden matches across all seven games (~2 min for 8 matches):
  ```zsh
  checks/random-play.py "build/final/Halo Native.app" --matches 8
  ```
- Run the full release gate (up to 45 min):
  ```zsh
  checks/final-gate.zsh all
  ```

## 6. First start and controllers

- Copy `build/final/Halo Native.app` to your preferred apps folder (for example `~/Desktop/Games`) and open it.
- On the first start — and once after any macOS update — the app builds its Metal driver programs before opening the lobby. Hold **Back** to quit during preparation.
- Saves and settings live in `~/Library/Application Support/Halo Native`. For manual CLI tests, always pass `--private DIR` so you do not touch your saves.
- **Controllers:** Every menu in the app works with a controller alone. If no controller is connected for 4 seconds, the pairing screen opens automatically. Xbox, PlayStation, Switch Pro, Joy-Con pairs, and Switch 2 controllers are found and connected inside the app without opening macOS settings, and controllers that support wired play can also be used with a cable. macOS asks for permission for the Desktop folder, Bluetooth, and, only when voice typing is first used, microphone and speech recognition; those prompts need a mouse or trackpad.

## 7. What usually goes wrong

- **`less than 100 GB free`:** Free up disk space until at least 100 GB is available.
- **Offline Cargo or `uv` errors:** Run `cargo fetch --locked` and the `uv` warm-up commands in Section 2 while online before running offline scripts.
- **Illegal instruction or compiler CPU error on M1–M4 Macs:** Change `target-cpu=apple-m5` in `.cargo/config.toml` and `-mcpu=apple-m5` in `convert/compile.py` and `tools/relift-coop-engines.zsh`.
- **Workspace test failures without game files or `Content.json`:** Many tests in `hn-menu`, `hn-app`, `hn-h4`, `hn-groundhog`, `hn-odst`, and `hn-reach` read your game files and `Content.json` (a missing menu file) and fail without them. On a fresh checkout, 1060 passed; the remaining tests need your own game files, `Content.json`, or other build files not in this repository and fail without them. Set `HN_HALO_FOLDER` to point `hn-menu` and most of `hn-app` to another folder.
- **Match stops with exit code 71 or 70:** Exit 71 means a missing graphics pipeline (archives out of date with code) and now happens only with `--strict`, as every automated check starts matches, or when a compute step is missing; otherwise a normal match leaves that piece out and lists it in `Missing pieces.txt` in the app's private folder. Exit 70 is unchanged and means an unknown engine function. Logs are saved in `~/Library/Application Support/Halo Native/Stopped matches`. Run `checks/ARCHIVES.zsh --app APP` to verify program and archives match the same commit.

## 8. Let an AI agent do it

If you already own Halo: The Master Chief Collection and are comfortable letting a coding agent run terminal commands on your Mac, it can handle the checks, path edits, and build steps for you.

**Have ready first:**
- This repository cloned on your Mac.
- Your legally owned Master Chief Collection folder on disk (know its path).
- At least 100 GB of free disk space and Xcode installed.

**Prompt to paste into your AI agent:**

> Read `SETUP.md` in this repository from top to bottom before doing anything. First explain clearly to me that a complete `Halo Native.app` cannot be built from a fresh checkout today because of the missing inputs listed in Section 4, and tell me what I can still do meanwhile (convert the engines from my own copy, build the Rust crates and run the tests that do not need game files or `Content.json`, where 1060 passed and the remaining tests need my own game files, `Content.json`, or other build files not in this repository and fail without them, or help fill the gaps). Then inspect my Mac (chip, macOS version, Xcode, Rust, uv, Homebrew tools, free disk space) and report what is ready and what needs to be installed. Ask for my approval before installing any software or changing system settings. Never download any game files, keys, or copyrighted assets, never upload anything from my Mac, and never modify my original Halo: The Master Chief Collection files (treat them as read-only). Install `tools/build-lock.zsh` into `~/bin/build-lock.zsh` with `cp -n` (keeping any existing helper), then walk through the steps I choose in order. If any step fails or hits a missing file, stop immediately, show me the exact error and file path, and tell me what is needed to continue.
