> **Historical Step 1 build plan (24 December 2026).** Kept for original architecture rationale and check design.
> For current project state, active rules, and next steps, read `work/now/native-halo.md` and `AGENTS.md`.

# Build plan: Halo 3 native, then the other six

Step 1 of `PROMPT.md`, written 24 December 2026 from `main` at `9de267b`; repaired the same day after the attack in `07r`. `AGENTS.md` wins over this plan wherever they disagree.

**How to read claims.** `[01r2]` means `work/reports/01r2-*.md`. **Measured** has a report or file behind it. **Design** is a decision made here that nothing has tested yet. Each design has a check that can fail it.

**Shorthand.** `B` = `~/Desktop/Projects/halo-native/build`. `S` = `B/step1-plan`, small scratch checks made for this plan (`S/run.sh`, output in `S/logs`). `HALO` = `~/Desktop/Projects/Halo` (read only). `LOCK` = `"$HOME/bin/build-lock.zsh"`. *slot* = `LOCK --slot --max 2 --wait 3600 --`. *alone* = `LOCK --exclusive --wait 3600 --`.

---

## 1. Architecture

### 1.1 What Step 0 settled, and what it did not

| Question | Measured | Not measured, so still a risk |
| --- | --- | --- |
| Speed of converted code | 1.36×, 1.33× on recheck, against today's app on 14 `halo3.dll` functions, one thread at a time [06b, 06br2] | The whole engine. Calls through pointers reached 1.20× [06br]. ThinLTO and PGO: Step 0 built with plain `-O2` (`tools/step0-tso-6b/build2.sh`) |
| Memory order | 0 order breaks in every controlled mode; 707 to 1,113 when running freely [06b, 06br2] | A real match in converted code |
| Several busy threads | 96.8 / 93.6 / 94.7% of one thread's work with 2 / 3 / 4 threads [06br2] | 79% beside six threads that are all waiting [06br2] |
| Does play fit one core | Worst quarter second 0.84 core = 7.0 ms of 8.33, Guardian, four players, 720p [06b, 06br] | Single-frame spikes, 4K, sound under load: that run was muted, and its sound mixer used 0.04 core. "5.2 ms at 1.36×" is arithmetic. R1.7 measures single frames first |
| Match loading | Two threads at 0.9 to 1.0 core for about 5.5 s; up to 1.4× longer by arithmetic [06b] | A real load |
| Unconverted code | 0 reachable instructions in 7 engines and 11 companion files with decanter's converter [01] | 22 jumps in companion files, untraced [01]. 18 are in Halo 3's: 9 in `WaveShell-Xbox`, 9 in `WavesLibDLL` |
| Exceptions | decanter's way costs 0.11×; Halo 3 has 1,199 such functions [01] | The replacement in 1.2 in a real engine. A small model of it works (`S/logs/eh.log`) |
| Shaders | All 15,008 convert [02ar]; 391 of 391 real pipelines load with the compiler blocked, 0 compiles [02b] | Drawing with 139 of the 386 draw pipelines and all 5 compute ones [02b] |
| Pixels | 763 of 763 draws repeated, 761 identical, 2 within 2 of 16.7 million depth steps [02b, 02br] | Whole frames |
| Screen | 0 of 9,000 misses in 4 of 10 modes, 25 s runs [04] | Anything longer than 25 s |
| Reference | Seed and film repeat in 16 of 16 runs; 127 of 129 required blocks [03, 03r2] | Other maps, four players, campaign |

**Six things the reports do not mention, found while writing and repairing this:**

1. **The engine cannot sit at its own address.** `halo3.dll` wants `0x180000000`, which is where macOS on Arm puts its shared system libraries (`mach/shared_region.h:89`). Step 0's tests moved it to `0x80_0000_0000` (`tools/step0-tso-6b/gen.py:16`). *Design:* all images and all game memory go to fixed ranges from `0x5A00_0000_0000` up. macOS grants that address (`S/logs/addresses.log`), and its upper half, 0x5A00, is rarely an ordinary number, which the comparison in section 3 needs; 0x80 is simply 128.
2. **The referee cannot yet compare our app with the original.** It compares unknown addresses by their low 16 bits (`referee/host/src/reference.rs`, `hash`). Our memory allocator gives different ones, so correct code would fail. Fixed in R1.2, before any native result exists.
3. **Maths functions can cause drift.** Halo 3 imports 23 from Windows' C runtime (`sinf`, `powf` and so on). Today's app uses Wine's own version of that file, whose maths is musl 1.2.3 built with fused multiply-adds (changed by Wine for `sinf`, `cosf`, `asinf` and `acosf`, where ours differs from it in the last digit at times). Installation 08's README blames small differences in exactly this for games drifting apart. Handled in 1.7 and P1.5.
4. **Recordings cannot give the full pipeline list.** Of 233 pipelines seen on The Storm, 117 appear in no other capture. Handled in P1.7 and P3.3.
5. **Unicorn does not know Intel's reciprocal estimates.** Its `rcpps` is a plain 1/x (2,000 of 2,000 exactly rounded, `S/logs/unicorn_rcp.log`). Intel's manual only limits the error. So neither can say which bits are right. Handled in 1.7.
6. **`halo3.tsv` cannot be matched byte for byte.** Its fifth column holds a memory address from the run that made it (bytes 4 to 11 of every `.bin` row: one address per game type, 11 in all). P2.3 compares it as a place in the engine.

### 1.2 Converted code

- **Converter:** our copy of decanter's `recomp/` (`d248e55`, MIT) plus Step 0's passes (`registers.py`, `dead_saves.py`, `private_stack.py`, `frames.py`, `waits.py`, `loud_fences.py`). This is the one that was measured. x86recomp was never timed here, so it is not used. Installation 08's converter leaves 61 Halo 3 instructions unconverted [01] and stays a second opinion on jump tables only.
- **Output:** C, compiled by Apple's clang with `-ffp-contract=off -fwrapv -fno-strict-aliasing`, ThinLTO, then PGO. LLVM IR directly only if a profile shows a cost C cannot avoid.
- **Order:** plain loads and stores, one thread in game code at a time (6b). Every loop and function entry looks at `solo_wanted`; a turn lasts 100 µs while others wait; a wait loop hands over at once.
- **Private-stack rule.** It decides which stack slots become C variables, so a hole is a wrong-code bug even with turns. Before it touches a whole engine, these known gaps close and become tests: the old value surviving in `bsf`/`bsr` of zero, 16-bit `lea`, `rep lodsq` with count 0 and `lahf` [01r2]; `mul [rax]` [06b]; `fxsave`/`xsave`; a called function reading a register it should leave alone [06br2]; a called function publishing its own stack arguments [01r2, 06b]. Any instruction the rule does not know counts as unsafe.
- **`solo_leave` fault [06br2]: one atomic word per waiter.** Today the leaving thread sets `go`, then reads `asleep` from memory that may be gone (`solo.c:82`). *Design:* both become one word, `state` = WAITING, ASLEEP or GO.
  - The leaver does one `exchange(state, GO)` and never touches the record again. Only if the old value was ASLEEP does it wake that address.
  - The waiter goes to sleep with `compare_exchange(WAITING → ASLEEP)`. If that fails, it already has the turn. So no wake-up can be lost.
  - GO is only ever written to a record taken from the queue under the lock, so a reused address can at worst get a needless wake-up, and every wait re-checks `state`. Waking an address that is gone returns "nobody there" (ENOENT), even when the memory is unmapped.
  - Records are never pooled. In test builds each is its own heap block, freed when its thread ends.
  - *Tried in C (`S/turn.c`, `S/logs/turn*.log`):* 6,000 short-lived threads, 120,000 turns, with forced 300 µs pauses after the exchange. 0 lost, 0 findings under ThreadSanitizer and under AddressSanitizer. Dozens to over a thousand late wake-ups per run, all harmless.
  - **It takes both sanitizers.** In a forced case, AddressSanitizer catches the old two-step way (exit 66). ThreadSanitizer passes it, because both steps are atomic. ThreadSanitizer is there for the queue and for game data touched without the turn.
