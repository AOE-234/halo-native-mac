# Tried, and why it did not work

One line each, so nobody repeats it. Newest job last.

**Topic index (jump by area):**
- **Graphics & Shaders:** `Step 0, job 2b` (compile counting, depth bias), `ODST-GPU-FAULT` (timeout vs page fault, bounds), `Halo 2's lit smoke`, `Halo 2's Anniversary pipelines by rule`, `Halo CE's Anniversary pipelines by rule`, `Halo 2's black pieces`, `SHORTER SHADERS` (`airconv`, SLPVectorizer, `-O3`, `stage_in`), `Cheaper Direct3D calls`, `Metal 4 commit feedback`, `10WH` (GPU hunt, `DontCare`, HUD blurs), `Groundhog's unread HUD blurs`, `Drawing queue and camera turns`, `The audit, lists`
- **CPU, Turns & Converter:** `The waits between Play and the first picture` (lobby countdowns, limiter, drawing loop), `Step 2, P2.6` (16 MB stack), `BOOT-ODST-REACH` (`pace.rs`, `GetTickCount`), `BOOT-H4-GH` (Capstone flags, spin loops, limiter), `WIRE-HV-6A` (Hypervisor VM-exit cost, turn length, `apart.rs`), `Clocks and build settings for the M5 Pro` (`cntvct_el0`, `-mcpu=apple-m5`), `OPT-CPU-APART-AUDIO-HOT` (`SeqCst` ring, Vorbis, mixer), `OPT-CPU-LIFT-AND-PGO` (`LOOK_AT`, PGO staleness, `seen.py`), `Lockdown spawn`, `The crowded second after the spawn`
- **Warm-up & Metal Archives:** `Step 2, P1.6` (serial archive build), `Tracks 4A-2 and 4B-2` (LMDB shard cap), `H3-FINAL` (`settle.rs`, `LEFT_OVER`, 25 s soak), `MERGE-7A` (Reach/ODST sweeps), `MERGE-7B` (`copies.json`, `pipelines.json`), `WARM-UP LAUNCH 1` (`every_copy`, serial warm-up, notch), `OPT-AGX-PSOS-AND-DEPTH` (AGX variant footprint limit), `IMP-TRACK-4` (`<6 x half>` ODST shader, `metal-validate` batching, H1 Anniversary free combination)

- **CPU, Turns & Converter:** `Step 2, P2.6` (16 MB stack), `BOOT-ODST-REACH` (`pace.rs`, `GetTickCount`), `BOOT-H4-GH` (Capstone flags, spin loops, limiter), `WIRE-HV-6A` (Hypervisor VM-exit cost, turn length, `apart.rs`), `Clocks and build settings for the M5 Pro` (`cntvct_el0`, `-mcpu=apple-m5`), `OPT-CPU-APART-AUDIO-HOT` (`SeqCst` ring, Vorbis, mixer), `OPT-CPU-LIFT-AND-PGO` (`LOOK_AT`, PGO staleness, `seen.py`), `Lockdown spawn`, `The crowded second after the spawn`
- **Warm-up & Metal Archives:** `The match's window at once` (Space or not), `Ready at once` (what may run side by side), `Opening the graphics files before a match` (SHA-256, threads), `Step 2, P1.6` (serial archive build), `Tracks 4A-2 and 4B-2` (LMDB shard cap), `H3-FINAL` (`settle.rs`, `LEFT_OVER`, 25 s soak), `MERGE-7A` (Reach/ODST sweeps), `MERGE-7B` (`copies.json`, `pipelines.json`), `WARM-UP LAUNCH 1` (`every_copy`, serial warm-up, notch), `OPT-AGX-PSOS-AND-DEPTH` (AGX variant footprint limit), `IMP-TRACK-4` (`<6 x half>` ODST shader, `metal-validate` batching, H1 Anniversary free combination)
- **Tooling, Builds & Checks:** `Step 2, P2.6` (`lldb` hang), `BOOT-ODST-REACH` (`vmmap` Rosetta), `MERGE-7A` (merge pitfalls, APFS clone `out/modules`), `Clocks and build settings` (`lto = "thin"`), `SHORTER SHADERS` (`libairconv.a` relink), `10WH` (comparing GPU runs), `Drawing queue and camera turns` (warm clone `out/modules`), `Measuring on the screen`, `The audit, checks and tests`

## Step 0, job 2b (real shaders, 24 December 2026)

- **Counting compiles with a sandbox rule** (`allow mach-lookup ... (with report)`): it saw 0, even for a program that compiled 391 pipelines. Metal reaches its compiler another way. What counts correctly is Metal's own log line "Metal Compiling Shader", one per shader, blocked attempts included.
- **Blocking the compiler in an app that has never drawn:** not run. With nothing blocked, a first clear, copy or resolve makes Apple's driver compile small programs of its own, so a blocked one may abort. Launch the app once unblocked first.
- **Passing D3D11's depth bias straight to Metal for 24-bit depth** (DXMT v0.80 does): shadow maps get up to 8 times too little bias, because we store that depth as a float and Metal then scales the bias by the depth. `d3d11::depth_bias` shifts the viewport's depth range instead.

## Step 2, P1.6 (shaders and the Metal 4 archive, 24 December 2026)

- **Giving a capturing Metal 4 compiler all 391 pipelines at once:** ended in bad memory on the compiler's own threads (`build/p1-6/logs/archive-all-at-once-*.log`; our fault net caught it). One pipeline after another works, and builds all 391 in 1.0 s with Metal's cache warm. The cause, inside Metal, is not known.

## Tracks 4A-2 and 4B-2 (starter archives, 24 December 2026)

- **One Metal 4 binary archive for a whole large game:** Metal's archive has its own storage limit (its LMDB map) and stops with `MDB_MAP_FULL: Environment mapsize limit reached`: all 17,039 Reach pipelines failed, and a Halo 4 list stopped at 17,020 different pipelines, while 13,317 fit cleanly (`build/odst-reach/pipelines-logs/reach-all-maps-archive.log`, receipt 33). Split a large game's archive into shards of about 10,000 to 12,000 pipelines. The limit is not a number of pipelines: on 26 December one Halo CE part of 10,000 (Anniversary) and Halo 3's grown list (12,484, 11,852 different) stopped the same way, while 10,000 of Halo 2 fit in 180 MB. Halo CE is now cut at 6,000 and Halo 3 into two.

## Step 2, P2.6 (Halo 3 starts, 24 December 2026)

