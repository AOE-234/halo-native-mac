# Halo 2 only

What the seven engines share is in `hn-mcc`; `crates/hn-app/src/classic.rs` starts this engine through its shared host.

* One to four players on one Mac, in the campaign and in multiplayer, in classic and in Anniversary graphics. What has
  been played, and what stopped, is in `work/reports/46-boot-h1-h2.md`, `52-h2-rule-pipelines.md` and
  `59-h2-anniv-rule-pipelines.md`.
* `verify` checks the engine, the shared Bink, the Havok file and the two Miles files. The converted slots are 10 and 14
  to 16, with Bink in 1.
* `load` installs the Windows functions and the sound output before the images are bound, because the table of Windows
  functions cannot change afterwards. `miles` is the output device that the original Miles code writes to.
* In the app the game's shader texts are answered by `hn-app/src/shader_compiler.rs`, and the one shader with
  tessellation (the lit smoke) is made by `hn_shaders::lit_particles` and `hn-d3d11/src/h2_particles.rs`. Unknown keys
  and texts stop by name: nothing is compiled during play.
* `shaders` (answers by shader key, from `permutations.json`) and `particles` (the smoke as a compute function) serve
  only the test runner in `crates/hn-h1/boot`.
* Its pipelines come from `offline/hn-h2-pipelines`. `checks/BOOT-H1-H2.zsh` builds and plays the game; `checks/H2.zsh`
  checks the files, the archive and this crate.

## Reproduction

Run from the worktree root. Use fresh output directories. The converter
replaces directories it owns. The Halo 2 extension reads the existing Python
converter and adds release-specific jump table extents and tail calls.
At 0x5af12b it guards a nonreturning bounds failure before the inline table.
There is no edit to game bytes on disk or to the shared converter.

```zsh
export PATH="$HOME/.cargo/bin:$PATH" PYTHONDONTWRITEBYTECODE=1
B=$HOME/Desktop/Projects/halo-native/build
T="$B/step0-reference/Library/Halo The Master Chief Collection/halo2"
H="$B/h2"
L="$HOME/bin/build-lock.zsh"
slot=("$L" --slot --max 3 --wait 3600 --)
py=(uv run --offline --no-project --quiet --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python)
W="$B/h2-3"
O="$B/h2-objs/slots10-14-16"
$slot $py offline/hn-h2-pipelines/h2lift.py --jobs 9 --out "$W/lift" "$T/halo2.dll=10" "$T/MOPP.dll=14" "$T/mss64.dll=15" "$T/mss64dsp.flt=16"
$slot $py convert/compile.py --jobs 9 --include crates/hn-abi/include "$W"/lift/{halo2,mopp,mss64,mss64dsp.flt}
mkdir "$O" || exit 1
for d in halo2 mopp mss64 mss64dsp.flt; do
    ar rcs "$O/lib$d.a" "$W/lift/$d"/*.o
    cp "$W/lift/$d/manifest.json" "$O/lib$d.manifest.json"
done
```

The existing Track 3 extraction and conversion packs can be reused.
For a fresh extraction run the first seven commands below. For a normal
check run only the last one after setting B, H, W and slot as above and
creating W if necessary. An existing archive must match the list,
package, OS, GPU and checksums. The checker refuses stale archives.
The check links all 17 converted images of the seven games, so the other
games' object folders have to be in B too, `h1-objs/slots11-13` among them.

```zsh
$slot checks/H2.zsh --build-tool
tool="$W/target/release/hn-h2-pipelines"
args=("$T" "$H" "$B/games-prep/hlsl/halo2-0xb5cf50.hlsl")
"$tool" extract $args
$slot "$tool" packs $args
$slot "$tool" convert $args
$slot "$tool" draw $args
$slot checks/H2.zsh > "$W/verified.log" 2>&1
```

For a timed load, while the Mac is idle and before scratch cleanup, run
`"$L" --exclusive --wait 3600 -- offline/hn-h2-pipelines/archive.zsh load`.
The reported sum covers Metal's per-shard pipeline loads in separate fresh
bundles. It excludes checksum and file I/O time, app launch and driver warm-up.
Each check regenerates rules from all 43 v13 files and compares the exact list
before validating either archive. The original starter archive is separate.