- **One macOS priority for every thread that takes turns.** `os_sync_wait_on_address` does not lift the priority of the thread that holds the turn, so a low-priority one could be pushed aside while holding it.
  - `hn-turn` creates every such thread at `QOS_CLASS_USER_INTERACTIVE`. The first time a thread asks for the turn it checks its own class, and a wrong one stops loudly.
  - `SetThreadPriority` and `SetPriorityClass` never reach macOS. The number is stored, returned when asked for, and only orders `hn-turn`'s own queue: higher first, then first come, and anyone who has waited 1 ms goes first.
  - macOS can still interrupt any thread, so P1.3 measures how long turns really last on a busy Mac instead of assuming it.
- **Exceptions.** What is there (`S/logs/eh_tables.log`): 1,199 `.pdata` entries name a handler.

| Handler | Entries | What it needs |
| --- | ---: | --- |
| `__GSHandlerCheck` (`halo3+62154c`) | 385 | Nothing. It checks a stack cookie and always says "keep looking". These stay plain C like the other 16,866. The check on normal return stays; the one during a throw is dropped |
| `__CxxFrameHandler3` | 801, sharing 686 descriptions | 92 descriptions have `try` blocks (114 catch clauses). The others only run destructors |
| `__C_specific_handler` | 13 | 9 `__except`, 4 `__finally` only |

  *Design: search first, then one native C++ throw.*
  1. Only the 814 (801 + 13) are compiled as C++. Each keeps a small record on its native stack, linked per fiber: which function, its game frame, and its current state number. The state is known for every call when converting and stored only when it changes. Frames a handler can reach stay in game memory.
  2. `_CxxThrowException` and `RaiseException` walk those records and read the engine's own tables, running `__except` filters as Windows does, before anything is unwound. No catcher: exit code 70 with the throw's address.
  3. **Test walk before the throw.** `_Unwind_Backtrace` must get from here to the catcher's native frame. If a frame cannot be walked, we name it and end with exit code 70. Nothing has been thrown yet.
  4. One native `throw hn_unwind`. Each of the 814 that it reaches notes it and **leaves the native catch clause at once**. It puts the game's saved registers and stack pointer back from its record. Then, if it is not the catcher, it runs its own destructors and throws a new `hn_unwind` onward. If it is, it runs the converted catch code and goes on at the address that returns. So game code never runs inside a native catch clause, and a destructor or catch block may throw and catch by itself.

  *Rules that keep `std::terminate` out. P1.2 checks the first three in every build:*
  - **All** converted C is built with `-fexceptions`, not only the 814.
  - Assembly trampolines (`solo_give_way`, `solo_wait_again`, fiber entry) carry `.cfi_*` lines. Fiber and thread entry mark the end of the stack; a throw never crosses it.
  - Every Rust function that can have game code above it on the stack is `extern "C-unwind"`, made by one macro in `hn-abi`: host functions, the dispatcher for calls through pointers, and calls back into the game. The workspace uses `panic = "unwind"` in every profile, because with `abort` Rust stops a passing exception. No `catch_unwind` around game code, for the same reason.
  - A Rust panic never travels: the panic hook prints and ends with exit code 72.
  - Last net, so that even a mistake is no crash report: `std::set_terminate` ends with 73 and a SIGABRT handler with 74. Either one is a failed check, never a pass.

  *Tried (`S/eh/`, `S/logs/eh.log`):* 100,000 throws through plain C, an assembly trampoline, a Rust dispatcher and four C++ frames, with and without ThinLTO. All caught, 300,000 of 300,000 destructors ran, 100,000 more throws inside those destructors were caught there, and every Rust drop ran. An uncaught one ended with exit 70. No crash. Not tried: a real Halo 3 function, or what it costs.
- **Hardware faults inside `__try`** stop loudly. No test provokes one.
- **Calls through pointers.** One dense table per image, from code offset to function. Host functions have fake addresses in a reserved range that is never executable. **An unknown target prints the caller, the target and the engine offset, then ends with exit code 70.** It never guesses, returns zero or aborts.
- **Processor questions.** `cpuid` and `IsProcessorFeaturePresent` give the answers recorded in today's app, so the engine picks the same code paths.

**Rules for native code beside the game** (they make "one at a time" true):
1. Whoever reads or writes game memory holds the turn.
2. Every blocking call gives it up first.
3. Memory lent out (a file read under way) may be filled without the turn. "Finished" is announced while holding it.
4. The sound callback, Metal's callbacks and the encoder thread never ask for the turn. They use queues.
5. All turn-taking threads run at the same macOS priority, as described above (not checked in [06br]).

### 1.3 The boundary that keeps 6a possible

