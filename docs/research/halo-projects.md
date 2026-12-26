# Existing Halo ports and decompilations

> Research report by an Opus 5.6 helper, 24 December 2026, unedited. Web claims are leads to check against the linked page or by running them, not proven facts.

**Best starting point:** the MIT source in [Installation 08's `i08/` folder](https://github.com/peanutpckrupper/installation08/tree/main/i08). It recompiles six of your seven DLLs ahead of time into C for arm64. Run [Project Reclaimer](https://projectreclaimer.dev/engine) first: this closed-source Mac app already plays five MCC games from a PC copy.

"Mac" means Apple silicon. Dates are last pushes, 2026.

## MCC DLL route

| Project | Target and progress | Licence, date | Runs today / renderer / Mac |
|---|---|---|---|
| [Installation 08 source](https://github.com/peanutpckrupper/installation08/blob/main/i08/README.txt) | [halo1, 2, 3, 3odst, reach, halo4](https://github.com/peanutpckrupper/installation08/blob/main/i08/recomp/host/games.c); no groundhog table; no completion figure | MIT (holder's name left blank), 14 Dec | Switch 2 arm64 and Linux hosts; Vulkan; in-game state not stated; no Mac host |
| [Project Reclaimer 0.10.15](https://github.com/ProjectReclaimer/project-reclaimer-releases/releases/tag/v0.10.15) | [halo3.dll, 22,894 functions translated](https://github.com/MAVProxyUser/ProjectReclaimerOSXNative/blob/main/shim/docs/native-client.md) | [Source private](https://projectreclaimer.dev/engine), 18 Dec | [Halo 3 and ODST "native"; CE, 2 and Reach experimental](https://projectreclaimer.dev/engine); Metal; Mac yes |
| [ProjectReclaimerOSXNative](https://github.com/MAVProxyUser/ProjectReclaimerOSXNative) | [Loads the halo3, haloreach and halo2 DLLs without Wine](https://github.com/MAVProxyUser/ProjectReclaimerOSXNative/blob/main/shim/docs/games.md) | None, 11 Nov | Playable; D3D11→OpenGL; needs Rosetta |
| [Recomp-Framework](https://github.com/Stooovie/Recomp-Framework) | Any x64 PE→C→Mac app; used on DOOM 2016 | MIT per README, 7 Dec | Mac yes; Vulkan/OpenGL only; no AVX |

Reclaimer breaks your no-JIT rule as written: it [translates on first start](https://projectreclaimer.dev/engine) into [MAP_JIT memory](https://github.com/MAVProxyUser/ProjectReclaimerOSXNative/blob/main/shim/docs/native-client.md).

## Source decompilations

All need console data, not MCC's, unless noted.

| Game | Target and progress | Licence, date | Runs today / renderer / Mac |
|---|---|---|---|
| CE: [punpckhdq/halo](https://github.com/punpckhdq/halo) | Xbox build 2342; [79.73% of code matched](https://decomp.dev/punpckhdq/halo) | AGPL-3.0, 18 Nov | Basis of the ports below |
| CE: [OpenCE](https://github.com/OpenCommunityEdition/OpenCE) | Same build; also loads MCC Halo 1 maps experimentally, but needs Xbox data to start | AGPL-3.0, 24 Dec | Playable. Mac: [OpenCE-macOS](https://github.com/channelramble/OpenCE-macOS), [VISR](https://github.com/VISR-CE/visr), both Metal |
| Halo 2: [halo2-decompiled](https://github.com/kirklandsig/halo2-decompiled) | Xbox retail; 11,326/11,326 functions byte-matched | GPL-3.0, 24 Dec | [Campaign in test](https://github.com/kirklandsig/halo2-decompiled/blob/main/port/README.md); Vulkan, 32-bit. [Mac/Metal fork](https://github.com/kirklandsig/halo2-decompiled/issues/792) stale since 26 Nov |
| Halo 3: [summers-aaron/halo-3](https://github.com/summers-aaron/halo-3) | 360 retail; claims 17,945 functions, 100% byte-matched | Amended MIT, 24 Dec | Playable; Vulkan. [Halo 3 Reloaded](https://github.com/madebyjordan/halo-3-reloaded/releases) ships an arm64 Mac beta [over MoltenVK](https://github.com/madebyjordan/halo-3-reloaded/blob/v1.0.0-beta.15/port/build/macos/README-macos.md) |
| ODST: [halo-3-odst](https://github.com/summers-aaron/halo-3-odst) | 360 disc 1; "zero stubs", no percentage | None shown, 23 Dec | Playable; Vulkan; Android arm64. [No Mac build](https://github.com/madebyjordan/halo-3-reloaded/releases/tag/v1.0.0-beta.1) |
| Reach: [ChimpsAtSea/Reach](https://github.com/ChimpsAtSea/Reach) | 360 debug build, 11 Jul 2011; [0.93% (675 of 167,996 functions)](https://decomp.dev/ChimpsAtSea/Reach) | GPL-3.0, 1 Oct | Not playable |
| Halo Online: [ManagedDonkey](https://github.com/twist84/ManagedDonkey) | ms23 1.106708; no percentage | None, 23 Oct | Windows mod project |

- I found no source decompilation of Halo 4, Halo 2 Anniversary multiplayer or any MCC DLL.
- [Chupathingy](https://github.com/ChupathingyCE/chupathingyce/blob/main/docs/halo2.md) (GPL-3.0, 24 Dec) plays MCC's Halo 2 and 3 maps on Mac, but on the CE engine, so it is not faithful. Halo 3 also needs one Xbox map.

## Console static recompilations

These need Xbox or 360 discs.

- **Halo 4:** [Halo4iOS](https://github.com/ibuhs/Halo4iOS) opened all 77 campaign start points on a Mac at about 30 fps, using Metal. It has no licence, and work stopped 20 Dec. [halo4recomp](https://github.com/Jauidev/halo4recomp) covers Android arm64 (GPL-3.0, 12 Dec).
- **Reach:** [HaloReachiOS](https://github.com/ibuhs/HaloReachiOS) was tested on a Mac with Metal, but later missions garble and work has stopped. [RecompiledHaloReach](https://github.com/Dyotson/RecompiledHaloReach) is playable on x64 Linux (MIT, 12 Oct).
- **Halo 3:** [reclaimed-ring-macos](https://github.com/MirandaCalls/reclaimed-ring-macos) runs at about 29 fps on an M3 Air through MoltenVK (no licence, 15 Oct).
- **Halo 2:** [halo2-recomp](https://github.com/dalves408/halo2-recomp) has a campaign playable start to finish, with an Android arm64 build but none for Mac (GPL-3.0, 24 Dec).
- **ODST:** none found.

## Checking correctness

- **Editing kits:** their executables name PDBs, for example `reach_tag_test.pdb`, but I found no published PDB files. The CE and Halo 2 kits are [32-bit x86, not x64](https://github.com/SutlabSol/MCC-Exposed/blob/main/inventory.csv). The other five are x64.
- **Kit analysis:** [MCC-Exposed](https://github.com/SutlabSol/MCC-Exposed) (MIT) has scripts that produce Ghidra pseudocode for all seven kits.
- **Symbols:** [halo-symbol-atlas](https://github.com/tinkerer-red/halo-symbol-atlas) (CC BY 4.0) publishes names taken from linker maps and PDBs. Its [index](https://github.com/tinkerer-red/halo-symbol-atlas/blob/main/index.csv) lists no MCC x64 binary, so names must be carried across by hand.
- **PDB:** punpckhdq says the [CE Anniversary beta](https://github.com/punpckhdq/halo) has usable debug symbols.
- **Formats:** [Assembly](https://github.com/XboxChaos/Assembly), [Reclaimer](https://github.com/Gravemind2401/Reclaimer) (a file viewer, unrelated to Project Reclaimer), [invader](https://github.com/SnowyMouse/invader), [ringhopper](https://github.com/FishAndRips/ringhopper), [blam-tags](https://github.com/camden-smallwood/blam-tags) and [c20](https://c20.reclaimers.net/general/mod-tools/). Excession only [publishes mods](https://c20.reclaimers.net/general/mod-tools/).

## (a) Is a source route realistic in the next months?

| Game | Answer |
|---|---|
| CE | Yes with an Xbox disc; Mac apps exist. From MCC data alone, the [importer is "early"](https://github.com/GDAndres98/hunter-importer) |
| Halo 2 | Yes with an Xbox disc, but the Mac host needs work |
| Halo 3 | Yes with a 360 disc; Mac beta exists |
| ODST | Likely with a 360 disc; needs a Mac port |
| Reach | No, 0.93% matched |
| Halo 4 | No, nothing exists |
| Halo 2 Anniversary multiplayer | No, nothing exists, not even a console recompilation |

With only the PC copy, none of these is ready to use. The DLL route is the only one that fits your files across all the games.

## (b) What most shortens the DLL route?

Installation 08's `i08/`. It [includes](https://github.com/peanutpckrupper/installation08/blob/main/i08/README.txt):
- the x64→C recompiler, with C++ exceptions and jump tables
- Windows API stand-ins
- MCC's host interface
- XAudio2
- a D3D11→Vulkan renderer

My suggested order:
1. Replace its Switch/Linux layer with a Mac one, starting with halo3.dll.
2. Use Reclaimer as the reference for Halo 3 and ODST behaviour.
3. Do groundhog last. It has a [map entry in the host](https://github.com/peanutpckrupper/installation08/blob/main/i08/recomp/host/gamehost.cpp) but no recompiled table.

## (c) Strongest reason it could fail

Nobody I found reports a fatal blocker. The evidence points to **graphics and Windows behaviour that differ per game**, not CPU translation:

- Installation 08's D3D11 layer says ["Only the methods Halo 3 uses do anything"](https://github.com/peanutpckrupper/installation08/blob/main/i08/recomp/host/h3x.cpp). Later patches cover other games, and CE's deferred contexts are a stopgap.
- The no-Wine loader's author needed [separate fixes per game](https://github.com/MAVProxyUser/ProjectReclaimerOSXNative/blob/main/shim/docs/games.md) and found speed [bound by draw-call cost](https://github.com/MAVProxyUser/ProjectReclaimerOSXNative).
- Reclaimer runs the other games on [one engine grown from Halo 3's](https://projectreclaimer.dev/engine), rather than five separate ones.

Two further risks:
- **Memory ordering (my inference):** Installation 08 emits [plain loads and stores](https://github.com/peanutpckrupper/installation08/blob/main/i08/recomp/rt/i08rt.h), which can cause rare threading bugs on arm64. Recomp-Framework [preserves x86 ordering by default](https://github.com/Stooovie/Recomp-Framework).
- **Debugging:** `haloreach.dll` is stripped, and one team says reading it gives ["plausible-looking wrong answers"](https://github.com/kyanite-rock/MCCVR-Halo-Build/blob/main/AGENTS.md).

## Could not verify

- That Installation 08's arm64 build reaches gameplay in any game. The [repository](https://github.com/peanutpckrupper/installation08) shows no arm64 result, and I ran nothing.
- Which MCC version Installation 08 expects.
- Whether Reclaimer translates the Reach and Halo 2 DLLs: [a third party says yes](https://github.com/MAVProxyUser/ProjectReclaimerOSXNative/blob/main/shim/docs/native-client.md), while [its own page](https://projectreclaimer.dev/engine) describes one shared engine.
- Whether Reclaimer's Metal is direct: that third party saw MoltenVK in 0.10.0.
- The Halo 2 and Halo 3 100% figures, which are self-reported and not on decomp.dev.
- The claim that Reach kit executables carry ["full symbols"](https://github.com/kyanite-rock/MCCVR-Halo-Build/blob/main/AGENTS.md).
- "Ares" and TagTool: I found no Halo engine project called Ares and no current TagTool repository.

GitHub was read through the signed-in `gh` account. No project files changed, and my scratch downloads are deleted.
