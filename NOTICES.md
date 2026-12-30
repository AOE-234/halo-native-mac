# Licences

What Halo Native contains that others wrote. The findings behind this list are in `work/reports/05-step0-open-questions.md`, section 2 (Step 0, Job 5). `checks/P1.0.zsh` fails if a crate is missing here or is GPL or LGPL.

**Rule:** the app contains only MIT, Apache-2.0, BSD and Zlib code. No GPL or LGPL, not even as an optional part.

## In the app

Everything that the crates under `crates/` use, first merged on 24 December 2026. `hn-app` links all of them.

| Part | Version | Licence | Copyright | Used by |
| --- | --- | --- | --- | --- |
| Rust standard library | 1.100.1 | MIT or Apache-2.0 | The Rust Project contributors | all |
| `libc` | 0.2.192 | MIT or Apache-2.0 | The Rust Project Developers | all |
| `bitflags` | 2.13.2 | MIT or Apache-2.0 | The Rust Project Developers | the `objc2` crates |
| `block2` | 0.6.2 | MIT | Mads Marquart and others | hn-app, hn-d3d11, hn-metal, hn-present, hn-input, hn-voice |
| `dispatch2` | 0.3.1 | Zlib, Apache-2.0 or MIT | Mads Marquart, Mary and others | hn-d3d11, hn-metal, hn-present, hn-input |
| `objc2` | 0.6.5 | MIT | Mads Marquart and others | hn-app, hn-d3d11, hn-metal, hn-present, hn-input, hn-menu, hn-voice, `objc2-metal` |
| `objc2-encode` | 4.1.0 | MIT | Mads Marquart and others | `objc2` |
| `objc2-foundation` | 0.3.2 | MIT | Mads Marquart and others | hn-app, hn-d3d11, hn-metal, hn-present, hn-input, hn-menu, hn-voice |
| `objc2-core-foundation` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | hn-present, hn-input, hn-menu |
| `objc2-metal` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | hn-app, hn-shaders, hn-d3d11, hn-metal, hn-present, hn-h2 |
| `objc2-quartz-core` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | hn-present, hn-menu |
| `objc2-app-kit` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | hn-app, hn-present, hn-menu |
| `objc2-core-graphics` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | hn-app, hn-present, hn-menu |
| `objc2-cloud-kit` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | `objc2-app-kit` |
| `objc2-core-data` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | `objc2-app-kit` |
| `objc2-core-image` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | `objc2-app-kit` |
| `objc2-core-text` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | hn-menu, `objc2-app-kit` |
| `objc2-core-video` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | `objc2-app-kit` |
| `objc2-io-surface` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | hn-menu |
| `objc2-game-controller` | 0.3.2 | Zlib, Apache-2.0 or MIT | the objc2 contributors | hn-app, hn-input |
| `ab_glyph` | 0.2.32 | Apache-2.0 | Alex Butler | hn-mcc |
| `ab_glyph_rasterizer` | 0.1.10 | Apache-2.0 | Alex Butler | `ab_glyph` |
| `owned_ttf_parser` | 0.25.1 | Apache-2.0 | Alex Butler | `ab_glyph` |
| `ttf-parser` | 0.25.1 | MIT or Apache-2.0 | Yevhenii Reizner and others | `owned_ttf_parser` |
| `serde` | 1.0.230 | MIT or Apache-2.0 | David Tolnay, Erick Tryzelaar | hn-abi, hn-d3d11, hn-h3, hn-h4, hn-menu, hn-metal, hn-odst, hn-reach |
| `serde_core` | 1.0.230 | MIT or Apache-2.0 | David Tolnay, Erick Tryzelaar | `serde` |
| `serde_json` | 1.0.157 | MIT or Apache-2.0 | David Tolnay, Erick Tryzelaar | hn-app, hn-d3d11, hn-h2, hn-h3, hn-h4, hn-menu, hn-metal, hn-odst, hn-reach |
| `itoa` | 1.0.19 | MIT or Apache-2.0 | David Tolnay | `serde_json` |
| `memchr` | 2.8.4 | MIT or Unlicense | Andrew Gallant | hn-metal, `serde_json` |
| `zmij` | 1.0.23 | MIT | David Tolnay | `serde_json` |

`ab_glyph`, `ab_glyph_rasterizer` and `owned_ttf_parser` are under Apache-2.0 alone, so the finished app has to carry that licence's text (`LICENSE` in each crate) beside this file.

*Lockfile verification (30 December 2026):* all 34 external crates in `cargo tree --workspace --all-features --target all` match `Cargo.lock` and this table; 0 GPL or LGPL crates. New since 25 December: `objc2-io-surface`, for the menus' shared surfaces; its features `IOSurfaceRef`, `IOSurfaceTypes`, `libc` and `objc2-core-foundation` bring in no further crate.