6a (Apple's Hypervisor framework, 1.04×, [06a]) is a fallback only if measured turn time breaks the limit in section 5 **and the player says it counts as native**. It is not built in Step 2. Four rules keep it open:
- Converted code reaches the outside only through the host-function table, never a system library.
- Game memory comes from one allocator that returns anonymous memory only. It is never a Metal buffer: sharing GPU memory with a virtual CPU can crash the whole Mac [06a].
- The table counts calls per frame from M2 on. At 0.76 µs per exit [06a], that prices the switch before anyone builds it.
- If ever built, 6a must drop the app's writable view of the code and clear the instruction cache [06ar].

The host functions themselves would still need a layer for threads, waits and faults [06a, 06ar]. This is a clean boundary, not a free switch.

### 1.4 Graphics

```
engine thread, holding the turn            encoder thread, no turn         Metal
Direct3D 11 call -> small command record -> state, buffers, passes    ->  prebuilt pipelines only
```

- **Layer:** Rust, `objc2-metal` and `objc2-quartz-core` 0.3.2, Metal 4 calls [05]. Direct3D objects live in game memory with method tables of host-function addresses. An unfinished method stops loudly with its name.
- **Buffers:** `Map` returns ordinary game memory and `Unmap` copies it into a per-frame ring. That copy is the first thing to measure in P4.3.
- **Shader tools, offline only:** DXMT v0.80 `589adb7` airconv on LLVM 15.0.7, then Apple's `metal-validate` and disassembler, then a Metal 4 archive. `metal-tt` builds a second one as a cross-check (`tools/step0-shaders/check.sh`).
- **Never an unspecialized pipeline:** it aborts without the compiler [05]. Every format and blend combination is built in full.
- **Archives:** SHA-256 checked before every open. A file cut short opens fine and crashes later [05r2], so a successful open proves nothing.
- **Missing pipeline:** Metal refuses it in under 0.1 ms without compiling [05]. We print its full key and end with exit code 71. No substitute is drawn.

**Preparing, before the menu.** The app starts itself in a separate *prepare* process that owns the only code able to build pipelines, and that process ends before play begins.
- An archive is valid only if its key matches: macOS build (`sysctl kern.osversion`, today 26C91), GPU (`MTLDevice.architecture.name`), pipeline-list hash and app version. We know no public call for the graphics driver's version; the driver comes with macOS, so the build number stands for it. Any difference rebuilds everything, with a plain message and a progress bar. Old archives are never opened "to see".
- New archives are written beside the old one, checked, then swapped in, so a power cut leaves a good file.
- **Warm-up on every launch, not only the first.** Apple's driver compiles small programs of its own for a new kind of clear, copy, resolve or pass: 143 when 80 of them ran in one app, 0 on the second launch [02b]. Nobody has checked whether macOS ever throws them away [02b]. Repeating the warm-up costs little and removes the question.
- The layer builds clears, copies, resolves and passes only from a fixed list of shapes, and the warm-up runs that same list. **`hn-metal` checks the list before it calls Metal.** A shape outside it is named and ends with exit code 71; Metal never sees it, because with no compiler it might abort.

**Pipeline list from the game's own data.** Measured on Job 3's 386 draw pipelines: 372 different vertex and pixel shader pairs; each of the 54 vertex shaders has exactly one input layout; 16 blend states; 10 target sets; only 12 pairs occur in more than one pipeline. The four-letter tag names are readable in the `.map` files, stored backwards. `guardian.map` has shaders (`pixl`, `vtsh`, `glvs`, `glps`, `rasg`), materials (`rmsh`, `rmtr`, `rmw `, `rmhg`, `rmfl`, `rmd `, `rmct`, `rmcs`, with `rmt2` and `rmdf`) and effects that draw (`prt3`, `beam`, `cntl`, `ltvl`, `decs`, `chdt`). The list must account for every one of them, the 5 compute pipelines and the 4 text shaders below; a kind with no rule fails the build. *Design:* tags give the shader pairs per material and pass; the engine's own tables give blend, targets and formats per pass; the two are joined. **Recordings only test the list. Adding a missed pipeline by hand is forbidden: fix the rule that missed it.**

**Text shaders.** Halo 3 compiles 4 fixed texts, once per start [02a]. Their compiled form is taken from the original and stored under a hash of text, entry point, profile and flags. Any other text stops loudly. `D3DReflect` and `D3DGetInputSignatureBlob` become small Rust readers of the shader file.

**24-bit depth stored as a float.** Step 0's fix is exact for every captured draw. The four open edges [02br]:

| Edge | Design |
| --- | --- |
| Finite clamp of 1.0 or more, and any clamp | With fixed part *b*, slope part *s*, clamp *c* > 0: `min(b+s, c) = b + min(s, c-b)`. So Metal gets `c-b` as the clamp for the slope part. If the slope factor is not negative and *c* ≤ *b*, the answer is the constant *c*. Mirror it for *c* < 0. Combinations this cannot express stop loudly, before Metal is called |
| `depth_clip` off | Shifting the viewport also shifts Metal's clamp. Use the pipeline's second, prebuilt variant, which writes `clamp(z + b, min, max)` itself. **A pixel shader that writes depth switches off Metal's own slope bias and early depth test**, so it also works out the slope part, `max(\|dz/dx\|, \|dz/dy\|) × factor`. When the game binds no pixel shader, as shadow passes do, the variant adds a small one that only writes depth |
| Below 0 or above 1 | Same variant, since real 24-bit depth stops there. Only biased 24-bit pipelines need one; Job 3 saw two such draws |
| `2^24` or `2^24 - 1` | Direct3D's step is the smallest value above zero, `1/(2^24-1)`. The difference is far below one step at the captured bias, so the two known draws must stay within 2 steps |

### 1.5 Screen and pacing

- Native full-screen Space, `nextDrawable` with minimum duration, 3 drawables. Fallback: composited `nextDrawable`. Borderless direct came about 10 ms sooner but missed more [04]; look again only if P5.2 shows button delay is a problem.
- 60 game steps a second, and the engine's own smoothing for the frames between. **Step 0 never proved that Halo 3 draws 120 different pictures.** R1.5 tests it on today's app before anyone builds on it.
- Encoding and presenting run outside the turn, so waiting for the screen never blocks the game.

### 1.6 What we borrow

| Source | Decision |
| --- | --- |
| decanter converter and `include/*.h` | **Fork**, MIT notice kept. The C helpers end up inside the app |
| decanter `host/*.c`, `d3d11.m` | **Do not link; rewrite in Rust.** Read as reference. It builds shaders while playing and links SPIRV-Cross and LGPL vkd3d-shader (`host/Makefile:5`) |
| decanter `tests/` | **Not relied on.** `s32` tests only hardware faults, which we never provoke. `x32` uses another compiler's exceptions. `tests/d3d11` needs a Windows PC over SSH and tests things Halo 3 does not use. One exception: `e32.cpp`, Microsoft-style C++ exceptions with its answers recorded on real Windows. It builds here and converts with 0 gaps (`S/logs/windows-test-build.log`) |
| Installation 08 | **Copy nothing.** Its licence names no owner (`LICENSE`: "YOUR NAME OR GITHUB USERNAME"). Read it for facts |
| Halo Couch's match host (the player's own Rust) | **Port** the MCC interface: `referee/host/src/engine.rs`, `callbacks.rs`, `session.rs` show version 70 working |
| Step 0 Rust (`tools/step0-shaders`, `step0-screen`) | **Move into crates** with its tests |
| DXMT v0.80, LLVM 15, FLIP, Capstone, pefile | Build or test tools only |
| Unicorn (GPL), Wine headers, FFmpeg, vkd3d (LGPL) | **Never in the app** |
| Companion files | Convert `bink2w64` and the Waves files `L360`, `Q10`, `WaveShell-Xbox`, `WavesLibDLL`. Replace `xaudio2_9redist`, `d3dcompiler_47`, `MSVCP140` and `VCRUNTIME140` with Rust |

### 1.7 Which answer counts for numbers

Three sources, each with its own job. Before this repair the plan asked for the same bits from two that disagree.

| What | Who decides | Compared where |
| --- | --- | --- |
| Ordinary Intel instructions (add, multiply, divide, square root, compare, convert) | Intel's manual, with Unicorn as its stand-in. Our code runs with `FPCR.AH=1` | L1, L2: 0 differences |
| `rcpps` and `rsqrtps`: 22 uses (`S/logs/reciprocals.log`) | **Today's app**, as recorded, *if* every answer is inside the error Intel allows, 1.5 × 2^-12. If not, the referee rules | A recorded table, not Unicorn |
| The 22 maths functions from Windows' C runtime | **Today's app**, because L4 compares with it and no Microsoft copy is in this project | P1.5, by sample |

- **Where today's app is off.** It leaves out Intel's NaN rules (`HALO/work/arm/source/internals.md:195`) and differed on 60 of 520 inputs [01]. We do not copy that. If such a difference ever reaches L4 it fails until the referee has ruled on it, in writing, from Intel's manual.
- **`_set_FMA3_enable`** is the 23rd import. It only chooses between Microsoft's own code paths. Today's version does nothing and returns 0; ours does the same, and `cpuid` gives today's recorded answers, so the engine takes the same way.
- **Source of our versions:** musl 1.2.3 itself (MIT), ported to Rust, with fused steps where today's app has them. Wine's edited copy (LGPL) is only read for its version number. The Rust `libm` crate is not assumed to match.

---

## 2. Repository and ownership

```
Cargo.toml              workspace; does not include referee/
crates/
  hn-abi/       shared types, host-function table and macro, hook table,
                exit codes, traits                                           Integrator
  hn-turn/      turns, waits, fibers                                         Windows/threading
  hn-image/     loads images, relocation, thread blocks, call table          Windows/threading
  hn-win32/     kernel32, C runtime, user32 and the rest                     Windows/threading
  hn-eh/        exceptions                                                   Binary translation
  hn-math/      C-runtime maths, reciprocal tables                           Binary translation
  hn-shaders/   formats, pipeline keys, checksums, shader-file readers       Metal
  hn-metal/     encoder, archive loader, warm-up list                        Metal
  hn-d3d11/     Direct3D 11 and DXGI objects                                 Metal
  hn-present/   window, pacing, frame log                                    Frame timing
  hn-audio/     XAudio2 on Core Audio                                        Sound/controller
  hn-input/     controllers, rumble                                          Sound/controller
  hn-mcc/       MCC interface shared by all seven engines                    Halo engine
  hn-h3/        Halo 3 only: file hashes, offsets, options, Rust hot paths   Halo engine
  hn-app/       the program: menu, prepare, play                             Integrator
convert/        converter (Python), its C headers, tests/win test programs   Binary translation
offline/
  hn-build/     shader and archive builder (the only crate linking airconv)  Metal
  hn-pipelines/ pipeline list from map files                                 Halo engine
checks/PX.Y.zsh one check per piece, written by that piece's owner
referee/        comparison, recordings, limits, gates, hooks/ (own library)  Referee only
generated/, build/, refs/   never in git
```

