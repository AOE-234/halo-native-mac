# Turning Windows x64 code into Mac code ahead of time

> Research report by an Opus 5.6 helper, 24 December 2026, unedited. Web claims are leads to check against the linked page or by running them, not proven facts.

# Turning the seven x64 DLLs into native arm64: best method

**Verdict:** Start from **decanter**, lift to C, and compile with clang. Use SwARc as a second opinion on exact instruction results. I read code and docs but ran no recompiler. Lines marked † are my inference.

## 1. Tools

**Can take x64 PE today**
- **decanter** (MIT):
  - It has NEON versions of SSE–AVX2, promoted registers, D3D11 on Metal, XAudio2 and a differential test harness. Its author reports Yakuza 0 playable at 75–95 fps on an M3. https://github.com/arnavbonigala/decanter
  - Yakuza 0 is the closest match to your input: MSVC, 13.3 MB .text, 64,396 .pdata entries, no CFG table. https://github.com/arnavbonigala/decanter/blob/main/docs/yakuza0-analysis.md
  - Risk: it was published on 10 Dec 2026 and had 0 stars when I looked. https://github.com/arnavbonigala/decanter
- **x86recomp**, now called **SwARc** (MIT):
  - It lifts 32-bit and x64, including AVX. https://github.com/JTM-rootstorm/SwARc
  - x64 is "in progress". SEH unwinding exists, but catching hardware faults inside `__try` is still open. D3D11 is only planned; I found no D3D11 source file. https://github.com/JTM-rootstorm/SwARc/blob/main/ARCHITECTURE.md
  - Its only x64 Windows game, Quake II Enhanced, just boots. Dungeon Siege is playable; Call of Duty 1 and LEGO Star Wars are in-game. https://jtm-rootstorm.github.io/SwARc.site/
  - Forks run 32-bit GTA IV (https://github.com/Awis13/liberty-pro-max) and Dark Souls (https://github.com/aplaino/darksouls-mac).
- **x64-mac-recomp** (MIT):
  - It runs 64-bit Team Fortress 2 (31 DLLs, alpha) and Portal: Revolution. https://github.com/Zertrox123/x64-mac-recomp/blob/main/docs/COMPATIBILITY.md
  - Its float code is unsafe to copy: plain C casts for CVTTSS2SI, and MXCSR stored but never applied. https://github.com/Zertrox123/x64-mac-recomp/blob/main/tools/lift64.py
- **recomp-forge** (Apache-2.0): x86-64 PE to C or Cranelift. Its 160,000-function example is a Linux game hosted on Windows. https://github.com/finalpantasy/recomp-forge

**Lifters and research**
- **Remill** is active, but its current source has RSQRTSS and no RCPSS, RCPPS or RSQRTPS. https://github.com/lifting-bits/remill/blob/master/lib/Arch/X86/Semantics/SSE.cpp
- Remill does work at game scale: 32-bit Black Ops II, about 150,000 functions, 60 fps on an M1. It needed lifter patches and custom optimisation passes. https://github.com/adrbn/bo2-mac
- McSema is archived (https://github.com/lifting-bits/mcsema). Anvill was last pushed in 2024 (https://github.com/lifting-bits/anvill). BinRec was last pushed in 2023 (https://github.com/trailofbits/binrec-tob).
- Rellic only turns LLVM bitcode into C (https://github.com/lifting-bits/rellic). RetDec is a decompiler (https://github.com/avast/retdec).
- rev.ng reads PE but is decompiler-focused and hosted on Linux x86-64. https://rev.ng/blog/whats-new-2026
- Polynima handles multithreaded x86/x64 at a 1.23× slowdown. https://doi.org/10.1145/3627703.3650065
- Lasagne is static and inserts proven fences. https://doi.org/10.1145/3519939.3523719
- Arancini is hybrid, so it keeps a runtime translator. https://doi.org/10.1145/3779212.3790127
- ElevatorII is fully static, but ELF-only, single-threaded, without C++ exceptions, and its code is 51× larger. https://arxiv.org/abs/2611.19577

**Rosetta 2's own output**
- It translates one x86 instruction at a time, removes unused flags, pairs CALL/RET with BL/RET, and falls back to a JIT. https://dougallj.wordpress.com/2022/11/09/why-is-rosetta-2-fast/
- Koh Nakagawa's AOT research is archived, last pushed 2021. https://github.com/FFRI/ProjectChampollion

**C, LLVM IR or arm64?** C.† The x64 game ports above all use it, clang does the register allocation, and each function stays readable and replaceable.

## 2. Correctness traps and remedies

**Memory ordering**
- Hardware TSO is not available to you:
  - Apple documents the switch for Linux VM guests. https://developer.apple.com/documentation/virtualization/accelerating-the-performance-of-rosetta
  - On macOS the kernel sets it for Rosetta. The public workaround is a kernel extension for M1. https://github.com/saagarjha/TSOEnabler
- Remedy: LDAPR loads, STLR stores, full barriers for LOCK/MFENCE. https://github.com/Zertrox123/x64-mac-recomp/blob/main/docs/DEEP_DIVE.md
- Gaps to close: x64-mac-recomp leaves misaligned and 128-bit accesses unordered (https://github.com/Zertrox123/x64-mac-recomp/blob/main/runtime/cpu64.h). decanter orders both (https://github.com/arnavbonigala/decanter/blob/main/include/y0rt.h).
- Cost evidence conflicts:
  - On M3 Max, LDAPR takes 0.5 cycles against 0.33 for LDR; STLR takes 1 against 0.5. https://acl.inf.ethz.ch/teaching/fastcode/2025/benchmarking_m_series_apple_cpus.pdf
  - On M2 Pro, FEX ran about 41–85% faster with hardware TSO than with software ordering. https://aurorasilicon.org/blog/hello-neo/
- Is ordering only shared accesses defensible? Not provably here:
  - Microsoft's emulator does it using compiler metadata, and treats everything as shared when that is missing. The option needs VS2019 16.10 or later, so your VS2017 DLLs should lack it. https://learn.microsoft.com/en-us/cpp/build/reference/volatile?view=msvc-170
  - Exempt only stack slots whose address never escapes.†
  - FEX turns off vector and memcpy ordering by default and reports no known broken game. That is evidence, not proof. https://fex-emu.com/FEX-2406/

**Floating point**
- This Mac's `sysctl hw.optional.arm` reports FEAT_AFP=1, FEAT_RPRES=1, LRCPC2=1 and no LRCPC3 entry (local read).
- RCPPS/RSQRTPS:
  - Intel and AMD differ, and the difference can be stored as a small table. https://robert.ocallahan.org/2021/09/emulating-amd-rsqrtss-etc-on-intel.html
  - Use correctly rounded results, as SwARc does (https://github.com/JTM-rootstorm/SwARc/blob/main/src/x86/sse.h). Use a captured table if you must match one PC exactly.†
  - RPRES only raises Arm's estimate to 12 bits. https://www.mail-archive.com/qemu-devel@nongnu.org/msg1092391.html Do not expect x86 bits from it.†
- FTZ without DAZ cannot be expressed with the ordinary FZ bit. https://github.com/arnavbonigala/decanter/blob/main/docs/yakuza0-analysis.md FEAT_AFP separates input flushing. https://www.mail-archive.com/qemu-devel@nongnu.org/msg1092424.html
- NaN order and out-of-range conversions (0x80000000): copy decanter's helpers. https://github.com/arnavbonigala/decanter/blob/main/include/y0rt.h
- x87: use SwARc's SoftFloat model. https://github.com/JTM-rootstorm/SwARc/blob/main/ARCHITECTURE.md

**Control flow**
- Flags: compute them all, then delete the dead ones by liveness analysis. https://github.com/arnavbonigala/decanter
- Function discovery: .pdata alone is not enough. Yakuza 0 had 9,227 direct call targets without an entry. Combine .pdata, call targets, .reloc code pointers and RIP-relative LEAs, and abort loudly on unknown targets. https://github.com/arnavbonigala/decanter/blob/main/docs/yakuza0-analysis.md
- Jump tables: read entries while they stay inside the function's .pdata range. https://github.com/JTM-rootstorm/SwARc/blob/main/ARCHITECTURE.md
- SEH, C++ exceptions, setjmp: keep a guest stack with real return addresses, unwind over the original tables, and resume by frame RSP. https://github.com/JTM-rootstorm/SwARc/blob/main/ARCHITECTURE.md
- VS2017 predates `__CxxFrameHandler4`, so expect handler 3. https://devblogs.microsoft.com/cppblog/making-cpp-exception-handling-smaller-x64/

**System assumptions**
- TEB: give each thread its own at the x64 offsets. https://github.com/JTM-rootstorm/SwARc/blob/main/ARCHITECTURE.md
- Pages: track 4 KB guest pages in software over 16 KB host pages. https://github.com/arnavbonigala/decanter/blob/main/host/k32_mem.c
- Timing: fixed 10 MHz QPC. https://github.com/arnavbonigala/decanter/blob/main/host/k32_time.c Derive RDTSC from the same clock.†

## 3. Verification

**Fastest automatic pass/fail:** per-instruction, then per-function differential tests on your own DLLs' bytes.
- decanter runs about 1,180 instruction snippets with 0 hard failures. https://github.com/arnavbonigala/decanter/blob/main/docs/yakuza0-analysis.md
- Its reference is Unicorn, with an x86_64 helper for native runs, which on a Mac means Rosetta. https://github.com/arnavbonigala/decanter/blob/main/recomp/harness.py
- Unicorn has bugs of its own (LOCK NEG flags). Random inputs never reached 31% of tested sites, and only 39 of 80 planted bugs were caught. https://github.com/arnavbonigala/decanter/blob/main/docs/yakuza0-analysis.md
- So seed tests with register and memory states captured from the running game.†

**Other layers**
- FEX has 2,309 assembly tests with expected results. https://github.com/FEX-Emu/FEX/tree/main/unittests/ASM
- SingleStepTests has no x86-64 suite; its Intel line stops at the 80386. https://github.com/SingleStepTests
- Record/replay: Black Ops II runs guest threads as coroutines on one host thread, so runs repeat with one change at a time. https://github.com/adrbn/bo2-mac
- Formal proof:
  - It found 29 McSema bugs and proved 2,254 of 2,348 benchmark functions. https://www.ideals.illinois.edu/items/115576
  - arm-tv found 45 LLVM arm64 backend bugs. https://www2.cs.utah.edu/~regehr/papers/arm-tv.pdf
  - Keep it for hot functions.†
- Record Rosetta references now: general-purpose Rosetta ends with macOS 27. https://developer.apple.com/documentation/apple-silicon/about-the-rosetta-translation-environment

## 4. Performance

| System | Result |
|---|---|
| ElevatorII, static | 2.48× native time with a profile, 3.40× without; Box64 2.53×, QEMU 12.7× https://arxiv.org/abs/2611.19577 |
| MirrorBall, static via LLVM | 6.64× mean over nine programs https://arxiv.org/abs/2609.16423 |
| Rosetta 2, M1 | 78–79% of native in Geekbench https://www.macrumors.com/2020/11/15/m1-chip-emulating-x86-benchmark/ |
| FEX with hardware TSO | 70–92% of native https://aurorasilicon.org/blog/hello-neo/ |
| Dark Souls, M5 Pro | Static port: 30 fps cap at 1.1 cores. CrossOver: 13.1 fps at 2.5 cores; graphics layers differ https://github.com/aplaino/darksouls-mac |

**What matters most, in my order†**
1. Register promotion and NEON SSE. MirrorBall blames its overhead on registers kept in memory. https://arxiv.org/abs/2609.16423
2. Dead-flag removal and direct calls.
3. Native SSE, native CRT maths, PGO and ThinLTO together: GTA IV went from 34–88 to 71–83 fps. Threading help plus 397 hot functions in plain C++ then gave about 90. https://github.com/Awis13/liberty-pro-max/blob/main/docs/building.md
4. Rewriting hot matrix code: native skinning took one Black Ops II scene from 17.8 to 30.3 fps. https://github.com/adrbn/bo2-mac
5. Native middleware where you hold a Mac licence.
6. Removing the guest stack, last, because unwinding depends on it.

## Recommended route

Fork decanter at a fixed commit and lift all seven DLLs to C with ordering on everywhere except proven-private stack slots. Before booting anything, run its instruction and function tests on your DLLs' own instructions, with Rosetta and one real Intel or AMD PC as extra references. Settle floating-point control, reciprocals and exceptions next, because those are decanter's documented weak spots. Then bring up one DLL headless with recorded inputs and compare its state with the original at each step. Only after that, replace the CRT, middleware and hottest functions with native code, using profiles and keeping the lifted version as the reference.

## Cheapest experiment that would sink it

Take the largest DLL and one CPU-heavy function captured with real inputs. On the M5 Pro, time it three ways: lifted with ordering, lifted without, and original under Rosetta. Also count unsupported instructions and unresolved indirect jumps. The route fails if the ordered build misses your frame budget while the unordered one meets it, or if jump targets cannot be fully listed.

## Not verified

- No head-to-head of static x64 output against Rosetta on the same CPU-only code turned up.
- LDAPR/STLR cost on M5 is unmeasured.
- decanter's frame rates are self-reported. Its analysis document says ordering was untested under real concurrency, though its build now enables it. https://github.com/arnavbonigala/decanter/blob/main/host/Makefile
- I could not open the full Arancini, Lasagne or Polynima papers, so those lines rest on abstracts.
- That Rosetta reproduces Intel's reciprocal tables rests on one third-party test. https://github.com/ibraud/SheepRazor/pull/25
- I found no public macOS TSO entitlement, but absence is hard to prove.
- Intel SDE and Souper were not researched.

Project files are untouched. I deleted my temporary downloads and left a scratch folder named `pe`, which is not mine.
