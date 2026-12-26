# D3D11 to Metal, shaders built ahead, even 120 Hz

> Research report by an Opus 5.6 helper, 24 December 2026, unedited. Web claims are leads to check against the linked page or by running them, not proven facts.

# Native Metal route for SM5.0 D3D11 engines: findings, 24 Dec 2026

I read sources only and ran nothing. "Reported" means a third-party project's own numbers. "Inference" is mine.

## 1. DXBC to Metal, offline

**Apple Metal Shader Converter 4.0**
- It "only accepts DXIL" ([Apple skill](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/compiling-with-metal-shaderconverter/SKILL.md)).
- Geometry and tessellation are emulated through mesh shaders ([Apple](https://github.com/apple/game-porting-toolkit/blob/main/docs/metal-shader-converter/porting-complex-pipelines.md)).
- Microsoft's `dxbc2dxil` can bridge DXBC, except label/call/fcall and interfaces ([DXIL spec](https://github.com/microsoft/DirectXShaderCompiler/blob/main/docs/DXIL.rst)).
- Apple advises against this: "avoid intermediate tools that transform the input IR" ([Apple](https://github.com/apple/game-porting-toolkit/blob/main/docs/metal-shader-converter/performance.md)).
- One project ships that bridge for vertex, pixel and compute only. It reports small maths differences across 67 operations ([PR 17](https://github.com/metalsharp/VKD3D-Proton-MacOS/pull/17)).
- Its licence reportedly allows distributing the library solely for shader conversion on Apple devices ([release note](https://github.com/metalsharp/VKD3D-Proton-MacOS/releases/tag/deps-metal-shaderconverter-4.0b3)).

**DXMT airconv (best fit)**
- It converts DXBC directly to LLVM IR/AIR. Its command-line tool has `-A`, "Write output as .metallib" ([source](https://github.com/3Shain/dxmt/blob/main/src/airconv/airconv_cli.cpp)).
- It builds natively for arm64 with LLVM 15 ([build guide](https://github.com/3Shain/dxmt/blob/main/docs/DEVELOPMENT.md)).
- Input layout, sample mask, dual-source and output formats are compile arguments ([header](https://github.com/3Shain/dxmt/blob/main/src/airconv/airconv_public.h)). The part of the tool I read passes only common options, so expect to write a small driver (inference).
- v0.80 was the last MIT release; later code is LGPL ([releases](https://github.com/3Shain/dxmt/releases)).
- Known gaps: geometry plus tessellation together, `DrawAuto`, isolines, appended or multiple stream output ([flags](https://github.com/3Shain/dxmt/blob/main/docs/COMPATIBILITY_FLAG.md)).

**SPIR-V and MSL routes**
- vkd3d's MSL output warns: "This is unsupported; you get to keep all the pieces" ([source](https://gitlab.winehq.org/wine/vkd3d/-/blob/master/libs/vkd3d-shader/msl.c)).
- DXVK's `dxbc-spirv` is a separate compiler with command-line tools ([repo](https://github.com/doitsujin/dxbc-spirv)). SPIRV-Cross then emits MSL ([repo](https://github.com/KhronosGroup/SPIRV-Cross)). This is a sound second opinion (inference).
- Reported on an M2, single runs: DXMT averaged 102.5 fps against 51.6–59.1 for DXVK over Vulkan in Star Swarm ([issue 14](https://github.com/fxgl/steamac/issues/14)).

**Hand-written MSL**
- Keep it for exceptions. Cyberpunk's team converted broadly, then refined "the smaller set of advanced shaders or edge cases" ([WWDC26](https://developer.apple.com/videos/play/wwdc2026/356/)).

All of these can run on the Mac at build time. I found no public SM5.0 conformance ranking.

## 2. No compile during play

**What Metal 4 offers**
- `metal-tt` turns metallibs plus a pipeline script into GPU binaries. Lookups can still miss for "no matching pipeline, incompatible OS, or incompatible GPU architecture" ([WWDC25](https://developer.apple.com/videos/play/wwdc2025/254/)).
- After an OS upgrade, "Metal may invalidate binaries", and shaders recompile from the IR in the archive ([Apple](https://developer.apple.com/documentation/metal/creating-binary-archives-from-device-built-pipeline-state-objects)).
- `failOnBinaryArchiveMiss` turns a silent compile into a visible failure ([Apple](https://developer.apple.com/documentation/metal/creating-binary-archives-from-device-built-pipeline-state-objects)).
- Unspecialised pipelines defer colour format, write mask and blend, at "a small GPU performance overhead" ([WWDC25](https://developer.apple.com/videos/play/wwdc2025/254/)).
- Reported on M2 Max: specialising took about 4 µs, and loading a base from an archive about 0.06 ms against 10–80 ms to build ([PR 122](https://github.com/seedds/nxnative/pull/122)).
- Reported on M5 Ultra: 241 offline pipelines cut summed pipeline time from 63–74 s to about 1 s ([PR 722](https://github.com/luciaengine/lucia-engine/pull/722)).

**Tool bugs to expect**
- `metal-tt` rejected the Metal 4 serializer's script when targeting iPhone ([PR 122](https://github.com/seedds/nxnative/pull/122)).
- Capturing descriptors and binaries together failed on 27.0.1 ([PR 4](https://github.com/pavlov-net/orr/pull/4)).
- The M5 Ultra project used the older `.mtlp-json` script format successfully ([PR 722](https://github.com/luciaengine/lucia-engine/pull/722)).

**State to enumerate**
- DXMT keys on: all shader stages, input layout, blend state, colour and depth formats, topology class, sample count, sample mask, rasterisation on/off, and index format ([source](https://github.com/3Shain/dxmt/blob/main/src/d3d11/d3d11_pipeline.hpp)).
- Metal 4's descriptor lists no depth or stencil format, which shrinks the set ([Apple](https://developer.apple.com/documentation/metal/mtl4renderpipelinedescriptor)).

**How others get coverage**
- Microsoft: programmatic generation is "bounded by the completeness of the title's pipeline list"; capture is "bounded by what the play sessions exercise". It recommends the former long term ([guide](https://github.com/microsoft/DirectX-Graphics-Samples/blob/master/Samples/Desktop/D3D12AdvancedShaderDelivery/readme.md)).
- Unreal derives PSOs from each component and mesh pass, and validation level 2 logs misses. Some global PSOs still escape ([Epic](https://dev.epicgames.com/documentation/en-us/unreal-engine/pso-precaching-for-unreal-engine)).
- Unity traces in the player and exposes cache-miss tracing ([Unity](https://docs.unity.com/en-us/engine/6000.6/script-reference/unityengine/rendering/graphicsstatecollection)).
- Fossilize records and replays state, so it covers only what was recorded ([Valve](https://github.com/ValveSoftware/Fossilize)).

So generate the list from the engines' own shader and state tables, and use replay only to audit it (inference).

## 3. Even 120 Hz

**Settings**
- With vsync on, Apple recommends `CAMetalDisplayLink`, `displaySyncEnabled = YES` and plain `present`. `presentAfterMinimumDuration` is for frame caps, not vsync ([Apple skill](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/presenting-metal-drawables/SKILL.md)).
- The Metal 4 order is `waitForDrawable`, commit, `signalDrawable`, `present` ([same](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/presenting-metal-drawables/SKILL.md)).
- Direct-to-display needs full screen, an opaque layer and RGB content ([Apple](https://developer.apple.com/documentation/metal/managing-your-game-window-for-metal-in-macos)).
- Three drawables is the default ([Apple](https://developer.apple.com/documentation/quartzcore/cametallayer/maximumdrawablecount)). An Apple engineer accepts two on macOS if you stay within budget ([forum](https://developer.apple.com/forums/thread/763426)). Start with three.
- Game Mode needs the games category plus full screen ([Apple skill](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/setting-up-macos-window/SKILL.md)).
- Apple recommends priority 45 for render threads ([Apple](https://developer.apple.com/documentation/xcode/analyzing-the-performance-of-your-metal-app)). `SCHED_RR` suits a dedicated render thread but permanently leaves QoS ([Tech Talk](https://developer.apple.com/videos/play/tech-talks/110147)).
- Use fixed 120 Hz first on both screens. External displays offer fixed or variable ([Apple](https://support.apple.com/102144)), and 120 Hertz is listed for built-in displays "depending on your device" ([Apple](https://support.apple.com/en-us/102297)).

**Noise floor**
- A trivial full-screen test app reported 118.8 fresh frames/s and 1.0% missed refreshes on an M2 Max built-in panel, macOS 27 beta ([repo](https://github.com/rrva/metal-display-link-pacing)). Always run such a control beside the game.

**Measurement**
- `presentedTime` is the on-screen host time; `0.0` means dropped or not yet presented ([Apple](https://developer.apple.com/documentation/metal/mtldrawable/presentedtime)).
- The HUD shows direct or composited mode, present delay and interval buckets ([Apple](https://developer.apple.com/documentation/xcode/understanding-metal-performance-hud-metrics)).
- HUD shader logging emits a signpost per compiled shader ([Apple](https://developer.apple.com/documentation/xcode/monitoring-your-metal-apps-graphics-performance)).
- Instruments' display track shows each frame's time on screen ([WWDC15](https://developer.apple.com/videos/play/wwdc2015/610/)).
- `metalperftrace` in macOS 27 exports session statistics as JSON ([WWDC26](https://developer.apple.com/videos/play/wwdc2026/388/)).
- LDAT uses a luminance sensor and needs an application to NVIDIA ([NVIDIA](https://developer.nvidia.com/nvidia-latency-display-analysis-tool)).

## 4. Traps

- **Passes:** every pass boundary costs a store plus a load. A 4K RGBA16Float target costs about 128 MB per boundary ([Apple](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/translating-to-metal4-api/references/tbdr-architecture.md)).
- **Hazards:** Metal 4 "considers all resources untracked" ([Apple](https://developer.apple.com/documentation/metal/understanding-the-metal-4-core-api)). Everything must also be in a residency set ([Apple](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/translating-to-metal4-api/references/cross-api-translation.md)).
- **WRITE_DISCARD:** old contents become undefined ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_map)). Give each discard, including constant buffers, fresh ring memory until the GPU finishes (inference).
- **D24S8:** DXMT emulates it with `Depth32Float_Stencil8` ([source](https://github.com/3Shain/dxmt/blob/main/src/dxmt/dxmt_format.cpp)). D3D uses different depth-bias formulas for UNORM and float, so shadows and decals can shift ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/direct3d11/d3d10-graphics-programming-guide-output-merger-stage-depth-bias)).
- **Typeless:** `pixelFormatView` and `shaderWrite` prevent lossless compression, so set them only where needed ([Apple](https://developer.apple.com/documentation/metal/optimizing-texture-data)).
- **Position:** invariance is off by default, and "equal" depth passes can lose pixels ([WWDC20](https://developer.apple.com/videos/play/wwdc2020/10631/)).
- **Fast maths:** DXMT is still trading speed against correctness here ([v0.73 notes](https://github.com/3Shain/dxmt/releases)). Converter 4.0 now assumes no NaN/Inf by default ([Apple](https://github.com/apple/game-porting-toolkit/blob/main/docs/metal-shader-converter/binding-model.md)).
- **Colour write mask:** a naive cast can drop channels ([Apple](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/debugging-rendering-issues/references/tier-1-instant-checks.md)).
- **Tessellation:** Metal 4 encoders drop it in favour of mesh shaders ([Apple](https://developer.apple.com/documentation/metal/understanding-the-metal-4-core-api)).
- **Stream output:** DXMT emulates it in the vertex shader ([header](https://github.com/3Shain/dxmt/blob/main/src/airconv/airconv_public.h)).
- **Fans:** Metal has only points, lines, line strips, triangles and triangle strips, so convert fans to indexed triangles ([Apple](https://developer.apple.com/documentation/metal/mtlprimitivetype)).
- **BC textures:** supported from Apple9; M5 is Apple10 ([tables, Oct 2026](https://developer.apple.com/metal/Metal-Feature-Set-Tables.pdf)).

I did not find primary sources for clip-space, pixel-centre, occlusion-query, pixel-shader UAV or deferred-context differences. Test each one.

## 5. Correctness

- RenderDoc has no Metal support, so its captures cannot replay on the new backend ([README](https://github.com/baldurk/renderdoc)). Record the engine's own D3D11 call stream and replay it into both backends (inference).
- WARP passes Microsoft's WHQL conformance tests and supports 11_0. It needs Windows ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/direct3darticles/directx-warp)).
- Settle disputes with the [D3D11.3 functional spec](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm).
- [Wine's d3d11 tests](https://gitlab.winehq.org/wine/wine/-/blob/master/dlls/d3d11/tests/d3d11.c) are a ready-made suite. Running them already produced DXMT fixes ([PR 256](https://github.com/3Shain/dxmt/pull/256)).
- Compare images with [FLIP](https://github.com/NVlabs/flip), per pass as well as per final frame (inference).
- Validation layers do not catch "wrong-but-valid" states ([Apple](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/porting-validate/SKILL.md)). Use them alongside `gpucapture` and `gpudebug`, new in macOS 27 ([Apple](https://github.com/apple/game-porting-toolkit/blob/main/game-porting-skills/skills/using-gpudebug/SKILL.md)).

## Recommended route

1. Convert every DXBC blob on the Mac at build time with a pinned airconv, using `dxbc-spirv` plus SPIRV-Cross or hand-written MSL only for shaders that fail comparison.
2. Generate the full pipeline list from the engines' shader and state tables, then use recorded play only to find omissions.
3. Build it with `metal-tt` for this GPU and OS, load everything before play with `failOnBinaryArchiveMiss`, treat any miss as a bug, and rebuild after each macOS update.
4. Render through a thin Metal 4 backend with merged passes and explicit barriers, presenting full screen and direct-to-display from `CAMetalDisplayLink` at fixed 120 Hz.
5. Accept each engine only when replayed frames match WARP or the original within a set FLIP limit, and its on-screen intervals match a trivial control app.

## Cheapest experiment that would sink it

Take about 20 of the hardest real shaders with their true state: tessellation, geometry, stream output, equal-depth pairs and D24S8 shadows. Run airconv, then `metal-tt`, then load them in a fresh process with `failOnBinaryArchiveMiss`, and compare the pixels with WARP. An unconvertible shader class, or archive misses that cannot be fixed, ends this route.

## Not verified

- Whether `metal-tt` accepts airconv output, or Metal 4 scripts for macOS on Xcode 27.3.
- Archive behaviour across a macOS 27 point update.
- Any airconv or pacing result on an M5 Pro, or on a 4K 120 Hz external display.
- The current Instruments label "Displayed Surfaces", and whether the sustained-execution entitlement applies on Mac.
- Console practice: Epic's engineering post refused automated access (403).
- apitrace's current D3D11 replay support, and Apple's own converter licence text.