**Rules**
- One owner per folder. A change in someone else's folder is a request to that owner. `hn-abi`, the root `Cargo.toml`, `Cargo.lock` and `NOTICES.md` belong to the integrator.
- At most 5 builders at once, each in its own worktree and branch, each with its own `CARGO_TARGET_DIR`. One integrator merges one branch at a time and runs every merged piece's check after each merge.
- **Builders never edit `referee/`.** Today's checksum, recomputed for this plan, is `588b33fcfbef19b71b953eb6e3a5a4228de081f65d83f4f0439fad8c78057606` (27 files). This plan needs new referee parts, so the checksum will change. Each change is its own commit by the referee seat, is audited, and is pinned on the job page before the next gate. Limits may be added or tightened. Loosening one needs the player.
- For every gate the referee builds the app itself from the named commit.
- **Nothing here may crash on purpose.** Every process we write turns panics and faults into a message and an exit code (`tools/step0-tso-6b/bench2.c:131` does this for one signal only, SIGBUS; ours covers SIGSEGV, SIGBUS, SIGILL, SIGTRAP and SIGABRT). That is a net, not permission: no check provokes a fault, a panic across C, an abort or a damaged archive. Sanitizer runs set `ASAN_OPTIONS=abort_on_error=0:exitcode=66`, `UBSAN_OPTIONS=abort_on_error=0:halt_on_error=1:exitcode=66` (with `halt_on_error=0` it would report a fault and still exit 0) and `TSAN_OPTIONS=halt_on_error=0:abort_on_error=0:exitcode=66`. A caught fault still counts as a crash in the Stable check. Each gate fails if a new report from our programs appears in `~/Library/Logs/DiagnosticReports`.
- **Exit codes:** 66 sanitizer finding, 70 unknown function, call target or throw, 71 missing pipeline or unlisted pass shape, 72 Rust panic, 73 `std::terminate`, 74 abort caught by the net, 75 any other caught fault.
- **Tools, all tried on this Mac on 24 December:**
  - `cargo` 1.100.1 is in `~/.cargo/bin`, not on the normal path. Only the arm64 Mac target is installed. That is enough: no Rust is built for Windows here except the referee's host, through its own script.
  - ThreadSanitizer for Rust works on this stable compiler: `RUSTC_BOOTSTRAP=1 rustc -Zsanitizer=thread -Cunsafe-allow-abi-mismatch=sanitizer`. It caught a planted race, exit 66 (`S/logs/rust-tsan.log`). The standard library itself is not instrumented, so `hn-turn` uses plain atomics and system locks. C uses `clang -fsanitize=thread`.
  - Windows test programs: Apple's `clang --target=x86_64-pc-windows-msvc` compiles, and `lld-link` and `llvm-dlltool` from `HALO/work/toolchain/bin` (clang 23.1.8) link, as Step 0 did for `bench.exe`. P1.0 clones that folder with `cp -c` to `B/toolchain`, so changes in Halo Couch cannot break our build.
  - Unicorn, capstone and pefile load from `uv`'s cache with `--offline`; FLIP is in `B/step0-shaders-2b/tools`.
- Do not run `step0-screen provoke`: it crashes by design [04], and refuses unless `HN_ALLOW_PROVOKE=1` is set.

---

## 3. The referee's ladder

| Level | Compares | Pass |
| --- | --- | --- |
| **L1** instruction | Converted snippets, `FPCR.AH=1`, against Unicorn and FEX's published answers. `rcpps` and `rsqrtps` against the recorded table instead (1.7) | 0 differences. Where Unicorn is wrong about two NaNs [01r], Intel's manual decides, in writing |
| **L2** function | Converted functions against Unicorn, on random inputs and on states captured from play. In functions that use a reciprocal, Unicorn is given the table's answer | 0 differences |
| **L3** draw | The app's own layer replaying Job 3's 763 complete draws | At least 761 identical; the other two within 2 depth steps; worst FLIP ≤ 2.2e-7 |
| **L4** simulation | Native against original on the same input: seed, film, every required block, every tick | Seed and film 100%, all 129 required blocks. See below |
| **L5** frame | Finished frames, native against original | Limit set by the referee beforehand from original-against-original runs |

**The two blocks that do not repeat (`0x20` from tick 1080, `0x388` from tick 1081) and the effects drift from tick 214 [03].** The strict gate stays as it is and stays red until this is explained. R1.6 does, in order, during M1:
1. Dump both blocks at ticks 1078 to 1083 in several original pairs, and find the code that writes each differing word.
2. **`0x20` looks unset.** Fill fresh memory with two different patterns in two runs. If the words follow the pattern, they are leftovers, not game state.
3. **Effects drift is probably caused by background loading.** Finish all loading before tick 1 and see whether the split goes away, and the `0x388` handle and float with it.
4. If a cause is found, fix it in the reference's start values, as was done for the clock. Expected result: 129 of 129.
5. If not, the block stays required. The referee writes a finding that names the exact field and its writer, and shows whether any required block reads it. An unexplained float is never waved through: L4 then stays "not passed", and the player is told.

**Hooks for the referee (R1.2).** In the original, the referee changes Intel code and one import slot in memory (`referee/host/src/reference.rs:232` to `:248`). A converted program has no such code and may not change any, so its hooks are fixed at build time.
- **The list.** `referee/hooks/halo3.toml` names each place by its address in `halo3.dll`, the bytes expected there, and a kind. Today's nine:

| Kind | Places |
| --- | --- |
| Replace one call | elapsed time `b2750`→`b0edc`, game tick `ef0a9`→`ef120`, loading fade `12f247`→`b31fc` |
| Replace a function | new seed `1095f0`, milliseconds `9d22c` |
| Replace an import | `_time64` `6fab80` |
| Call or read only | take over drawing `b1778`, `srand` `6fab98`, `rand` `6faba0` |

- **The converter** reads the list. At those places only, it emits `hn_hook_N(ctx, original)`, an `extern "C-unwind"` function declared in `hn-abi`. `ctx` holds the game's registers and `original` is the converted function that would have run. The bytes are checked, so a wrong address fails the build. The replacement for the shellcode that finds the game's thread data is a plain function, `hn_thread_block(index)`.
- **Two libraries define those functions.** `hn-hooks-default` just calls `original`. The referee's own `referee/hooks` library does the recording. Which one is linked is the only difference: no switch, no code changed while running, and nothing of the referee's in the app the player gets.
- **Proof that both programs are the same.** The two libraries are linked as finished machine code, outside ThinLTO. `referee/same-code.py` compares every converted function in the two programs, ignoring only addresses. One difference fails the gate.

**Comparing addresses (R1.2).** The original and our app put things at different addresses. After every game tick, while holding the turn, both recorders do the same:
1. **Know what is alive.** Both keep a list of the engine's live allocations: start, size, and the place in `halo3.dll` that asked for it. The original's come from its import slots for `malloc`, `calloc`, `realloc`, `_aligned_malloc`, `HeapAlloc`, `VirtualAlloc`, `GlobalAlloc` and their `free`s, redirected the way `_time64` is today; ours from our allocator.
2. **Classify each 8-byte value** at every 4-byte step of each required block: *image* (inside a loaded engine file), *state* (inside the state memory), *heap* (inside a live allocation), or *plain*. Nothing is guessed from how a number looks.
3. **Write it down as what it points at.** Image: file and offset. State: offset. Heap: `(asking place, size, number, offset inside)`, where the number counts objects in the order they are first met, going through the blocks by slot and offset. The recorder does not follow pointers, so loops cannot trap it. For each heap object it also writes a hash of the first 4 KB with the same rules, one level deep.
4. **Compare.** Both plain: every bit equal. Both addresses: the descriptions equal. **One an address and the other plain: a difference, and it fails.** So a pointer to freed or unknown memory fails, and so does a chance look-alike. The referee looks at each by hand; there is no automatic excuse.
5. **Addresses of host objects and thread stacks** (graphics, handles) count as plain unless listed by block and offset in `referee/host-pointers.toml`. The list is made from original runs only, frozen before the first native recording, and compared by order of first meeting. Its length is reported.

The rule is right only if all of this holds, and all of it can be tested:
- Two original runs give the same verdicts as today's rule: 127 of 129 blocks.
- 1,000 of 1,000 caught for each planted change in copies of recordings: one bit in a plain word; a pointer moved to another object of the same size and origin; moved by 8 bytes; pointed at freed memory; two pointers swapped. The objects chosen for a plant differ in content or are also pointed at from elsewhere; otherwise the change would mean nothing.
- 0 false alarms when the same recording is rewritten 1,000 times with every object moved to a new random address. Later, in P3.1, two native runs with different heap layouts must agree 100%.