- **`lldb` on the game:** hangs until the time limit and leaves a stopped process behind, because macOS' developer mode is off and it asks for a permission. Do not turn that on. Printing the calls at a stop with `std::backtrace` (names like `g_20d0d4` are the engine's own offsets) showed the same.
- **A default stack of 1 MB for the game's threads:** Halo 3's text drawing takes 786 KB in one function and ran off its end at step 610. Windows takes the default from the main program: 16 MB in today's app.
- **Matching the driver's "Metal Compiling Shader" lines to copies by time:** wrong shapes, because the driver works them off in the background. With a pause of 14 ms after each copy the list is right and always the same.
- **Warming up only the texture sizes at which a program was seen being made** (156, then 193 of 2,277): 47 to 63 programs were still made while the map loaded, because which copy needs one depends on the copies before it. The whole list leaves one and takes 0.3 s more. That one is a clear of a 480 x 180 RGBA16F target to (0.5, 0.5, 0, 0) while the map loads; clearing such a target in the warm-up did not make it.
- **`allowGPUOptimizedContents` off,** so that copies would need no program of the driver's: 160 instead of 158, so no help.

## H3-FINAL (Halo 3 finished, 24 December 2026)

- **The one program left over on a first start is not the clear of the 480 x 180 target** that P2.6 blames above. It is a copy into a 16 x 16 x 16 table of colours, a 3D texture, 4 ms earlier. A pause after each new pass showed it; reading a 1 x 1 target back in the warm-up changed nothing.
- **Recording each map's texture copies for the warm-up:** a mission's later parts load textures that a short recording never sees. The bitmap tags of the 38 maps have all of them: 1,049 kinds, and the recordings added only 11 that the engine makes itself.
- **Calling the graphics ready when the warm-up's last copy is done:** on a first start the driver goes on compiling for 2 seconds, so 291 of 824 programs came after "ready", and a second start made 141 of them again. Waiting a fixed second was too short. `settle.rs` waits until Metal's own file has been quiet for 1.5 seconds: 821, then 0 and 0.
- **Trusting 391 captured pipelines from 3 maps as proof for all 38:** 40 more were asked for in 14 maps, and each would have ended the match. Causes: texture cameras in ten missions, late decals and leftover write masks, effects with alpha, the missions' screen effects, fades and black bars.
- **Five seconds on each map as the test that nothing is missing:** all 38 passed that, and then 4 players on Guardian were stopped after 18 seconds, and map 96 on another visit. A see-through surface drawn right after an effect that writes alpha keeps that effect's write mask, because choosing a blend mode leaves the masks alone (277d38). `LEFT_OVER` in the pipeline rules lists both for every draw that sets no mask, and the check now has 25 seconds on every map with 4 players (`soak`).
- **A sandbox that hides Metal's own cache:** then even the small pipeline that puts pictures on the screen has to be compiled, and no map starts. A quoting mistake in `checks/H3-FINAL.zsh` did that. As in P2.6, the app's own cache, which the preparation before the menu fills, stays readable; the compiler does not.

## BOOT-ODST-REACH (ODST and Reach start, 25 December 2026)

- **Running the engines without a rule for the time of a step:** 69 steps a second instead of 60. `crates/hn-odst/src/pace.rs` and `crates/hn-reach/src/pace.rs` replace the function that reads it.
- **Letting Reach's drawing thread keep its turn while it polls `GetTickCount`:** it held the one turn for up to 66 ms and the game fell to 12 to 47 steps a second. The call now gives the turn away when it is asked again within 5 µs.
- **Listing each Reach draw only with the write mask and alpha setting of its own pass:** hundreds missing in play. Both stay from the draw before, so the list needs the left-over ones too (`with_left_overs`).
- **Listing strips and lists separately:** no use, both become the same pipeline.
- **Searching `vmmap` for "rosetta":** `/usr/lib/libRosetta.dylib` is in every native program, Finder too. Look for `/libexec/rosetta` and `/libexec/oah`, and for `Code Type: ARM64`.

## BOOT-H4-GH (Halo 4 and Halo 2 Anniversary multiplayer start, 24 December 2026)

- **Believing capstone about flags:** it says vector compares (`cmpps`, `cmpss` and the like) and `prefetchw` write the processor's flags. They do not. The converter then dropped a loop's own `sub`, and Halo 4 read past its data when the players appeared (caught fault, function `a8e320`). First worked around in `offline/hn-h4-gh-pipelines/convert.py`, then fixed at the root in `convert/liftfn.py:33,154` (tested in `convert/tests/test_running.py:19-82`), and all 7 engines plus `MOPP.dll` were re-lifted after the fix (companion DLLs scanned with 0 hits).
- **Taking every small loop that writes no memory for a wait:** some of them walk a list or count, and gave the turn away on each round, so physics nearly stood still (`a835b0`; Groundhog `a84780`).
- **Handing over the turn at a spin loop's jump back:** Groundhog's lock (`2743f8`) counts itself in before it waits, so the thread that it waits for waited too: always stuck at step 355. The turn is now handed over at the loop's `pause`.
- **Listing any object material on any vertex type** so that nothing is missing: five times as many pipelines, for four that were asked for. The rules that were missing were the write masks that a pass leaves for the next one, the volume fog's own pass, and three kinds of tag.
- **Trusting the engine's frame limiter to keep the game's speed:** it counts the time by which its wait ran over twice (`5ee60` of halo4.dll: the picture gets the real time, the next one starts from the planned time). On Windows that is next to nothing. Here a wait runs over by 0.4 ms (120 pictures a second) to 2 ms (60), so a hidden match takes 62 to 70 steps a second instead of 60; when the engine does not wait it is 60.
- **Pressing Y to leave Halo 4's opening films:** short presses, repeated taps and holding it for 1,200 steps show "Skip" and do nothing. Not looked into further. The check starts campaign missions at a rally point instead.
- **Short learning runs of opening films** as proof that no pipeline is missing: a longer one of Shutdown and a rally point of Midnight still found holograms with the "add" blend (393100) and letters on the HUD's own surface.

## MERGE-7A (eight tracks into one, 25 December 2026)

