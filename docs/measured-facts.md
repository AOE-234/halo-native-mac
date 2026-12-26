# Measured facts (24 December 2026)

Measured on the local Mac from the original files with the scripts in `tools/measure/`. Run them with `uv run tools/measure/NAME.py "GAME LIBRARY"`. They only read.

Game library (read-only): `$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection`, build `2025.08.16.178512.1-Release`.

## The Mac

Apple M5 Pro, 6 fastest cores of 18, 20 GPU cores, 48 GB memory, macOS 27.3.1, Xcode 27.3, Metal 4. Main screen: Dell S2725QS, 3840 × 2160 at 120 Hz. FEAT_LRCPC2, FEAT_AFP and FEAT_RPRES are present. About 197 GB free.

## The seven engines

All are x86-64 Windows DLLs from Visual Studio 2017, not packed, with full `.pdata` and `.reloc` tables and no Control Flow Guard table.

| Engine | Code size | Instructions | Functions | Indirect calls | Locked instructions | Different shaders found |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| halo3 | 7.3 MB | 1,741,588 | 18,065 | 6,995 | 804 | 15,008 |
| halo3odst | 7.7 MB | 1,820,700 | 18,903 | 7,255 | 875 | 10,759 |
| haloreach | 9.6 MB | 2,246,802 | 24,547 | 8,269 | 1,835 | 21,251 |
| halo2 | 11.6 MB | 2,712,246 | 30,222 | 23,394 | 5,393 | 51 (too low) |
| halo4 | 12.0 MB | 2,797,432 | 31,768 | 12,964 | 1,851 | 10,301 |
| groundhog (Halo 2 Anniversary multiplayer) | 12.0 MB | 2,799,473 | 31,806 | 12,896 | 1,840 | 8,807 |
| halo1 | 24.4 MB | 5,735,527 | 70,649 | 53,174 | 14,136 | 432 (too low) |

- Functions are primary `.pdata` entries. Small leaf functions have none, so the true number is higher. Instruction counts come from a straight pass over those ranges and include a few thousand data bytes.
- Vector code is almost all SSE. AVX: about 1,900 instructions each in halo3, halo3odst and haloreach, two or fewer elsewhere.
- halo4 and groundhog are near twins.
- `RCPPS`/`RSQRTPS` type instructions, whose results differ between processors: halo1 2,226, halo3 22, the others 12 or fewer.
- All seven import `CreateFiber`-type calls or `ConvertFiberToThread`, plus `RaiseException`, `RtlVirtualUnwind` and `VirtualProtect`.

- "Locked instructions" includes `xchg` forms that lock nothing, 138 of Halo 3's 804.
- Other Intel files the games load also need converting or replacing: `bink2w64.dll` (all seven), `mss64.dll` and `MOPP.dll` (Halo 2), the FMOD files (Halo CE) and the Waves sound files (Halo 3, ODST, Reach).

## Shaders

- 66,506 different shaders in plain sight, all shader model 5.0: pixel, vertex and a few compute. No geometry, hull or domain shaders were seen in that set.
- Halo 1 and Halo 2 hold more in packed files that this count did not open (`halo1/prebuild`, `halo2/h2_maps_win64_dx11`, `halo2/prebuild`).
- **All seven engines import `D3DCompile`**, so some shaders may be built from text while playing. Every caller has to be found.

## Leftover developer checks inside the engines (seen as text, not yet tried)

- **Six of seven, all but halo1,** contain `determinism_debug_manager_enable_game_state_checksum` and a command that compares log files when two copies drift apart (`..._enable_log_file_comparision_on_oos`). halo4 and groundhog also have `HaltOnDeterminismTickError`.
- halo1 has five weaker mentions of determinism and a network setting named `synchronous_out_of_sync`.
- halo3, halo3odst, haloreach, halo4 and groundhog can record saved films (`%s.film`).
- The text being there does not prove the code behind it still works in this release.

