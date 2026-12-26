# Halo Native (macOS Apple Silicon + Metal)

A clean-room native macOS ARM64 + Metal runtime and ahead-of-time conversion workspace for **Halo: The Master Chief Collection** (Halo: CE, Halo 2, Halo 2 Anniversary multiplayer, Halo 3, Halo 3: ODST, Halo: Reach, and Halo 4).

> **No game files included.** This repository contains **only** original Rust/Python/shell source code, conversion/pipeline tooling, verification suites, and design notes. It contains **zero** game binaries, DLLs, maps, shaders, textures, audio, or copyrighted assets. You must supply your own legally owned copy of Halo: The Master Chief Collection. Not affiliated with Microsoft, Xbox Game Studios, or Halo Studios.
>
> **Status:** Active work in progress.

## Design principles

- **Native ARM64 + Metal:** Ahead-of-time x86-64→ARM64 conversion and offline DXBC→Metal shader/pipeline compilation—no Wine, Rosetta, MoltenVK, Vulkan, or runtime JIT during gameplay.
- **Zero runtime shader compilation:** All graphics pipelines are baked offline and verified before opening the menu.
- **120 Hz pacing:** Targets 120 fps presentation on 120 Hz displays with native macOS controllers (`GCController`), Core Audio (`XAudio2` translation), and isolated per-run verification harnesses.
- **Permissive licensing:** Every crate linked into the shipping app uses only MIT, Apache-2.0, BSD, or Zlib code (no GPL/LGPL dependencies); see [NOTICES.md](NOTICES.md).

## Workspace layout

- **`crates/`** — Rust workspace crates: ABI/hooks (`hn-abi`, `hn-hooks-default`), app (`hn-app`), Windows/CRT/exception/fiber layers (`hn-win32`, `hn-image`, `hn-eh`, `hn-turn`, `hn-math`), Direct3D 11 → Metal translation (`hn-d3d11`, `hn-metal`, `hn-shaders`, `hn-present`), audio/input/menu (`hn-audio`, `hn-input`, `hn-menu`), MCC host layer (`hn-mcc`, `hn-coop`), and per-engine crates (`hn-h1`, `hn-h2`, `hn-groundhog`, `hn-h3`, `hn-odst`, `hn-reach`, `hn-h4`).
- **`offline/`** — Offline shader/archive/pipeline builders (never linked into the runtime app).
- **`convert/`** — Ahead-of-time x86-64 engine conversion tooling.
- **`tools/`** — Measurement, PGO, and display-pacing utilities.
- **`checks/` & `referee/`** — Automated verification scripts and reference comparison harness.
- **`docs/`** — Architecture plan ([docs/plan.md](docs/plan.md)) and measured facts ([docs/measured-facts.md](docs/measured-facts.md)).

## License

- Original code in this repository is licensed under the MIT License; see [LICENSE](LICENSE).
- Third-party Rust crate licenses and attributions are tracked in [NOTICES.md](NOTICES.md).