- **Trusting a merge without conflicts:** Git showed three, and two more only when things were built. `offline/hn-odst-reach-pipelines/build.rs` changes Halo 3's `rules.rs` by its text, and that text was new; `boot_odst_reach` used the old names of `options.rs`, and `cargo clippy --workspace` never builds it, because it needs `--features odst-reach`. After a merge also run `cargo clippy -p hn-app --all-features --all-targets`.
- **Taking Halo 4's address of the frame limiter for Groundhog's (`5ee60`):** that is inside another function there. Groundhog's begins at `5eaf0`.
- **An archive of one map as a quick check:** with the left-over states Reach's `m10` alone lists 30,033 pipelines and Haven 37,166, more than one archive can hold. The checks look at the whole, sharded archives instead.
- **Keeping the list of controllers locked while players change seats:** the live test hung. Take what is needed out of the list first.
- **Cloning a build folder that Cargo is writing to** (`cp -cR build/warm-target`): a file vanishes on the way and the copy is half a copy. Clone it when no build is running. And in a clone from another folder `hn-present`'s shader build fails until its `out/modules` is removed.
- **Sweeping maps with one player and no buttons pressed** as proof that ODST's and Reach's lists were whole: every Reach mission stopped once two players were in play (a full-screen step of the second player follows the first one's HUD and keeps its write mask), and ODST stopped when the visor came on. `boot_odst_reach ... --collect` with `input-a.csv`, 2 to 4 players and a rally point past the opening film finds such gaps in half a minute a mission.

## MERGE-7B (one app for seven games, 25 December 2026)

- **Five seconds a map with one or two players** as proof that Halo CE's and Halo 2's lists were whole: with four players and buttons both campaigns stopped within 20 seconds. Halo CE's sealed list also had Direct3D 9's depth formats (40 and 45); the game uses 20. Its classic draws now come from rules (`offline/hn-h1-pipelines/src/live.rs`), and a recorded draw that no rule gives stops the build.
- **Recording campaigns with a script that never presses Y:** the players sit in the opening film all the time. `checks/final-gate.zsh` makes a script with Y in it. In ODST, Reach and Halo 4 begin at a later rally point.
- **Taking a finished run for a seen game:** ODST's first co-op picture was black and the run still counted. The gate now refuses pictures with nothing in them.
- **Warming up copies by texture size alone** (`uploads.list`): Halo 4 and Groundhog made 6 to 9 more driver programs after the warm-up, one of them only now and then, so a second launch could still compile. About 200 kinds a game are color tables, arrays and parts of textures; `copies.json` beside the archive has the exact ones. Copies of a few rows into the 1024 x 1024 page of letters depend on timing, so a new kind can still turn up.
- **Leaving `pipelines.json` out of every piece in the app** to save room: five games' pieces are confirmed against it and refuse to open. Only Halo CE's and Halo 2's do without.

## ODST-GPU-FAULT (one GPU page fault as a map had loaded, 25 December 2026)

- **Reading `MTL4CommandQueueErrorDomain 1` as "page fault":** Apple's header calls 1 a timeout. The kind of fault and its address are only in `gpuEvent-*.ips`. Its `process_name` is `probe` for every program that `fresh-app.sh` starts, so look for the process in `log show` (`IOGPUMetalError`) before blaming a run.
- **Freed too early, or not on the residency set:** an audit of each texture and buffer that ODST's draws and passes name found neither in 600 steps, 1 and 4 players. Taking a view off the set leaves its texture on it.
- **Vertices past the end of their buffer:** none in ODST. But DXMT's shaders do not check that, whatever our comments in `context.rs` say: only structured and raw buffers are checked, vertex and constant buffers are not.
- **Finding what lies at a GPU address:** buffers and textures get the same addresses at every launch of a map, so a run that logs them (textures answer `gpuAddress`, which is not public: never in the app) and hands no draws to the GPU names the resource without a new fault.

## Halo 2's lit smoke (25 December 2026)

- **A vertex shader without a picture (rasterization off, writing to a buffer) in a Metal 4 archive:** about ten spellings of the description were tried. The archive takes the pipeline when it is built and then does not have it ("Failed to find vertex function"). As a compute kernel around the same converted code it is kept. `offline/hn-h2-pipelines/src/lit.rs` makes one by linking.
- **The older kernel for this smoke, `crates/hn-h2/src/particles.metal`:** its test compared 20 analytic inputs. Read against the game's code it is not the same: at most 4 shadow maps a lamp instead of 6, a place outside every shadow map counts as lit, and the cell of the light grid is rounded another way. It stays only because the sealed archive has it; play uses `lit_particles.metal`.
- **Looking for the smoke in classic graphics:** it is only in the Anniversary renderer, and Metropolis turns classic at the end of its film. View (0x20) turns it back.

## Halo 2's Anniversary pipelines by rule (25 December 2026)

- **Recording Anniversary draws until none are new:** each start shows other materials at random, so the list never closed. The game's own setup scripts (`*_sdr_setup.sd` in `cache.pck`) and the switches in its shader caches give the pairs and the blending. Made from the older recordings alone, the rules gave 287 of the next 298 draws, all 263 materials and effects among them.
- **One proof run per fix:** a strict run stops at its first missing draw, so every round showed one gap a mission. `boot_h1_h2 ... discover` over all 14 missions with View in the script shows them all at once.
- **Guessing why a five-texture mesh has 4 bytes too many:** not a color nobody reads, and not on every such mesh. A light map in a texture has a tangent of its own; the shaders count to four tangents, the mesh has five.
- **Trusting the shader cache to be whole:** it lacks blended billboards (`glt`) and billboards that bend light (`distort`), first met on map 41. The engine compiles those, so `compile_texts.zsh` makes them ahead.
- **Linking the shared `texts` folder into a private recording folder:** `discover` writes what it is asked into it, and the next build of anyone would have tried to compile it. Copy it.

## Halo CE's Anniversary pipelines by rule (26 December 2026)

- **Trusting rules that were only read out of the DLL:** they gave 6 of the first 230 Anniversary draws that play made, though every check was green, because no check pressed View in Halo CE. One wrong color format (87 for 91) was behind 219 of the misses. Corrected from those recordings, they gave 15 of the next 16 new draws.
- **Finding every parallax material by its texture's description** (which shaders the cache lacks): the switch comes from presets that the description only names, and the depth map is found by its name. Recording is quicker.

## Measuring on the screen (26 December 2026)

- **Raising the game's window over a permission question of macOS:** the question stays on top, in a full-screen Space (level 9) and without one (level 26). Only an answer takes it away.
- **A monitor beside a timed run:** reading the window list and `ps` every 10 seconds made one or two late pictures each time, 102 of 121 in ten minutes. Look at the machine before and after, never during.

## WARM-UP LAUNCH 1 (no compile after the warm-up on a first start, 25 December 2026)

- **Blaming the last new texture copy in the log** for a late compile: Halo CE's, Halo 2's and Halo 4's late programs were copies between buffers. The driver has one for each alignment (1, 2, 4, 8, 16 bytes) of length and target, and the warm-up had made only the one for 16.
- **Matching "Metal Compiling Shader" lines to calls by their time alone:** the log's clock ran 12 ms early in the morning and was right an hour later. Submitting and waiting 14 ms after every new kind of call leaves one suspect for each program.
- **Reading "fewer programs than copies" as requests that the driver drops:** it drops none. It works them off one after the other, about 200 a second, so wait until its file is quiet before counting.
- **Recording the copies that matches make** as the only list: a readback has a program for each number of rows up to 33, and a copy of up to 32 x 32 blocks one for each exact size. `hn_metal::every_copy` makes all of those, about 4,600 programs.
- **Covering tiny odd levels of odd-sized textures** (a 5 x 9 level of a 184 x 296 texture) in the same way: about 5 of 100 random ones still made a program, and each format needs its own. The games' own lists of textures have to cover them.
- **Warming up three games side by side before the menu:** Metal then keeps a file of programs for each process (`functions.data`, `functions1.data`, `functions2.data`), and Halo 2's first match made 26 programs again on its loading screen. One after the other there is one file.
- **Covering the strip beside a MacBook's camera from a full-screen Space** with `setFrame`, `constrainFrameRect` and `FullSizeContentView`: macOS keeps the window 26 points short. Only a borderless window covers it, and that hides the players' menu, so only measured matches use one.
- **Reading `bottleneck=` of `SCREEN-120HZ.zsh` as the cause:** its graphics time is only the last copy to the screen, never the game's own drawing (work/reports/62).

## OPT-AGX-PSOS-AND-DEPTH (Apple's limit for finished shaders, 25 December 2026)

- **Letting pipelines go to get below "AGX: exceeded compiled variants footprint limit":** the driver counts everything a process ever took out of an archive. Halo 4 with 2,000 pipelines kept and the other 70,271 taken out and dropped one by one still got the message. Only a new process starts from zero, and every match is one.
- **Taking out the pipelines that the rules list for one map:** the rules are wide, 39,000 on average for a map of Halo 4, 35,000 for Groundhog, 28,000 for Reach. Halo 4's message comes between 16,000 and 18,000. A real match on Haven draws with about 165.
- **Folding strips into lists in the pipeline lists to make the archives smaller:** `hn-build convert` has always done that in each piece. Halo 4's 8,409 "extra" pipelines are names, not pipelines; 38 were really in two pieces.
- **Warming up every load with every store:** 9,183 such passes made no program that every load and every store by themselves had not made. Depth without a stencil made none either.

## SHORTER SHADERS (`OPT-AIRCONV-SHADERS`, 25 December 2026, work/reports/65)

- **LLVM's SLPVectorizer on AIR:** it turns the position's four tests into a 4-bit number. Apple's compiler service aborts on that (27 crash reports) and `metal-validate` accepts it. The patched converter now refuses such code by name.
- **All of `-O3` before Apple's own compiler:** Halo 4's pixel shaders get 0.3% longer with 2.1% more texture samples. For vertex shaders it is a wash: Halo 3 1.2% shorter, Halo 4 0.03% longer. The scalar passes alone do no harm.
- **`[[stage_in]]` with a vertex descriptor:** 2.6% more instructions and 41% more loads than reading the buffers in the shader. Apple's GPU has no unit for it.
- **Metal 4.1 instead of 3.2 for vertex shaders:** 62 of 925 longer, none shorter. For pixel and compute shaders no instruction changes.
- **NoNaNs, NoInfs, contract for vertex shaders, Apple's "fast math" module marks:** at most 29 of 98,303 instructions.
- **Threadgroup size on the compute pipeline:** no instruction changes, and every archive made without it stops giving out its compute pipelines.
- **Comparing converters without relinking hn-build:** cargo did not notice a new `libairconv.a`, so every variant came out the same. `build.rs` names the files now.

## Cheaper Direct3D calls (25 December 2026)

- **Letting the vertices of a pass start while the pixels of the pass before are still drawn** (finer Metal 4 barriers): no gain in Haven, Lockdown or Storm, old and new in turn (57.6 and 54.8 pictures a second with it in Haven, 58.0 and 57.7 without). Taken out again.
- **Blaming `classic/timestamps.rs` for Halo CE's spin:** the line passes on every `GetData`. The game waits for its lens-flare counts; the timers there never blocked in four matches and missions.
- **Comparing one probe with one from half an hour before:** all scenes were up to 12 pictures a second slower the second time, unchanged parts too. Run old and new in turn, and look for other matches first: `--exclusive` does not stop one that has already started (`pgrep -f 'play --engine'`).
- **`bottleneck=` since report 63** goes by the game's own graphics time, but by its worst hundredth: a scene that mostly waits for the turn can still be called "GPU".

## WIRE-HV-6A (more than one core for Halo 4, Groundhog and Reach, 25 December 2026)

- **Apple's Hypervisor mode (`6a`) for the engines that miss 120:** not wired, it would be slower. One call out of a virtual CPU and back costs 0.76 µs (1.08 µs with four of them), and Haven with four players makes about 173,000 host calls a picture, 76,000 of them Direct3D. Those alone are 58 to 82 ms, and a picture has 8.33 ms. `hn-hv`'s TSO also does not make the converted code safe on two cores: it is compiled from C with plain loads and stores, whose order clang may change before a processor sees them. All engines would need another conversion.
- **Shorter or longer turns:** the turn is in use 98 to 99% of the time in Haven and Lockdown, and handing it over costs 1.2%. Nothing to gain there. What helps is work that needs no turn at all: Direct3D (`crates/hn-app/src/apart.rs`).
- **Waiting for all notes when a game gives its last reference to an object back:** Halo 4 does that in the middle of a picture, and it cost 28% of the drawing thread. The last `Release` is a note like the others.
- **`[0, 1, 2].map(|i| argument(ctx, i))` where it runs 76,000 times a picture:** not inlined, a quarter of the cost of a note.
- **Judging a change with `sample` attached:** Haven falls from 84 to 59 pictures/s while it samples. Use it for where time goes, never for how much.
- **The audio decoder without the turn** (Halo 4's function `a39560`, about 8% of the turn): not tried. It gives way in its loops and shares the engine's memory pool, so it needs the turn's order.

## Clocks and build settings for the M5 Pro (25 December 2026, work/reports/67)

- **Reading `cntvct_el0` as 24 MHz** (`* 125` for `rdtsc`, `* 5 / 12` for `QueryPerformanceCounter`): on the M5 it counts 1,000 million a second for a new program, so the games' clocks would have run 41 times too fast. It also counts while the Mac sleeps, and `mach_absolute_time` does not. `hn_win32::uptime_ticks` allows for both.
- **Working out the time asleep at any moment:** the processor's two counters change up to 1 ns apart, so next to a tick's edge the difference comes out one tick wrong. It is taken in the middle of a tick only.
- **`queryTimestampFrequency` for the ticks of `sampleTimestamps`:** it says 24 million, for Metal 4's counter heaps. `sampleTimestamps` counts nanoseconds.
- **`-mcpu=native` for the converted engines:** Apple's clang 21 takes it for an M4 on an M5 Pro. `convert/compile.py` names `apple-m5`, as it always did.
- **`lto = "thin"` for our own crates:** 28.2 against 28.2 thousand million instructions in `replay chains` with one codegen unit for each crate and no LTO, cycles equal within their spread. It put 150 names of Rust's own library twice into the program with the referee's hooks, and a change in hn-app took 42 s to build instead of 8.

## OPT-CPU-APART-AUDIO-HOT (work off the turn, 25 December 2026, work/reports/69)

- **Plain `Acquire` and `Release` in the ring of `apart.rs` instead of `SeqCst`:** `publish` writes `head` and then reads `asleep`; the reader writes `asleep` and then reads `head` (`tell` and `wait` do the same with `tail` and `wanted`). Without one order for all of them both can miss the other, and the reader sleeps for good. They also run once in 512 words, not at every call, so there is nothing to gain.
- **A cheaper clock in hn-turn (`cntvct_el0`, 0.24 ns instead of 7.2):** 83 to 94% of all clock readings in the samples are those of threads that wait for the turn, on cores nobody else needs. The readings at a hand-over are 0.2% of the turn. Not changed.
- **Taking hn-audio's mixer off the turn for Haven and Lockdown:** it holds the turn 0.1% of the time there. The 8 to 16% are the engines' own Vorbis decoder. In Halo 3 and Reach the mixer had 3 to 4%.
- **Mixing each channel by itself in pieces of 64 frames:** 1.2 to 2.5 times slower than one sample after the other. Taking the interleaved samples apart costs more than the sums. Whole frames with the number of channels known to the compiler are 7 to 10 times faster.
- **Looking for something periodic behind the gaps of 30 to 75 ms:** there is nothing. `checks/h3-tour.csv` lets all four players turn round at full speed at steps 5, 305, 605 and so on. In Haven 58% of these gaps come within 40 steps of that, in Countdown 50%, by chance it would be 13%.
- **Asking for the turn only when notes are handed over, and a short function for plain calls in `apart.rs`:** `sample` gave `called` 7% of the drawing thread, half of it for that question. Without it: Haven 106.7 pictures/s against 108.6, Lockdown 111.9 against 111.8, two runs each. No gain, and a weaker check, so it is out again.
- **More of the drawing thread off the turn in the same way:** the unpacker and the Vorbis decoder are the only large parts of Halo 3, Halo 4 and Groundhog in the samples that `checks/off-turn.py` lets through.

## Metal 4 commit feedback (25 December 2026, report 68)

- Registering the feedback block only once per reusable commit options object lost the game timings after frame two. The screen judge fell back to copy times even though the column existed. Register the retained block on each submission and check the raw `game_gpu_ms` coverage. The final run had 22,565 of 22,569 values. See `build/screen-120hz/68/feedback.log` and `coverage.log`.

## 10WH (GPU hunt, 25 December 2026)

- **Comparing GPU milliseconds of two separate runs:** macOS lowers the GPU's clock until it looks busy (1.28 to 1.37 of 1.62 GHz in a Guardian match at 120 Hz), and other tracks' games share it. A saving of 15 % can look like none, or like twice as much. Switch the change on and off every second picture of one run and compare neighbours.
- **`DontCare` instead of `Load` for passes one quad covers:** 1 of 31 µs in a small test, and x1.02 (Haven) and x0.93 (Lockdown) in play, both within the noise.
- **`DontCare` instead of `Store` for a depth that a pass only read:** nothing in a small test; x1.00 (Haven) and x1.11, so slower if anything (Lockdown). It also leaves the depth undefined by Metal's own rules, so a later reader may see anything.
- **Leaving out `PixelFormatView`:** no target of a match in Haven, Lockdown or Valhalla has it.
- **Leaving out the barrier between small passes that read one another:** 8 to 10 µs each with and without. The number of passes counts, not the barrier.
- **Taking "the first constant buffer in the table" for slot 0** when looking for particle shaders that touch only their own particle: the table packs the slots a shader uses. The numbers are in slot 0, 1 or 3, depending on the shader.
- **Going on with a pass when the game switches to another target and back without drawing there:** it happens in all three scenes, and gained nothing (x1.00, 43 to 121 pairs).
- **Leaving out Halo 4's HUD blurs as soon as a later one covers the colour:** the draws multiply the alpha that is there, so 2.3 million alpha bytes came out different (no colour byte). Follow colour and alpha one by one (`later.rs`): then nothing differs, and 3 of 5 blurs still go. Groundhog draws them in another order, and there nothing can be left out that way.

## Groundhog's unread HUD blurs (Batch Merge 8, 25 December 2026, work/reports/71)

- **Leaving out Groundhog's HUD blurs by ignoring their alpha (-1.14 ms in Lockdown):** not proven, so it stays off. In the AIR of the 38 pixel shaders that can draw its HUD, menus and letters, 32 let the fourth number of a texture reach what they draw, among them the three used most in Lockdown (`03d796e9`, `625b9e74`, `e86acbc1`). Which texture they read is chosen by the map's data, so it can be a blur target. In 700 steps none did, but that is no proof. Two draws of the chain itself (`d6f8b904`, `fda77c8a`) hand the alpha on as well.
- **Asking for a dynamic buffer's own memory with `Map` that throws away** (`apart.rs`, before the direct pages of report 68): since then the answer is a piece of a page that another buffer gets later, and the game would have written there. Only `WRITE_NO_OVERWRITE` gives the memory that never moves (test `a_dynamic_buffer_has_one_memory_of_its_own`).
- **Taking `bottleneck=GPU` of `screen-120hz-judge.py` for the cause:** it only looks at the 99% value. In Haven 160 of 181 late pictures needed less than 8.33 ms of GPU time, and 180 were handed over late.

## Drawing queue and camera turns (25 December 2026, report 73)

- **Making the two rings larger** would miss the observed stalls. Neither ran out in the three count traces. At Haven step 306 there were 427 blocking staging reads of 37 parts, 189 while the last note was still outstanding. Lockdown step 605 had 446 reads of 48 parts, 186 outstanding. Reusing unchanged readbacks and closing read-only maps immediately addresses this work.
- **Carrying the Metal module cache to a different path** made the APFS warm clone fail to build. The precompiled headers embed their original absolute module path. Move aside only the clone’s copied `out/modules` before building.

## OPT-CPU-LIFT-AND-PGO (which registers a call hands on, recorded matches, 25 December 2026, work/reports/72)

- **Taking the "all memory may have changed" out of the look at `solo_wanted` in every loop** (a plain volatile read, and the assembly only for handing over): Haven 115.7 against 114.5 million instructions a picture, Lockdown 96.5 against 96.5. No gain. Leaving "memory" out of `asm goto` alone gives the same machine code, byte for byte.
- **Dropping xmm0 as a result when the called function always writes it itself:** 1 of 200 functions of Halo 3 then gave back other left-over bits than Intel (`0x7e76c`). Results are exact again.
- **`-fprofile-use` with a recording that does not fit:** clang leaves it out function by function, and `-w` hides that. It happened twice: the C had changed in between, and `ld -r -exported_symbol` hides `__llvm_profile_raw_version`, so the recording passed for one of the other kind. A build that is just as big as before is the sign. `compile.py --profile` stops now.
- **A recording as it is:** clang takes functions with nothing but zeros for cold and makes them small and slow (Halo 4 54 to 42 MB), which are the other maps and missions. `tools/pgo/seen.py` takes them out. `-pgso=false` alone does not help.
- **Leaving the recording to the end of the process:** the game ends without clang's clean-up and the file stays empty. `tools/pgo/dump.c` writes it during the match.
- **Comparing cycles a picture of runs that share the Mac:** with half of the time on the slower cores Haven needs 47 million cycles a picture instead of 30. Instructions repeat within half a percent. Only compare cycles when both runs were nearly always on the fast cores.

## IMP-TRACK-4 (offline pipelines and classic/ODST engines, 25 December 2026, work/reports/78)

- **Refusing every AIR vector wider than four elements in `ahead-of-time.patch`:** rejects a real ODST compute shader (`cs_993b82bf…`, `<6 x half>`) that the accepted archive holds; keep the 128-bit vector rule alongside the new metadata bounds checks.
- **Changing Reach's vertex table entries (type 6 offset 46, types 22/23):** reading `haloreach.dll` at `0xa334e0` shows the table already matches the DLL, and none of the 50,090 Reach pipelines use those entries.
- **Batching `metal-validate` across multiple `.metallib` files:** `metal-validate` accepts only one file per invocation (unlike `metal-objdump`, which batches 32 at a time).
- **Generating Halo CE Anniversary pipelines by free combination:** produced 229,168 effect pipelines before restricting to real mesh forms found in the packs (`meshes.py` / `scene.rs` cut the full CE list to 154,099).

## Lockdown spawn (26 December 2026, report 86)

- Restoring source files with their original timestamps after a diagnostic build left the compiled Direct3D library with counters in the shared release target. The player still printed C86 and D86. Rebuild every instrumented crate from clean source and verify the player and recorder contain no trace markers before accepting their runs.
- The screen log's wake column records when the presenter acquired a drawable. Its turn column is always zero in this path. Neither can identify which game thread waited. Trace Map and Present on the producer and the corresponding copy and GPU wait separately.

## The crowded second after the spawn in Lockdown and Haven (26 December 2026, report 89)

- **Looking for one wait, lock or function behind steps 605 to 663:** there is none. The one turn is full: about 7.4 ms of the drawing thread and 3 ms of everybody else for a picture of 8.33 ms. Draws go up by 60%, instructions by as much, instructions for one draw stay the same.
- **The texture readbacks at the spawn:** 5 to 10 ms, once, inside one picture at step 604 or 605, also at 3840 x 2160. Nearly nothing in the 50 steps after it. Not worth a second path through the GPU.
- **`hn-turn`'s hand-overs:** 0.2 to 0.5 ms a picture on a Mac with time to spare, median 0.4 µs each.
- **Replacing a hot function of the engine by hand:** the group that grows (`groundhog.dll+0x34ff94` and below) is flat. In `0x386cc0` and `0x386f64`, its two busiest, no instruction has more than about 5% of the function's samples.
- **Comparing pictures of the same steps between two runs with one seed:** after the spawn the runs drift apart (82 against 96 million instructions at steps 644 to 663). Compare instructions at the same number of words noted for Direct3D: a straight line then leaves 0.1 million of noise.
- **A run without a window as a timing:** `off_screen` waits for the GPU and copies 33 MB for each picture on the pictures' thread. Leave that copy out in a measuring build.

## Halo 2's black pieces and missing weapon (28 December 2026)

- **A race in the queue of the drawing notes (`apart.rs`):** Halo CE and Halo 2 never use it. What differed from picture to picture was where the engine puts each object's bones in its one buffer.
- **The fast pages for rewritten buffers running out:** that buffer never uses them. The engine updates it (`UpdateSubresource`), so it was cut to the declared 3,200 of its 65,536 bytes in every picture.
- **One good picture of an older version as proof that a change brought the fault:** about one picture in five looked good with it as well. Take ten pictures in a row.
- **Judging single pictures by how much is flat and dark:** good pictures of dark missions have up to 48%, bad ones of Metropolis 0 to 65%. Compare neighbouring pictures of a player who stands still instead (`checks/steady.py`).

## The audit, lists (27 and 28 December 2026)

- **Listing a draw from its own call alone** (blending, masks, surfaces, a mesh's streams from the pass name and the recordings): a carried flag (cloth, one stream), Halo 4's glow behind a menu and a shadow outline were missing, and stopped matches. Ask what the call leaves as the draw before set it.
- **A replay that passes as proof that a missing piece is repaired:** Halo 4's Forge stop comes about one time in three. Ask the list whether it has the piece.
- **Guessing that a `D3DCompile` text of 20,521 bytes of zeros was one nobody had recorded:** Halo 2 reads `cache.pck` through one reader without a lock, so another thread moved it. Twelve repeats did not show it; a 0.3 s pause between opening and reading did, every time (`crates/hn-h2/src/packs.rs`).
- **Walking by script to Halo CE's bridge or to glass in Halo 2:** not reached. The runs do not repeat exactly, because a crewman stands elsewhere each time.

## The audit, checks and tests (27 and 28 December 2026)

- **A save check that changed the note to ten minutes** so that its own 45-second checkpoint counted: it hid that a run under a minute was written over. Check with what a player does.
- **A muted run to hear whether there is sound:** `--mute` also set the engine's own volume to 0, so it mixed silence. The engine keeps its volume now; only the speakers are off.
- **`( part ) || bad+=(...)` in zsh:** `set -e` is off inside the part. `final-gate.zsh` ran all its games that way.
- **An array with an empty word used as `$name`:** zsh drops the word. `LOBBY-SWITCH.zsh` never began its mission. Write `"${name[@]}"`.
- **A test that sets a controller's value itself, then presses at once:** Apple reports no value that an app sets itself; it is read when the controller comes, 1 in 100 before the press. Pause 50 ms.
- **A test that asks in the same moment whether a killed program is gone:** it may still answer until macOS has cleared it away.
- **Tests that remove a common folder after their turn** while the next makes its own inside: "Invalid argument", 1 run in 200. Two threads making one folder at once was not the cause.
- **Judging `h2-33-still` on a busy Mac:** it draws 25 pictures a second and fails for too few different ones. The check now says "not judged" (exit 3).
- **Removing a name as unused on one branch, then joining** with a branch that uses it: no conflict, no build. Build after every join, not only each crate's commit.
- **Naming the cause of Halo 4's stop at the end of a match** (SIGBUS at 0x5a0000d64368, report 98) from the address alone: it is `halo4.dll`'s read-only data, 0x18 behind the method table that a destroyed setting of a sound effect leaves in its memory. That fits Wwise's memory manager taking a free block off its list (+0x99da4e), but any write through such a left-over pointer gives the same address. The net now says registers, callers and the memory they point at. Do not guess a repair before one such log.

## The waits between Play and the first picture (report 100, 28 and 29 December 2026)

- **The countdown of Halo 3's and ODST's own lobby as the cause of the 1.05 s before loading** (`halo3+4417c`, `halo3odst+46878`): it never runs there. Its number goes from -1 straight to 0.
- **Making the lobby's first once-a-second look due at once** (`halo3+122fc`, `halo3odst+12a8c`): it writes in the same moment as the player is let in, 1.00 s after the engine's start, but the second stays when it comes earlier. Something else of the same clock lets the player in. Not found.
- **Turning off Halo 2's picture limiter until all is loaded** (`halo2+6bf940`, its own switch at 15e40b8): four times as many rounds, not a millisecond less. Its sleeps only showed that the lobby waits. After the countdown about 1.4 s remain in which nobody reads or computes, while the lobby asks whether every machine is ready (893160). Not found.
- **Answering "yes, begin" for the one function that waits 2.0 s after loading** (Halo 3, ODST, Reach, Halo 4, Groundhog): the drawing thread asks the same time by itself and kept the picture black, so the match ran unseen for two seconds, and the steam and brightness at step 300 were off (3.96 where 3.0 is the limit). The noted time itself is set back now, for all who ask it.
- **Leaving out Halo 2's 2.0 s after loading:** for more than a second it hides the engine's own blue "Connecting to session" page. It stays.
- **Halo 2's own word "I am in the match" as the cause of the "Connecting to session" page**: it came 1.2 s after play began, about as long as the page stands, held back by the same 2000 ms as "my map is ready". Told in time, and without the 2.0 s, the page is there all the same at steps 1 to 60. Not found; the 2.0 s stay.
- **The fixed 1,500 ms in Halo 2's network settings** (`halo2+18a6ef0`, read at `8ae7f3`) as the wait of its lobby: it belongs to network events and the search for matches, not to loading.
- **Taking Halo 2's (and Halo CE's) step number for steps of play:** in our log it is only the clock on the wall (`Steps::Clock`). "381 steps run unseen" in an older log were none: the engine made no step of play in those six seconds. Its own count is at `[halo2+15fe008]+8`.
- **Judging a start by its first picture:** that one can be black. Compare pictures at the same steps with the old program.
- **The engine's clock running ahead while it loads:** Halo CE gets much slower and Halo 2 hangs. End a wait at its own place.
- **Leaving Halo 3's drawing loop to `convert/waits.py`:** the same loop also draws, so it is not a wait loop. The jumps stand by hand in `convert/idle.py`.
- **Another rule of ours in an engine with a profile:** `compile.py` took the function behind it for a stranger and refused the profile. It now knows the other name.
- **Taking a rule out again:** `relift-coop-engines.zsh` stops while the old archive still names it. Remove that archive first.

## Loading a match ahead (28 December 2026)

- **Letting a loaded match wait only by holding the engine's turn:** the threads that wait for it look every 100 µs and cost processor time. The whole program is stopped (`SIGSTOP`) instead: 0.0%.
- **Lifting macOS's background class of a match** with `beginActivity`, `setpriority(..., 0)` or by finishing the start of its `NSApplication`: it stays in class 6. `task_policy_set` with `TASK_FOREGROUND_APPLICATION` does it (a fixed loop: 252 to 127 ms).
- **Asking macOS whether the battery is charging:** it says yes while the battery falls beside a weak charger (100 to 85%). The falling percentage is what counts (`hn-app/src/spare.rs`).

## A sound sooner (28 December 2026, work/reports/104)

- **A smaller sound queue than 40.7 ms, of a fixed size:** computed from ten recorded matches, not built. On a busy Mac passes begin 20 to 50 ms late at 99%, and today's queue has gaps there already. 4 ms less adds gaps, 12 ms less also in the calmest Haven, where one pass was 30 ms late. Only a queue that starts full and shrinks while all is calm added none.
- **Judging sound gaps with other work on the Mac:** the same Countdown had 0, 13 and 15 gaps with the same program. Note the load beside every count.
- **A smaller buffer of the sound device:** not built. Apple's headers and TN2321 do not say that the size holds for one program alone.

## Opening the graphics files before a match (28 December 2026, report 101)

- **Looking for a way to open an archive without macOS adding up SHA-256:** there is none. It does not check the file: Metal opens every converted shader inside the archive as a library and names it by its sum (`MTL4ArchiveImpl::loadFromURL` to `MTLLibraryBuilder::newLibraryWithData`). The headers have one call, `newArchiveWithURL:error:`, and no option. It is paid at each opening, also of the same file in the same process (20, 15, 17 ms).
- **Taking pipelines out on eight threads:** they wait for each other in the driver. Halo 3's 11,893: 822 ms on one thread, 555 on two, 474 on three, 507 on four, 600 on eight. Opening files does get faster with each thread up to eight.
- **A list of what each map draws with for Halo 3 and ODST:** not made. All pieces of both are out 0.3 to 0.7 s after the engine has begun to load, which takes it seven.
- **Fewer threads for opening the files, so that the engine starts sooner:** Halo CE, five starts each: its start-up code had run after 26, 30, 29 and 29 ms with 1, 2, 4 and 8 threads (middle values). Everything was there after 561, 390, 272 and 196 ms. Eight stay.

## Ready at once (29 December 2026, report 106)

- **Sharing the driver's own programs out to four processes:** each had its quarter after 12 s instead of 34 for all in one, but each has a file of its own (`functions.data` to `functions3.data`), and the next single process made 2,330 programs again, for 10 s. In one process the driver works them off one after the other, whoever asks: about 20 s in an app that macOS has never seen. Threads in one process do share the file.
- **Looking the pipelines up on threads:** 6 processes took 19 s, 3 processes with 2 threads each 49 s. On the three threads of `take_ahead` one look takes 225 µs, on one thread 130. Processes do not stand in each other's way, and those that only look up leave no file.
- **One program per game for the warm-up, and opening its archives for it:** it reads only what the packages say. Once for all games it takes 4.5 s one after the other where the driver has its programs, and less on threads.
- **Nine builders for the graphics after a macOS update:** 1,442 pipelines a second against 1,510 with six. Six are in now; three were 1.6 times slower on the same parts. Rows with different parts say little: two rows with three builders gave 1,016 and 600.

## Shorter lists of prepared graphics (29 December 2026, report 107)

- **One pipeline for all that are byte for byte the same program with the same state** (S11-03): not done. Three short parts of Reach, built twice with and without them, side by side: 13,451 to 11,305 pipelines (-16%), but only -6% MB and -8% seconds (single pairs from -13% to +1%). Metal keeps equal code nearly once already.

## The match's window at once (29 December 2026, report 108)

- **The match in a full-screen Space of its own** (`space-direct-minimum-3`, until this day): taken out after one run on the television, both ways in turn. 1.07 to 1.18 s from Play to the first picture, against 0.28 s. The desktop with whatever is open on it was seen for about 0.25 s at every way back and at Restart. No picture gained by it: 1 of 1,199 refreshes missed against 0, both "Direct" by Apple's own display. Its composited fallback went with it.
- **Watching the windows (macOS' list, many times a second) while pictures are counted:** about two missed pictures a second, whatever the window; next to none as soon as the watching stops. `run.py` stops it for the ten seconds that count.
- **Showing the match's pictures during the slide into its own Space, and dropping our 0.3 s before it:** not built. The slide of about 1 s stays on the way there and back; a window over the lobby's needs none.
- **The lobby showing the match's first pictures (IOSurface) until the match's window stands:** not built. A second way for pictures through another program, only to hide a slide that is gone.
- **The window made before Play, while the match waits:** not built. A stopped program that macOS knows as an app is asked to quit at a log-out and cannot answer. Making it takes about 40 ms for macOS to know the app and 8 ms for the window (measured, unseen: `hn-present-check window`).
- **A window above all others (`BorderlessDirect`, level 26) for play:** whatever app the players go to stays under it, and a window that leaves its level lands on top of the next one. On the ordinary level macOS puts the other app in front by itself.
- **`fullScreenAuxiliary` over the lobby's Space:** the lobby has no Space. It is a window without a frame on the desktop.

## Restart without waiting for the old engine (29 December 2026, report 109)

- **The next match beside the old one that still ends:** not built. Halo 3, ODST, Reach and Halo 4 hand over a mission's last checkpoint 2 s after they were told to end. A match that had started by then would find another file in its place, or have its own written over. "Return to lobby" does not do it either: Play waits.
- **Loading it ahead into copies meanwhile (`Loaded ahead`):** the old match finishes its film in the folder that was copied, so the copy is void and the match starts anew.
- **Ending the old one sooner:** Halo 3 finishes its film only after its results. Cut off before, it is a `.temp` that no menu lists.
- **Telling macOS once that a match is in front:** not enough. Its window goes, and macOS makes a background app of it (8 to 20 pictures a second). It is said again until the engine has ended.

## Controller lobby (29 December 2026)

- Pre-scaling only the maps and sky still left the four controller cards on the painting thread. Alternating the two pages at 4K took 68.7 ms at the median. Reusing the card layers brought this down to 2.5 ms.
- An immediate handoff only works behind an ordinary app, where button reports stay live. After play or another game the old reports can be silent. Wait for real foreground reports and consume held inputs for 240 ms.
- The older `build/final` rejected `play --strict` before starting. For the four layout checks, an older verified app supported strict play with the same controller path.

## Connecting and names (29 December 2026)

- “Didn’t connect” clipped in the compact fourth card at the 22-point minimum. The shorter status fits. The guide separately names the cable fallback.
- Leaving the guide for the lobby keeps discovery alive. The page test now checks for StopLooking at Maps before it checks the missing film.

## Continue with several players (29 December 2026)

- **Giving the engine another starting point (`insertion`):** not the cause. The engines read the saved game's own; all but Halo CE jump over loading it when more than one plays.
- **Answering a question of the engine to its host:** there is none. It looks at its own options, so the jump itself had to go.
- **Saying "one player" to the engine while it loads:** not built. The same question is asked in 4 places in Halo 3 and in 11 in Halo 4, and only one of them is about the saved game.
- **Taking the same jump out in Halo 2 (`+0x353a4`, `7568`):** the saved game is loaded, then the game stands still and black for two and four, from a film's checkpoint and from one in play (`+0x36a0` in the saved game, its count of steps, never moves). One player is fine. Not found out why. Lead, read in the code only: in a co-op match every step comes with a number, the game's time and a random seed (`+0x865b20` compares them, `+0x88c1c0` is called when they differ), and loading sets the game's time but not the number (`+0x34` of the object at `+0x18a4338`).
- **Going on in Dawn with four from the checkpoint of its first 3 seconds:** black. It was made before players 3 and 4 had come.
- **Taking a match without graphics errors as a good one:** a black picture has none. Look at one.
- **Asking for a checkpoint during an opening film (`--checkpoint-at`):** the engines refuse it without a word. A check must see that one was made, or it passes on nothing.
- **Counting any "saved game in" line after the request as a checkpoint made in play:** Halo 3, ODST, Reach and Halo 4 hand over the last one once more at a match's end, also when it is the one from the start (Reach and Halo 4 not with two players). Only what comes before "ending the match" counts.
- **Reading the step in the log for Halo CE and Halo 2:** they count by the clock there, from 0 in every match. Their own count is in the saved game.

## Less work in every converted call (29 December 2026)

The steps and tools named here (`kept`, `back`, `narrow`, `HN_STEPS`, `HN_ORDER_FILE`) are not in this repository; `kept` was left out too: 3 to 4% fewer instructions, below the bar of 5%.

- **Leaving out the call of the stack probe** (S10-02, first half): 5,192 functions of Groundhog ask for r10 instead of 2,276 without it, but the recorded match goes through it in 0.2% of its calls. 0.0% fewer instructions.
- **Not storing the rest of a frame that no called function reads** (S10-01, second half): beside `kept` and `back` nothing was left to gain, even when every store below the return address was left out.
- **Small functions of another file copied into the caller** (S10-05): 37 functions, 4.9% of the direct calls, at most about 0.5%. Not built.
- **Treating the rest of a scratch register as worthless after a partial write** (S10-02, second half; step `narrow`): 0.25% of the engine's own instructions, not to be seen in play. It is there, switched off.
- **`__builtin_nondeterministic_value` for an argument nobody reads:** clang writes a 0 into the register each time. An unset variable with `-no-enable-noundef-analysis` costs nothing, but is undefined where that word is missing, and the recording no longer fits. An empty line of assembly that "writes" the register is neither.
- **Passing fewer registers alone:** 0.5%. The called function still stored them. Only both together gain.
- **Groundhog's film as proof of the same steps:** two runs of the same engine with the same seed write the same first 181,235 bytes, on every map. Those are the description of the match; the steps come behind and differ from the first one on. With one player, without buttons, with one picture a step, or with macOS's random numbers and the date fixed: two old runs part at the spawn (step 605), where players swap their places. Only Halo 3 has a judge for steps (the referee's `fix1`).
- **Counting a picture's instructions while the number of pictures varies:** 1% to 2% of scatter. Without `--smooth` there is one picture a step and the work is the same.
- **No return address, and no stored `rbp`, wherever the called function itself does not look** (both steps in their first form): 3.66 return addresses and 3.04 stores in 100 instructions could go, but `checks/P1.2.zsh` failed: `RtlVirtualUnwind` found 1 function where 7 were open (`back`), or took a left-over value for the frame pointer and stopped the program (`kept` alone; both together hid it). Now only where no walk over the stack can begin (`facts.py`: `walked`): 1.92 and 2.72. After that `back` gave 0.4% on top of `kept` (Lockdown, 4 runs each, single runs ±0.4%), not to be told from the scatter: switched off. The comparison with Intel cannot see this: run P1.2 after every change of what a call stores.
- **The recorded match's functions side by side for the linker** (S10-06, `HN_ORDER_FILE`): waiting for code is 31% of the cycles, but 8 runs on two maps could not be told from 8 without the list. It is there, not used.
- **Cycles counted while others build:** the same two engines gave +12% and -11% on the same day (loads of 9 to 195). Only `--exclusive` rounds in turn say something, and even there 2% is inside the scatter.