## The app to beat: Halo Couch 3.0.2

It runs the original Windows engines through Wine, FEX (Intel to Arm, while playing) and DXMT (Direct3D 11 to Metal, shaders while playing).

**It can use a switch in the chip for Intel's memory order.** FEX calls `thread_set_x86_64_compat` (in the Mac SDK, `mach/mach_traps.h:305`), and its loader is signed with Apple's `com.apple.developer.cross-architecture-support` permission. `Halo/work/arm/source/internals.md:188` says this is the default. Not watched in a running match. The research report that says this switch is unavailable is wrong on that point. FEX also takes number-handling shortcuts (`internals.md:195`), so today's app is not a perfect copy of an Intel PC.

 Its tests ran at **1280 × 720**, hidden, four players, aiming for 120. They count frames the game handed over, not frames seen on the screen.

| Game and map | Average fps | Longest gap |
| --- | ---: | ---: |
| Halo 3, Guardian | 120.00 | 19 ms |
| Halo 2, Burial Mounds | 119.98 | 9 ms |
| Halo CE, Battle Creek | 117.27 | 10 ms |
| Halo 4, Adrift | 119.35 | 47 ms |
| Reach, Corvette | 119.28 | 124 ms |
| Halo 2 Anniversary, Stonetown | 88.90 | 18 ms |
| ODST, Alpha Site | 100.45, then 119.83 on a repeat | 436 ms, then 51 ms |

These are 3.0.1 runs, and 3.0.2 changed only the launcher. Low- and normal-priority runs are mixed. Other work on the Mac was high in the first ODST run. A virtual button press was read by the game after a median of 4 to 6 ms, which is not yet a frame on screen. Sources: `Halo/work/arm/current-steady/Comparison.md`, `Halo/work/arm/current-timing/Latency.md`.

## Outside code already saved in `refs/` (not in git, treat as untrusted, nothing in it has been run)

- `refs/decanter`, commit `d248e55`, MIT. Turns Windows x64 games into arm64 C with a native Mac host. Orders memory accesses the way Intel does (`include/y0rt.h`) **except on the stack, which it assumes is always private** (`recomp/liftfn.py:662`, `:103`). That is unsafe when a stack address is handed to another thread. Draws Direct3D 11 through Metal (`host/d3d11.m`) and has a test harness that compares against an Intel emulator (`recomp/harness.py`). **Builds shaders while playing** (`host/d3d11.m:1049`, `:1070`, `:1086` and more places). Its author reports Yakuza 0 at 75 to 95 fps on an M3.
- `refs/installation08`, commit `88b6beb`, MIT. Its `i08/` folder converts six of these seven engines to C and knows the host interface MCC gives them (`i08/recomp/host/gamehost.cpp`). No Mac host, draws through Vulkan, and uses **plain loads and stores** (`i08/recomp/rt/i08rt.h`), which is unsafe on Apple chips. No table for groundhog.
- `x86recomp` (now SwARc), MIT, an older copy: `Smash Native/upstream/MacNativeGames/windows_games/ra2/third_party/x86recomp`.

## Lessons already paid for on this Mac

- **Smash Native:** full screen straight to the Dell (`DM_MAC_COMPOSITED=0`) made macOS run the game in slow motion for minutes. Composited full screen missed 0 to 1 of 3,242 refreshes. This goes against Apple's general advice, so test it here again. (`Smash Native/work/worklog.md`)
- **Smash Native:** 81,790 pipelines built ahead gave no compiles in play. `Smash Native/tools/no_compiler.sb`, `trace_compiles.py` and `every_refresh.py` show how that was proven.
- **BO2 Mac Port:** with Game Mode on, the GPU could sit at its lowest speed. A first visit to a map stuttered until its pipelines existed. (`BO2 Mac Port/scripts/stage-game-app.sh`, `METAL-REPORT.md`)
