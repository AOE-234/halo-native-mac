# Halo CE offline coverage

This is a partial draw catalogue plus a complete **shader inventory test** for the pinned DLL, and the rules for the pipelines of play. The catalogue was made before any game ran; the rules for play are now played on all ten missions (below). All addresses are RVAs in the DLL identified by `rules::DLL`.

## What the files prove

* `h1/pipelines.json` and its archive copy contain five Classic draw sites, 258 conditional Classic descriptions and nine input-layout probes. The original Track 2-2 signature list is retained as `h1/signatures.json` for checking the old `h1/ce.package` and the separate starter. The new package is `h1-archive/ce.package`.
* `h1-archive/list.json` includes the above plus 8,880 entries named `probe-*`. Those exercise remaining shader code in Metal. Their unobserved state choices must not be counted as gameplay coverage. In particular two Anniversary decal pixels have only register compatibility, and some vertex shaders have no matched pixel. The 9,152-entry count is the set checked by the loader.
* `evidence.json` has four sections in order. They are the DLL tables, five site records, per-family Anniversary macro dictionaries and per-map transparent surfaces. A family key starts with stage 1 (VS) or 2 (PS), followed by one-based macro indices. Its value indexes the zero-based binary list. The CRCs in all 628 source references agree with the installed initial textures pack.

## Reading the paths

Classic uses 32-byte effect records at 1b7c290. The selector at +8 is a default (c173d0, c4d38e). Some handlers override it or select a shader through a different table. The three motion sensor rules assume the setup at c4ecb0 remains bound. Shadow and water use the setups in c4dad8 and c0f398. The nine fixed texts return zero and only supply signatures to eleven layout calls at bf6cd4. They are never evidence of a pass being drawn.

For the generic pass, d46078 combines b4fac8's tag selector with bf42bc's live stream selector. d46167 chooses the blend triple through ae1078. d46642 calls d4c0f8, which binds the pixel shader retrieved at d4c48b. The map records preserve culling. The rule expands legal initialized streams 0 and 4 and considers a single-sample BGRA8 target with depth 40 or 45. This does not establish which stream or surfaces are bound, nor inherited stencil, depth bias, or separate-alpha state. Culling and depth/stencil tests are dynamic and outside the shared Metal pipeline key.

Anniversary looks up the two stages separately (21e8d2, 21e8f2, then an indirect fallback at 21e94d). The SDC dictionary validates 23,194 requests across 30 families. There is no draw ID in these records. 22de40 reads stream-specific format, semantic, offset and index bytes. 22df30 orders them by semantic and index for CreateInputLayout at 22dfc8. 229340 maps the texture selector to six view fields, recorded in store order. 202d70 copies a 64-byte material state, dispatches RGB and alpha selectors at offsets 40 and 41, maps depth/stencil and rasterizer controls, then creates three objects at 2034c8, 2034dd and 2034f1. 205c67, 205ca3 and 205cc7 bind those independently of VS/PS (204f69, 204fb9) and layout (2054d2). These tables alone cannot supply the live selectors. The mixed archive must not be used as a fallback for a missed draw. Full coverage still requires those bindings and the other Classic pass rules. No claim that the macro compiler at 22caaa is unreachable.

## The pipelines for play

`hn-h1-pipelines live HALO1 DRAWS WORK` (run by `checks/BOOT-H1-H2.zsh`) writes the lists that play is built from, in folders of at most 6,000 (one of 10,000 did not fit in an archive: docs/tried.md). A recorded draw of a shader that has rules must follow from them, or it stops.

The app gets only the archive's `played` folder (`crates/hn-app/bundle.zsh`); its `manifest.json` has the count. What the first list has beyond that and no draw can ask for is left out, each kind with its reason in `checks/left-out/h1.tsv`.

* Classic (`src/live.rs`): by effect table, map tags and the engine's states.
* Anniversary (`src/scene.rs`): from the 30 shader caches. Each family has a class in the DLL that sets the blend selectors, the write mask and the macros from the same parameters, so a pixel shader's macros give its state. 22fb30 lays out the vertex streams. `meshes.py HALO1` reads the packs and lists every mesh form with the families of its textures. 2d44b0 makes the targets.
* Shaders that the caches lack: the engine compiles them in play. `boot_h1_h2 ... discover` writes them to `boot-h1-h2/texts/h1`, `compile_texts.zsh BUILD h1` (beside Halo 2's rules) makes them ahead, and `live` puts them into `played/startup.texts` with the nine probes. `shipped HALO1 build/h1-anniversary` writes what both need. So far four, on The Pillar of Autumn and Keyes: two forms each of a honeycomb glass and of a metal office chair. The caches hold no pixel shader with `GLT_PARALLAX_SHADOW` or `GLT_MASK_HEIGHT`, so the engine compiles those in play.

All 521 recorded draws follow, on all ten missions, most of them in both graphics (26 December 2026; `final-gate.zsh` plays all ten in both). Until then the Anniversary half rested on reading alone and play proved it wrong: the scene is drawn as format 91 (sRGB), not 87; meshes can carry more than their shader names; and grass, trails and sparks have a stream for each copy. Two `particles` pixel shaders have no vertex shader in the caches.

What follows is about the older, sealed list.

## Reproduction

Run in this checkout with the project build lock, at least 100 GB free and a private warm target. Use fresh directories for D and A. The shared checks expect the installed build paths and acquire their own locks. The single-file attempt failed during serialization with MDB_MAP_FULL. The eight stamps bind each part to a deterministic subset of the sealed master with renumbered function indices. The checker verifies all parts before any Metal call and keeps all loaded states alive at once.

```zsh
export PATH="$HOME/.cargo/bin:$PATH" CARGO_NET_OFFLINE=true
B=$HOME/Desktop/Projects/halo-native/build
H="$B/step0-reference/Library/Halo The Master Chief Collection/halo1"
W=$B/h1-3
export CARGO_TARGET_DIR=$W/target
source offline/hn-build/airconv/env.zsh $B
M=offline/hn-h1-pipelines/Cargo.toml
T=$CARGO_TARGET_DIR/release
lock="$HOME/bin/build-lock.zsh"
mkdir -p "$W"
[[ -d $CARGO_TARGET_DIR ]] || cp -cR "$B/warm-target" "$CARGO_TARGET_DIR"
D=$(mktemp -d "$W/extract.XXXXXX")
A=$(mktemp -d "$W/archive.XXXXXX")
cargo build --release --locked --offline -p hn-build
cargo run --release --locked --offline --manifest-path "$M" -- "$H" "$B/games-prep" "$D" bloodgulch.map
cp -c "$D"/{list.json,pipelines.json,evidence.json,texts.bin} "$A/"
"$lock" --slot --max 3 --wait 3600 -- "$T/hn-build" convert "$A/list.json" "$D/shaders.pack" "$A/ce.package" "$D/metal"
"$T/hn-build" contains "$A/ce.package" "$A/pipelines.json"
cargo build --release --locked --offline --manifest-path "$M" --example ce_build
"$lock" --slot --max 3 --wait 3600 -- "$T/examples/ce_build" "$A"
(cd "$A" && shasum -a 256 list.json pipelines.json evidence.json ce.package texts.bin part-*/stamp part-*/pipelines-*.mtl4archive > SHA256SUMS)
# Check the installed h1 and h1-archive. Run only when idle.
checks/H1.zsh
```