**The no-compile check.** A never-used app drawing with the compiler blocked may abort [02b], so that is never run. The order is:
1. Brand-new bundle ID, `no-compile.sb` (compiler and Metal's caches both blocked): load every pipeline, draw nothing. All load, 0 compiles.
2. Second brand-new ID, nothing blocked: prepare, warm up, quit.
3. Same ID again, nothing blocked: first visit to every map. Metal's own log must show 0 "Metal Compiling Shader" lines and the app 0 misses. **If not, stop: step 4 is NOT CHECKED.**
4. Same ID, with the compiler, network and Rosetta blocked and the app's own Metal cache readable: play.

Step 1 matters because that cache could hide a pipeline missing from our archive.

---

## 4. Step 2: Halo 3

**Common to every piece.** Done means: merged code, `checks/PX.Y.zsh` exits 0, a one-page report, and 0 new crash reports. "Needs" lists what must be merged first; everything else in a milestone runs in parallel. Each milestone has **audit points**: one fresh Neon High audit covering the listed pieces, then one recheck of fixes only.

### M1. Offline build and core runtime

```
P1.0 ─┬─ P1.1 ─┬─ P1.2 ─┐
      ├─ P1.3 ─┤        ├─ P1.8 ─ G1
      │        └─ P1.4 ─┤
      ├─ P1.5 ──────────┤
      ├─ P1.6 ──────────┘
      └─ P1.7                (P1.6 + P1.7 ─ P2.7, in M2)
```

*No arrow runs back. P1.0 alone; then P1.1, P1.3, P1.6, P1.7 and the start of P1.4; P1.2 and P1.5 as seats free up. Referee pieces run alongside.*

**Test programs.** P1.2 and P1.4 use small Windows DLLs from our own source in `convert/tests/win/`, built as described in section 2, then converted like the engine. They import only a `report` function from the test runner and what is under test. Every one ends by returning. None touches memory it does not own.

| Piece, owner | Owns | Needs | Deliverable that runs | Pass |
| --- | --- | --- | --- | --- |
| **P1.0** Skeleton. Integrator | `hn-abi`, `hn-app`, root files | none | Empty app, crate traits, the `C-unwind` macro, default hooks, loud-stop function, licence list, `B/toolchain` | `cargo build`, `test` and `clippy -- -D warnings` exit 0. Calling an unfinished function prints its name, exit 70. `cargo tree` and `otool -L` show no GPL or LGPL and only macOS libraries |
| **P1.1** Converter. Binary translation | `convert/` except `eh.py` | P1.0; R1.3 for L1 | All of `halo3.dll` and its 5 companions as arm64 code | *slot* `checks/P1.1.zsh`: all 18,065 `.pdata` functions compile, 0 unconverted, two runs byte-identical. All of 01r2's 107 escape cases caught and its 5 harmless ones allowed, plus the gaps in 1.2. The 18 jumps in Halo 3's companions traced or stopping loudly. L1 on 100% of instruction forms used. Hooks land on all nine places. Step 0's 14 functions at the new base address and with `-fexceptions` ≥ 0.98× their Step 0 speed, *alone*. Reports build time and size |
| **P1.2** Exceptions. Binary translation | `hn-eh`, `convert/eh.py` | P1.1, P1.3 | Converted throw and catch | See below |
| **P1.3** Turns and fibers. Windows/threading | `hn-turn` | P1.0 | Rust version of `solo.c` | See below |
| **P1.4** Loader and Windows. Windows/threading | `hn-image`, `hn-win32` | P1.0; P1.1 and P1.3 to finish | Images load and Windows calls answer | All 403 imports are real or stop by name. No memory is ever both writable and executable (`vmmap`). `convert/tests/win/winapi.c`: at least one normal and one refused case for each kernel32 and C-runtime call Halo 3 imports that we make real (files, events, locks, heap, thread data, fibers, time, text, `printf`, `qsort`). Expected answers are written down first from Microsoft's documentation, with the page. The same program then runs once in the private copy of today's app, and any disagreement is settled in writing. 0 left open, exit 0 |
| **P1.5** Numbers. Binary translation | `hn-math` | P1.0; R1.3's recorded inputs to finish | 22 maths functions, `_set_FMA3_enable`, the reciprocal table | See below |
| **P1.6** Shaders and prepare. Metal | `hn-shaders`, `hn-metal`, `offline/hn-build` | P1.0 | A shader and pipeline builder that takes a **full pipeline description**, the 4 texts, prepare and warm-up | The finished shader depends on its pipeline: 8-bit targets, two-colour blending, sample mask, input layout, widened 24-bit depth (`tools/step0-shaders/src/d3d11.rs`). So the check is Job 3's 391 pipelines, which come with all of that: 391 of 391 build, Apple's two tools accept every file, and 391 of 391 load under `no-compile.sb` with 3 planted misses named. All 15,008 shaders are also converted once with default settings, as a check of the converter only. Our `D3DReflect` and signature readers agree with Microsoft's on all 15,008. Editing the saved macOS build number triggers one full rebuild. A one-byte change in a **copy** is refused by checksum, unopened. A pass shape not on the list ends with exit 71 and no Metal call. Warm-up launch 2: 0 compiles |
| **P1.7** Pipeline list, first version. Halo engine | `offline/hn-pipelines` | P1.0 | For all 38 `.map` files (27 multiplayer, 9 missions, 2 cinematics): every pipeline with its complete state, in P1.6's description format | Contains 391 of 391 known pipelines with no hand-added entry, each with the same state as captured. Every drawing tag kind in 1.4 has a rule. Reports the total count against K5's ceiling |
| **P1.8** First engine start. Integrator | `hn-app`, the `g1` program | P1.1 to P1.6; R1.2 and R1.3 for G1 | One program with all M1 parts linked together | G1 |
| **R1.1** Screen soak. Referee | `referee/` | none | Final screen baseline | Quiet Mac, *alone*, 3 × 10 min for each mode: `step0-screen run --window space --opaque yes --pace minimum --drawables 3 --seconds 600 --out FILE`, then the same with `--opaque no --pace next`. `analyze` exits 0 |
| **R1.2** Hooks, recorder and address rule. Referee | `referee/` | P1.0 for the hook table | Section 3's hook list and library, both recorders, the rule | All of section 3's tests for the rule. The same-code check finds a planted one-instruction change |
| **R1.3** L1, L2 and recorded inputs. Referee | `referee/` | none | Instruction and function comparison; inputs and answers from today's app | Catches 100% of planted converter bugs. decanter's own harness caught only 39 of 80 (`docs/research/intel-to-mac-code.md`), so inputs also come from captured play. For P1.5: up to 1 million different inputs per maths function from Guardian and The Storm, and today's app's answers for P1.5's whole sample |
| **R1.4** Hidden recordings. Referee | `B/referee-hidden`, unread by builders | none | Pipelines and inputs from 12 maps or more, campaign included | Recorded before P1.7 reports. Only the set's SHA-256 is published |
| **R1.5** 120 different pictures? Referee | `referee/` | none | A yes or no, from today's app | 60 s of steady turning at 120: ≥ 99% of neighbouring frames differ, and in-between frames show in-between camera positions |
| **R1.6** The two blocks. Referee | `referee/` | none | Section 3's investigation. In M1, because an unexplained float could end in a stop | A named cause for each differing word, or a written "unexplained", told to the player before M2 starts |
| **R1.7** One core, single frames. Referee | `referee/` | none | Processor time of every single frame in today's app: Guardian with four players and The Storm with two, 5 minutes each, sound mixing **not** muted (sent to the silent output). Also an open set of both scenes' pipelines | *alone*. All game threads added up per frame, sampled 1,000 times a second. Reports median, 95%, 99%, 99.9% and longest, the sound mixer separately, for 720p and 4K. No pass mark; it sets the start of P4.2, see K1 |

**P1.2, exceptions.** All must hold, all with exit 0 and no crash report:
- **Build checks.** Every converted C file has unwind data and was built with `-fexceptions`. Every assembly trampoline has `.cfi_*`. No plain `extern "C"` Rust function calls back into the game.
- **The mixed-frames throw.** A converted program throws 100,000 times through: converted plain C, a turn trampoline, the Rust dispatcher, a host function that calls back, and four handler functions. Three only run destructors, the fourth catches. Every destructor runs once, in order; the record list ends empty; a throw inside a fiber stays inside it. Built with and without ThinLTO.
- **The language.** Our `throws.cpp`: catch by value, by reference, by base class, by pointer, catch-all, rethrow, a throw while constructing, a throw from catch code, loops. Its answers come from the *same file* compiled natively by Apple's clang. `RaiseException` with `__except` and `__finally`: answers from Microsoft's documentation. Then `e32.cpp` against its log from real Windows.
- **What must not work.** A throw nobody catches, and a test walk that meets a frame marked as the end of the stack: both end with exit 70 and the right name, before anything native is thrown.
- **Speed**, *alone*: 24 of the 814 that finish under Unicorn without an import, chosen by the referee's seed, nothing thrown: average ≥ 1.0× today's app and none below 0.8×.

**P1.3, turns.** Timed parts *alone*:
- Step 0's own tests: 0 order breaks in 1.28 million looks each way; 2, 3 and 4 busy threads ≥ 90% on average; 1,800 of 1,800 waits end; one thread ≥ 1.30×.
- **Six waiting threads.** One busy thread beside 1, 3 and 6 threads in wait loops, median of 9 runs. Step 0 kept 98, 88 and 79% [06br2]. Pass: ≥ 95, 90 and 85%. The loss that is left is added to every single-core figure from then on.
- **ThreadSanitizer**, on the Rust code: 6,000 short-lived threads entering, yielding and leaving, with a forced pause after the exchange. 0 findings, no count lost, exit 0. **AddressSanitizer** the same, plus 200 forced cases in which the next thread ends during the pause. Each sanitizer must also prove it can see: AddressSanitizer finds a copy that reads the record after the hand-over, ThreadSanitizer finds a copy that touches the shared count without the turn, both exit 66.
- **Priorities.** Every thread that ever held the turn reports the same macOS class. With 18 busy threads of other programs' priority on the Mac for 60 s, a thread the game marked "idle" holds turns: 99.9% end within 200 µs of being asked, none takes longer than 2 ms, and no waiting thread starves.
- `_Unwind_Backtrace` started inside a turn trampoline reaches the thread's first function.

**P1.5, numbers.** `FPCR.AH=1` is on throughout, as in the app:
- **The sample, per maths function:** 2^24 seeded inputs in the range Halo 3 uses (from R1.3), 2^20 spread over all bit patterns, a fixed list of special values (both zeros, infinities, NaNs, smallest and largest numbers, neighbours of multiples of π/2 and of powers of two), and R1.3's recorded inputs. About 400 million calls in all. Today's app's answers are stored as one hash per 4,096 inputs; a block that differs is run again and listed.
- **Pass:** every answer that is a number has the same bits as today's app. NaN for NaN counts as equal in this check only.
- **Reciprocals:** the full table is recorded in today's app: all 2^23 fractions, at four exponents and both signs, plus special values. Every answer is inside Intel's limit, and ours match the table bit for bit.
- Real Windows may differ from today's app here. That is *not checked*: we have no copy.

**Gate G1, using only M1's pieces.** `hn-app`'s `g1` program, built by the referee, run 10 times, exit 0 each time:
1. Loads `halo3.dll` and its 5 companions at their fixed addresses, applies every relocation, and binds all 403 imports.
2. Runs `halo3.dll`'s own start-up code (`halo3+60bc10`) and so its C++ constructors: real engine code, no graphics, no MCC. It returns success with 0 loud stops. Afterwards the engine's `.data` matches the original's at the same point under R1.2's rule. Addresses of Windows functions are compared by the function's name. Only words that already differ between two original starts are left out, and they are listed.
3. Runs 200 engine functions chosen by the referee through the real call table, on 1 thread and on 4 threads taking turns: L2, 0 differences.
4. Runs P1.2's mixed-frames throw through the real `hn-image` dispatcher.
5. Loads 391 of 391 pipelines from the archive, 0 compiles.

`lipo`, `otool -L`, `codesign` and `vmmap` as in G2.
**Audit points.** A1: P1.1, P1.2, P1.3, P1.5. A2: P1.4, P1.6, P1.7, P1.8 with G1. A3: the referee changes, before pinning.

### M2. Starts and loads a map

*P2.1 to P2.5 and P2.7 run in parallel against `hn-abi`. P2.6 merges them.*

| Piece, owner | Owns | Needs | Deliverable | Pass |
| --- | --- | --- | --- | --- |
| **P2.1** Direct3D layer. Metal | `hn-d3d11`, `hn-metal` | P1.6 | Every method Halo 3 calls | See below |
| **P2.2** Windows for play. Windows/threading | `hn-win32`, `hn-image` | P1.3, P1.4 | Files, all engine threads, fibers. Network calls report "no network" | 4-thread file and event stress, 10 min, 0 hangs, 0 ThreadSanitizer findings in our Rust (the command in section 2). `nm -u` shows no `socket` or `connect` |
| **P2.3** MCC host. Halo engine | `hn-mcc`, `hn-h3` | P1.4 | Start options, players, progress, exit; `CreateDataAccess` | A fixed set of start options gives the same `0x2bf30`-byte block as the original host. The file-list code is ready for G2's first step |
| **P2.4** Window and pacing. Frame timing | `hn-present` | P1.0 | Test picture through the real path | *alone*, 3 × 25 s at 4K 120: judged by `step0-screen analyze`, misses no higher than R1.1's range |
| **P2.5** Silent sound. Sound/controller | `hn-audio` | P1.0; P1.1 for the Waves files | XAudio2 that keeps correct time without output. It already runs the converted Waves effects on every block, inside the turn, and throws the result away | Buffer callbacks within 1 ms of the ideal over 60 s. Reports milliseconds of turn per frame for the effects |
| **P2.7** Whole archive, first build. Metal | `offline/hn-build` | P1.6, P1.7 | Every shader converted **for the pipelines that use it**, and every pipeline on P1.7's list built | Apple's two tools accept every file. All load under `no-compile.sb`, 0 compiles, 0 missing. Contains R1.7's open set for Guardian and The Storm; a miss is fixed as a rule in P1.7. Within K5's ceiling. Reports build time and size |
| **P2.6** One app. Integrator | `hn-app` | P2.1 to P2.5, P2.7, R1.2 | `Halo Native.app` | G2 |

**P2.1, checked on Halo 3's own draws.** Nothing here needs a Windows PC, geometry or tessellation shaders, multisampling or deferred contexts; Halo 3's captures have none.
- **Replay.** A Rust program takes each of Job 3's 763 complete draws (`B/step0-reference/captures`) and issues it as real `ID3D11Device` and `ID3D11DeviceContext` calls, through the same table of methods the engine will use: create the buffers, textures, views and states, map, bind, draw, copy back. Pipelines come only from P1.6's archive.
- **Three launches, as in 02b:** first with nothing blocked, second to see 0 compiles, third with the compiler blocked. If the second still compiles, the third is not started and this is NOT CHECKED.
- **Pass:** L3, judged by the existing `tools/step0-shaders/compare.py`: 763 of 763 drawn, at least 761 identical, the other two within 2 depth steps, worst FLIP ≤ 2.2e-7.
- **Rules a draw does not show.** Unit tests, expected answers worked out on the CPU from the Direct3D 11.3 specification: both `Map` modes with a buffer reused in one frame, partial updates, region copies, clears of colour, depth and stencil, default states, reference counts, `GetDesc`. Dispatch: the 5 compute pipelines on made-up inputs, against a CPU calculation.
- **Refusals.** Each unsupported method, called once in its own process, prints its name and exits 70, before any Metal call.
- Metal's checks (`MTL_DEBUG_LAYER=1 MTL_DEBUG_LAYER_ERROR_MODE=nslog`) log 0 complaints.

**Gate G2.** First, the files: our app runs Halo 3's own `CreateDataAccess` over its 716 variant files (383 `.bin` game rules, 333 `.mvar` map layouts) and matches `HALO/work/catalog/halo3.tsv` on 716 of 716 rows. Name, type, title and description are equal, and so are the 48 header bytes, except that bytes 4 to 11 of `.bin` rows are compared as a place in the engine. The original does this in under a second (`halo3.log`).
Then Guardian loads and plays the reference input for 2,000 ticks, hidden and silent, 10 starts out of 10: exit 0, 0 loud stops. Then one visible run on an unused Mac. `lipo -archs` says only `arm64`; `otool -L` lists only macOS libraries; `codesign -d --entitlements -` shows no JIT, unsigned-memory or hypervisor permission; `vmmap` shows no page that is both writable and executable; no Wine, FEX or Rosetta process runs.

**Early sink test, same day as G2.** R1.7 already gave the single-frame figures for today's app. Now ours: turn time of **every single frame**, in the same two scenes, Guardian with four players and The Storm with two, 4K, 5 minutes each, *alone*, with P2.5's sound effects running. Each scene runs twice, the second time with six extra threads in wait loops. Every result gives median, 95%, 99%, 99.9% and longest, never only an average. A scene that does not start yet, or meets a missing pipeline, is "not measured" and the test stays open; M4 may not start until both are measured.

| Result, worse of the two scenes | Then |
| --- | --- |
| 99% of frames ≤ 6.0 ms and none above 8.33 | Carry on |
| 99% above 6.0, or any frame above 8.33 | P4.2 starts as soon as P3.1's first merge is in, by the same helper, since both change `convert/`. Each frame above 8.33 is listed with what ran in it |
| 99% above 8.33, or average above 7.0 | Stop building features. Section 5, K1 |

**Audit points.** A4: P2.1, P2.7. A5: G2 and the sink test.

### M3. Plays the same

| Piece, owner | Owns | Needs | Deliverable | Pass |
| --- | --- | --- | --- | --- |
| **P3.1** First difference. Binary translation | `convert/`, `hn-eh`, `hn-math` | G2, R1.2, R1.6 | A tool that names the first tick, block and function to differ, and the fixes | L4 on Guardian: seed 2,000 of 2,000, film 1,870 of 1,870, all 129 required blocks. Two native runs with different heap layouts agree 100%. Until R1.6 makes the original agree with itself, 127 blocks can be judged and this piece stays open |
| **P3.2** Pixels. Metal | `hn-d3d11`, `hn-metal`, `hn-shaders` | P2.1 | All draws through the layer; the depth cases | L3 on all 763. 40 made-up cases for the four depth edges match a CPU calculation from the D3D11.3 specification within one 24-bit step, a slope case and a case without a pixel shader included. Early depth-test cost of the variant measured |
| **P3.3** Complete pipeline list. Halo engine | `offline/hn-pipelines`, `hn-h3` | P1.7 | Final list with every rule explained | The list is frozen by hash, **then** the referee opens R1.4: 100% contained. One miss fails; after a fix, 4 new hidden maps are recorded |
| **P3.4** Every map. Windows/threading | `hn-win32`, `hn-image`, `hn-turn` | G2 | Unknown calls found and closed | All 27 multiplayer maps and 9 missions: load, 5 minutes of scripted play, exit. The 2 cinematics (`005_intro`, `130_epilogue`), which today's menu leaves out, load and run. 0 loud stops, 0 hangs |
| **R3.2** Wider reference. Referee | `referee/` | R1.2 | Recorded runs on 6 maps or more: 1, 2 and 4 players, 3 campaign missions | Each original pair agrees on seed and film; L5's limit is written down |

**Gate G3.** L1 to L5 pass on R3.2's recordings, and the four-step no-compile check passes over all 38 maps. Any difference from the original fails unless the referee shows from Intel's manual or Unicorn that today's app is wrong.
**Audit points.** A6: P3.1 with R1.6. A7: P3.2, P3.3, P3.4 with G3.

### M4. Smooth at 3840 × 2160, 120 Hz

*The referee writes the margin into `limits.json` from R1.1 before any P4 result is read.*

| Piece, owner | Owns | Needs | Deliverable | Pass |
| --- | --- | --- | --- | --- |
| **P4.1** Pacing. Frame timing | `hn-present` | G2 | Per-refresh log: picture number, game step, turn, encode and GPU time | 10 min in the primary and fallback modes: 60.00 ± 0.01 steps a second, every refresh of a moving scene a new picture, no two misses in a row |
| **P4.2** Processor time. Binary translation | `convert/`, `hn-eh`, and `hn-image` for this milestone | G2, P3.1 | ThinLTO and PGO build, faster pointer calls | In the busiest recorded scene, with P2.5's sound effects running: 99% of frames ≤ 6.0 ms of turn time, 99.9% ≤ 8.33. L1, L2 and L4 pass again |
| **P4.3** Thinner layer. Metal | `hn-d3d11`, `hn-metal` | P3.2 | The three largest costs in a Metal System Trace removed | Layer time inside the turn ≤ 1.0 ms and GPU ≤ 7.0 ms, 99% of frames. L3 passes again |
| **P4.4** Loading. Windows/threading | `hn-turn`, `hn-win32` | P3.4 | File reads and unpacking outside the turn | Median load of 5 maps no slower than today's app, same day, *alone* |

**Gate G4.** Three 10-minute runs on each of three maps or more, one and four players, first and repeat visits, 4K, *alone*. Misses within the margin, never two in a row. Turn time: 99% of frames ≤ 6.0 ms, 99.9% ≤ 8.33. **This is provisional, because real sound is not in yet; G5 repeats all of it.** Then today's app in the same scenes on the same day: our longest gap and misses no worse, our average no lower.
If four players cannot hold 120, nothing is lowered quietly: the player sees the numbers and chooses.
**Audit point.** A8: all of M4, including the raw logs.

### M5. Sound, controllers, players, saves, Forge, films

| Piece, owner | Owns | Needs | Deliverable | Pass |
| --- | --- | --- | --- | --- |
| **P5.1** Sound. Sound/controller | `hn-audio` | P2.5 | XAudio2 on Core Audio with the converted Waves files. Mixing holds the turn; the Mac's sound callback only copies from a ring | 10 min, four players: 0 gaps. Recorded output matches the original within a limit the referee sets from two original runs. Added delay measured and reported. Turn time used by mixing reported per frame: 99% and longest |
| **P5.2** Controllers. Sound/controller | `hn-input` | G2 | 1 to 4 controllers, rumble, reconnecting | Virtual input: median button-to-game time no worse than today's 4 to 6 ms. Button to picture measured between the same two points in both apps |
| **P5.3** Players and modes. Halo engine | `hn-mcc`, `hn-h3` | G3 | Every start option | The coverage run below |
| **P5.4** Saves, Forge, films. Halo engine | `hn-mcc`, `hn-h3` | P5.3 | Own save folder. The player's saves are never opened for writing | Save, quit, reload, compare: 20 of 20 saves and 20 of 20 Forge maps. Our films play back to the same state and load in the original. File dates in the player's `runtime` unchanged |
| **P5.5** Start screen. Integrator | `hn-app` | P5.3 | Simple picker, prepare message, clear stop message | Prepare, menu, match, menu, another map, 20 times without restarting |

P5.3 comes before P5.4: same owner, same files. The rest are parallel.

**The coverage run (P5.3 and G7).** `halo3.tsv` lists files, not matches: 383 rule files and 333 map layouts, which mean nothing alone. What the player can choose is in Halo Couch's menu data, `HALO/work/build/Content.json`: after 54 identical copies and 5 test files are dropped, 328 rule sets, 329 edited layouts, 27 maps and 9 missions. A choice counts once it has started and played; all 96,814 allowed rule-and-place pairs would be far too many.

| Part | What runs | Pass |
| --- | --- | --- |
| Files | All 716 through `CreateDataAccess`, as in G2 | 716 of 716 |
| Rules, layouts, maps | **362 matches**, the fewest that use every rule set, layout and original map at least once (`S/cover2.py`). Each loads and plays 10 s of scripted input | 362 of 362 reach play and exit 0, in the mode and on the map that was asked for |
| Modes | One match of 60 s for each of the 15 multiplayer modes | Score, timer and round end work |
| Missions | 9 missions × 1, 2, 3 and 4 players, 30 s each | 36 of 36 |

Loading to the first tick took today's app 7 to 9 s, so this is about 2.5 hours by arithmetic. It runs unattended, notes what is done, stops if the player uses the Mac and goes on later from the same place.

**Gate G5, one build with everything in it.** With P5.1's live sound on, not muted:
1. All pieces above, and G3 again.
2. **All of G4 again**: three 10-minute runs on each of three maps or more, one and four players, first and repeat visits, 4K, *alone*, against today's app on the same day. Not one map.
3. **The turn again**, for every single frame of those runs plus The Storm: 99% ≤ 6.0 ms, 99.9% ≤ 8.33, mixing included. Repeated with six extra threads waiting.
4. If 2 or 3 fails, P4.2 opens again before M6. If sound is the cause, K11.

**Audit points.** A9: P5.1, P5.2. A10: P5.3, P5.4, P5.5.

### M6. Hand-written Rust for the slowest parts

| Piece, owner | Owns | Needs | Deliverable | Pass |
| --- | --- | --- | --- | --- |
| **P6.1** Hot list. Binary translation | `convert/`, report | G5 | The converted functions using the most turn time over 6 recordings | Covers ≥ 50% of converted time, or shows that no function is worth replacing |
| **P6.2** Replacements. Halo engine and binary translation, separate files | `hn-h3/src/hot/` | P6.1 | One Rust function at a time, chosen by a build switch | Each: 1 million captured or seeded inputs identical to the converted version; ≥ 1.3× faster; L4 still passes. Slower or different: removed, noted in `docs/tried.md` |

The converted version always stays for comparison. If M4 already passes with room, a short M6 that replaces nothing is a valid result.
**Gate G6.** G3, G4 and G5's turn times pass on the new build, sound on. **Audit point.** A11: all replacements together.

### M7. Red team and finish

Four hostile AI reviewers who built none of it. They only report; owners fix.

| Reviewer | Tries to show | Method |
| --- | --- | --- |
| **Stutter** | It hitches | Fresh install, first visits, four players, busiest scenes, another program working, a simulated macOS update |
| **Hidden translator** | Something still converts during play | `vmmap`, `sample`, the Metal log, open files, child processes, the four-step no-compile check |
| **Rare crashes** | A threading fault | Shorter and longer turns, forced handovers, 6 or more waiting threads, sleep and wake, unplugged controllers |
| **False measurements** | The checks are wrong | Plants 20 faults in copies of results, recordings, lists and logs; the referee must catch 20 of 20. **No planted fault may be able to crash anything:** a changed archive is only ever shown to the checksum, never opened; no unspecialized pipeline, no blocked first launch, no broken program is started |

**Final gate G7, on the exact build the player gets:**

| `PROMPT.md` check | Proven by |
| --- | --- |
| Native | G2's list and the no-compile check on the final build |
| Same game | G3 on new recordings. The recording build and the player's build pass the same-code check |
| No new shaders | All 38 maps from a cold start, new hidden recordings, rebuild test. **A real macOS update is tested at the player's next one and marked "not checked" until then** |
| Smooth | G4 and G5's turn times in full, sound on |
| Stable | At least 24 hours in total over every map and mission, four players: 0 crashes, hangs or loud stops. The referee may raise the number beforehand |
| Whole | P5.1 and P5.4 |
| Better than today | G4's comparison and P5.2's delay |
| Complete | The coverage run: 716 files, 362 matches, 15 modes, 36 mission starts |
| The player | He plays with a real controller and says it is right |

**Audit point.** A12: one audit of the whole table.

---

## 5. Risks, stops and the player's decisions

| # | Risk | Earliest test | If it happens |
| --- | --- | --- | --- |
| K1 | The busiest scenes need more than one core. The 7.0 ms is an average over a quarter second, without real sound | **R1.7 in M1**, on today's app; then the sink test at G2, G4, and G5 with sound | If R1.7 shows 99% of frames above 8.33 ms in today's app, P4.2 starts right after P1.1 instead of in M4. Then, in order: P4.2, moving host work out of the turn, early Rust for the hottest functions. If 99% still exceeds 8.33 ms, show the player the numbers and ask about 6a |
| K2 | Halo 3 does not really draw 120 different pictures | R1.5, on today's app | Stop and tell the player: the goal rules out invented frames, so this changes what is possible |
| K3 | Unknown call targets in rarely played places | P3.4, then the 24 hours | Loud stop with address; add the rule that finds it, not the one address |
| K4 | The pipeline list misses something on an unseen map | P3.3 against hidden recordings | Fix the rule, record new hidden maps. After two failed rounds, run the engine's own material code over every material offline |
| K5 | The list is too large to build or load. Ceiling: 60,000 pipelines, 3 GB, 20 minutes to build, 5 s to load. By arithmetic from Step 0's 391 (13 MB, 6.3 s, 21 ms), 60,000 would take 2 GB, 16 minutes and 3.2 s | Count in P1.7, size and time in P2.7 | Drop pairs the engine's tables rule out. Never drop by "not seen". Still over: tell the player the numbers |
| K6 | The two blocks or the effects drift stay unexplained | R1.6, in M1 | "Same game" is not passed. The player is told; the gate is not loosened |
| K7 | Converted code differs because today's app is itself off (60 of 520 inputs [01]) | L2, then L4 | Section 1.7 says who decides. For instructions the referee rules from Intel's manual, in writing |
| K8 | The exception design fails or is slow | P1.2 | Slow: keep the state number only in functions with `try` blocks or destructors that matter at that call. Still below 0.8×: count how often those functions run in play. Unsound: every call in the 814 and their callers tests a "throwing" flag instead of a native throw. No C++ is involved then; its cost would be measured first |
| K9 | A hole in the private-stack rule gives rare wrong results | P1.1, then L4 | Turn the rule off for that function class and measure the cost |
| K10 | A macOS update breaks archives or driver programs | Simulated in P1.6 | Rebuild before the menu. If a rebuild fails, say so and do not start |
| K11 | Sound breaks up while other threads hold the turn, or mixing pushes a frame over budget | P2.5 for its cost, P5.1, G5 | Mix further ahead and report the added delay. If mixing itself is too slow, it goes first on M6's list |
| K12 | Loading gets longer | P4.4 | Unpack outside the turn. If still slower, tell the player by how much |

**Stop and tell the player** if: converted code stays slower than today's app after K1's steps; a reachable call target cannot be added to the table; a kind of shader cannot be converted or loaded ready-built; no repeatable reference exists for a check; or a check cannot be done without a crash.

**The player's decisions.** None is needed to start.
1. Only if K1 fails: does code inside Apple's Hypervisor count as native?
2. Only if four players miss 120 at 4K: which resolution or frame rate?
3. After G7: replace Halo Couch, or keep both?
4. At his next macOS update: 20 minutes to test the real rebuild.

---

## 6. Step 3, in outline

Order: ODST, Reach, Halo 4 with Halo 2 Anniversary multiplayer, Halo 2, Halo CE, then one app with Halo Couch's menus. Each repeats M2 to M7 with its own reference.

| Game | Known difference |
| --- | --- |
| ODST | Same shape as Halo 3; 4 text-shader calls [02a]. May not fit one core [06b] |
| Reach | 21,251 shaders; 5 text-shader calls [02a] |
| Halo 4, H2A | Near twins, one job. H2A may not fit one core [06b] |
| Halo 2 | 70 hull and 53 domain shaders; whether they are drawn is unknown, and Metal 4 has only mesh shaders for them [05]. Extra text-shader routes [02a]. Also `mss64`, `MOPP`, `d3dx11_43` |
| Halo CE | 5.7 million instructions, 12,496 handler functions [01], 2,226 reciprocal uses, five `D3DCompileFromFile` routes [02a], FMOD |

**What Halo 3 must get right so at least 80% carries over.** Measured at G7 as the share of our Rust lines outside `hn-h3`:
- No Halo 3 offset, map name or shader hash outside `hn-h3` and `offline/hn-pipelines`. A check in P1.0 searches for them.
- `hn-mcc` handles version 70 of the interface, which the match host already uses for all seven.
- Each engine has its own address range and call table, so seven can be linked together.
- Pipeline keys already have fields for hull and domain shaders. Halo 3 leaves them empty and anything else stops loudly.
- Text shaders are a lookup table, so another game adds rows, not code. The referee's hooks are a list per engine.
- **Before ODST starts:** measure processor time in the other six under today's app, as 6b did for Halo 3. That shows early which ones do not fit.