Code by others that is part of our own files, all MIT:

| Part | Where | Copyright and notice |
| --- | --- | --- |
| decanter `d248e55`: register layout | `GuestCtx` in `crates/hn-abi`, after `include/y0ctx.h` | "Copyright (c) 2026 the decanter contributors" |
| decanter `d248e55`: converter and its C helpers, which become part of the converted game code | `convert/` | the same; `convert/LICENSE-decanter` |
| decanter `d248e55`: Windows functions in C | `crates/hn-win32/c/` | the same; `crates/hn-win32/c/LICENSE`, changes in its `README.md` |
| decanter `d248e55`: how exceptions are unwound, after `unwind.c`, ported to Rust | `crates/hn-eh` | the same |
| decanter `d248e55`: the answers of `cpuid` | `crates/hn-app/src/processor.rs` | the same |
| decanter `d248e55`: shape of the X3DAudio sums | `crates/hn-audio/src/x3d.rs` | the same |
| musl 1.2.3: maths, ported to Rust | `crates/hn-math` | "Copyright © 2005-2020 Rich Felker, et al.", Arm Limited, Sun Microsystems; all three in `crates/hn-math/LICENSE-musl` |
| Alpha Ring: the rules for more than two players in a campaign and in Spartan Ops, six games | `crates/hn-coop/rules.txt`, `crates/hn-h3/src/group.rs` | "Copyright (c) 2024 WinterSquire" |
| Alpha Ring, kirklandsig's fork (`CGameManagerSplitscreen.cpp`): the late join on "Dawn" | `crates/hn-coop/src/arrival.rs` | the same |
| Smash Native: controller protocols, rumble, the guide for connecting a controller, seats and button names, written anew in Rust | `crates/hn-input` | "Copyright (c) 2026 seedds"; `crates/hn-input/NOTICE.md` |

## Used while building only

Used by `serde` to write code while compiling. The offline tools in `offline/` use nothing that is not listed here or above, apart from airconv and LLVM below.

| Part | Version | Licence |
| --- | --- | --- |
| `serde_derive` | 1.0.230 | MIT or Apache-2.0 |
| `syn` | 3.0.10 | MIT or Apache-2.0 |
| `quote` | 1.0.47 | MIT or Apache-2.0 |
| `proc-macro2` | 1.0.107 | MIT or Apache-2.0 |
| `unicode-ident` | 1.0.27 | (MIT or Apache-2.0) and Unicode-3.0 |

## Build and test tools

None of these programs is in the app. One leaves something of its own in it: DXMT's converter comes with small Metal functions (`src/airconv/shaders`: sample positions, tessellation, `msad`), and puts one into a converted shader that needs it. They are MIT, "Copyright (c) 2023 Feifan He", with the text below. A search by name found none in the shaders built so far.

| Tool | Licence |
| --- | --- |
| DXMT v0.80 `589adb7` airconv (later versions are LGPL), linked into `offline/hn-build` only with its feature `airconv` | MIT, with parts under Zlib |
| LLVM 15, LLVM 23 tools in `build/toolchain` | Apache-2.0 with exception |
| SPIRV-Cross | Apache-2.0 |
| dxbc-spirv, pefile | MIT |
| Capstone, FLIP | BSD-3-Clause |
| Unicorn | **GPL-2.0**, runs as a separate test program only |
| NumPy, for the lobby's pictures (`tools/lobby-art/pictures.py`) | BSD-3-Clause |
| Pillow, the same | MIT-CMU |
| OpenCV (`opencv-python-headless`), the same | Apache-2.0; its ready-made package brings FFmpeg along (**LGPL-2.1**), which is not used and never in the app |
| ImageMagick, for the controller pictures (`tools/lobby-art/controllers.zsh`) | ImageMagick License |

The controller pictures themselves are not in this repository. `tools/lobby-art/controllers.zsh` says where they come from.

## Kept out altogether

vkd3d-shader, Wine's code, FFmpeg (LGPL). Apple's Metal Shader Converter.

Two were read, and nothing was copied out of them:

- Installation 08. Its licence is MIT, but where the owner's name belongs it still says "YOUR NAME OR GITHUB USERNAME". Some places in the engines' start block were first read there and then again in Halo 3's own code (`crates/hn-mcc/src/options.rs`).
- MinGW-w64's DirectX headers, partly from Wine, LGPL-2.1 or later. DXMT's converter is compiled with them. They hold only declarations, short macros and short inline functions, which section 5 of that licence leaves free. The app has none of them.

## MIT licence text

For every part above that is used under the MIT licence:

> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
