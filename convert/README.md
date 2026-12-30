# The converter: Intel code to C (P1.1)

Our copy of decanter's converter (`d248e55`, MIT, `LICENSE-decanter`) with Step 0's passes, made fit for whole engines.
Tools load from uv's cache, offline: `unicorn==2.1.4 capstone==5.0.9 pefile==2024.8.26`.

    py=(uv run --offline --no-project --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python)
    $py convert/engine.py --out OUT [--hooks referee/hooks/ENGINE.toml] [--rule DLL:NAME=RVA:BYTES] [--coop crates/hn-coop/rules.txt] [--jobs N] ENGINE.dll COMPANION.dll ...
    $py convert/compile.py --include crates/hn-abi/include [--hooks 9] [--rule NAME] [--jobs N] OUT/*/
    checks/P1.1.zsh; checks/P1.2.zsh; checks/COOP-4P-RULES.zsh

`OUT/NAME/` holds `code_NNN.c`, `handlers_NNN.cc` (functions with an exception handler or `setjmp`, as C++), `image.c` (the `hn_converted_image`) and
`manifest.json`. The place of a DLL in the list is its slot at `0x5A00_0000_0000`; `DLL=3` names one. The output does not depend on
the number of processes. Converted code and DLLs never go into git.

| File | Does |
| --- | --- |
| `image.py`, `flow.py` | reads a DLL; finds a function's instructions and where its computed jumps go |
| `lift.py`, `liftfn.py` | one instruction, one function as C on the register block |
| `facts.py` | what a function does beyond Windows' calling rules |
| `private_stack.py`, `frames.py`, `slots.py` | the escape rule; which frames become C variables; their C |
| `liveness.py`, `registers.py` | which registers are really handed on; registers as arguments and variables |
| `eh.py` | functions with exception handlers and `setjmp`: their tables, the ways back into them, their C++ |
| `idle.py` | the jumps, by hand, where a drawing loop finds nothing to do; the turn is handed over there |
| `waits.py` | loops that only wait for another thread; one with a PAUSE hands over the turn there |
| `coop.py` | functions that run differently with 3 or 4 players in a campaign, in both forms |
| `hooks.py` | the referee's places, checked against the file (format in its first lines) |
| `../tools/pgo/` | records what a match calls; `compile.py --profile` lays the machine code out by it |
| `referee_job.py` | answers `referee/l1_check.py` and `l2_check.py` |

## What the other pieces must know

- **Every converted function** `f_X(ctx)` starts with the return address at `[rsp]` and takes it off. So does everything it calls.
- **The app defines** (`crates/hn-app/src/processor.rs`) `y0_dispatch(ctx, target)` (the return address is already pushed; unknown target: exit 70 with the address), `y0_trap`, `y0_fault`, `y0_fastfail`, `y0_cpuid`, `y0_rdtsc`, `y0_xsave` and `y0_set_mxcsr`. **`hn-image` defines** `hn_guest_function(target)` (look-up alone, returning null for unknown targets) and `hn_slot_tables[32]` (populated once per loaded slot in `Loader::load_checked` with each image's dense lookup table). All call entry points as `extern "C-unwind"`. `ctx` holds every register at `y0_dispatch` and import calls. Afterwards rax, rsp, the scratch registers and xmm0 to xmm5 are read back; the kept ones must not change.
- **Inline indirect-call dispatch and atomic import caches:** `image.c` emits a hidden per-image table `y0_direct_<name>[]` parallel to `functions[]`, containing `g_X` only for direct, non-custom, non-hooked functions that inherit no kept register, read neither xmm4 nor xmm5 on entry, and restore xmm6..15 on exit (all others are null and fall back to `y0_dispatch`). Indirect calls in `g_` functions probe `hn_slot_tables[SLOT]` and `y0_direct_<name>[]` inline before falling back to `y0_dispatch`. Non-hooked import calls emit `Y0I` helpers `y0_imp_<rva>` backed by a 2-word `{va, fn}` static cache using acquire/release atomics on `va` and relaxed loads/stores on `fn` (relying on import slots remaining immutable after `Loader::load_checked`, safe for off-turn threads).
- **P1.3 defines** `solo_wanted`, `solo_waiting`, `solo_give_way`, `solo_wait_again`. Every thread that runs converted code must have `FPCR.AH` set:
  "not a number" results follow Intel's rule only then.
- **hn-eh (P1.2)** has the other half of `handlers_NNN.cc`; `crates/hn-eh/include/hn_eh.h` is what both agree on. Each such function keeps one
  record while it is open, on `ctx->host`, so every fiber has its own list and nothing else may use `ctx->host`. Its frame stays in game memory.
  The tables name code that nothing calls (clean-up, catch and filter code, destructors and copy constructors of thrown objects); `eh.py` adds
  it to the functions. `__GSHandlerCheck` does not count as a handler (plan 1.2).
- **`--rule`** puts a function of ours in the place of one of the engine's, in every build, called as a hook is. The crate that owns it has the
  place and first bytes. For Halo 3 that is `hn_h3_group_rule` (`PLACE` and `STARTS_WITH` in `crates/hn-h3/src/group.rs`); `checks/P1.2.zsh` shows how.
- **`--coop`** converts a function that such a rule changes twice, from the file's bytes and from the changed ones. `f_X` asks `hn_coop_large_group()`
  (hn-coop) once per call and goes to one of them. Nothing changes for one or two players. A rule behind `goes-on` asks `hn_coop_goes_on()` instead:
  several players begin at a saved game. For Halo 3 it replaces `--rule` with `hn_h3_group_rule`;
  both at one function end the build.
- **The table lists every function**, also those only ever called directly. Called through the table, one of those may leave xmm6 to xmm15
  of the block changed. `f_X` keeps rbx, rbp, rsi, rdi and r12 to r15 as Windows' rules say.

## What stops the build, and what stops the game

The build ends when an instruction has no C, a computed jump cannot be followed, a status flag is used across a call, a hook or rule does not fit,
or the tables of an exception handler are not known. Two things it does not see. Code known only by its address in data,
when it cannot be followed, is left out and named in the manifest's `left_out`, with exit code 0
(`tools/relift-coop-engines.zsh` refuses that, `crates/hn-app/objects.zsh` does not look). And a jump table found too
short shows only in the game.
The game ends loudly at an address without a function, at code behind a call that never comes back, and at a changed return address.

## Taken from Windows' rules, not proven

A function called through a pointer keeps the kept registers, reads none of them, reads only rcx, rdx, r8, r9 and xmm0 to xmm3, gives back rax and
xmm0, and writes no stack argument beyond the furthest that any function of the DLL writes by name (`argument_space` in the manifest).

A call through a pointer hands on, in rcx, rdx, r8, r9 and xmm0 to xmm3, what the function put there. If a call before it changed such a
register and the function did not set it again, it holds whatever that call left behind, and the converted code then hands on another left-over
value (`liveness.py`, MIGHT). What an instruction reads, and xmm0 as a result, is always exact.
