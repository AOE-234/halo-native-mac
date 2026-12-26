# The referee's rulings for L1 and L2

Unicorn 2.1.4 stands in for Intel's manual ("SDM"). The rules below replace or limit it. They are in
`intel.py` and `reference.py`, and `../test_l1_l2.py` tests them. A converter has no say in them.

**1. Two NaNs in one operation: two known faults in Unicorn [01r].** SDM volume 1, table 4-7, for SSE and AVX:
the result is the *first* operand, made quiet if it was a signalling NaN.

| Operands | Intel | Unicorn |
|---|---|---|
| Two quiet NaNs | the first | the one with the larger fraction |
| One signalling, one quiet, in either order | the first, made quiet | the quiet one |

This covers `add`, `sub`, `mul`, `div` (`ss sd ps pd`) and `addsub`. Every lane with two NaNs gets Intel's
answer; all others keep Unicorn's. Tests: `nan_rulings()` shows that Unicorn alone is still wrong in both
cases, and that the reference is right. If a later Unicorn is repaired, that test fails and this can go.

**2. Horizontal operations** (`hadd hsub dpps dppd`). The manual does not settle which NaN wins when two can
meet. Such an input is not used, and another takes its place.

**3. `dpps`** adds (1st + 2nd) + (3rd + 4th), as in the SDM's own description. Unicorn adds them one after
another, which rounds differently. The referee computes it from `mulps` and `addps`.

**4. AVX is not taken from Unicorn.** It rejects 256-bit forms and gets 128-bit three-operand forms wrong without
saying so. The referee models the AVX instructions Halo 3 uses from their SSE twins, 16 bytes at a time, and clears the
upper half where a VEX instruction must. An AVX instruction without a model is "no reference", never a pass.

**5. Flags that the manual leaves undefined** are not compared (`flag_effect` in `intel.py`). For a function, the
last instruction that touched a flag decides. L1 compares all other flags after every instruction; for whole functions see 12.

**6. `bsf` and `bsr` of zero** keep the destination. Whether the 32-bit forms then clear its upper half is not
settled, so inputs that would show it are not used. **`shld`/`shrd` with 16 bits and a count over 16** have no defined result and are not used.

**7. `cmpxchg`, 32-bit,** leaves the accumulator alone when it succeeds. Unicorn clears RAX's upper half.

**8. `fxsave`:** no x87 instruction has run, so its last-instruction fields are 0. Reserved bytes are not compared.

**9. `rcpps`, `rcpss`, `rsqrtps`, `rsqrtss`.** The manual only limits the error (1.5 x 2^-12), so today's app decides,
from a recorded table (plan 1.7). Unicorn's own answer is never used. For some inputs the manual names one exact
answer. Where today's app gives another one, **the manual's answer counts**:

| Input | Manual | Today's app |
|---|---|---|
| `rcp` of a denormal | infinity | a huge number, or infinity |
| `rcp` whose result is below the normal range (from `7e800c01`) | zero | a denormal |
| `rsqrt` of a denormal | infinity | a large number, or a NaN for a negative one |
| `rsqrt` of a negative number | NaN `ffc00000` | NaN `7fc00000` |

`reciprocals.rule()` does this when the table is made, counts every replacement in `manifest.json`, and refuses
the table if any *other* answer is outside the limit. If L4 ever differs from today's app at one of these inputs, this ruling is the place to look.
Without a table a converter is only held to Intel's limit, and the form stays open (exit 3).

**10. MXCSR:** control bits are compared. The six "this has happened" bits are not: converted code does not keep them.

**11. Not compared:** x87 and MMX registers. Addresses below 4 GB cannot exist in a Mac program, so forms with such a
fixed address stay open. Locked operands are kept inside 16 aligned bytes: across them, arm64 faults where Intel does not.

**12. A whole function (L2) is judged by what its caller may still use**, by Windows' calling rules (leader's ruling,
24 December 2026). Compared: `rax`, all of `xmm0`, `rsp`, `rbx rbp rsi rdi r12`-`r15`, `xmm6`-`xmm15`, the direction flag
(a function has to return with it clear), MXCSR's control bits, and every changed byte of memory. Not compared: the
other flags, `rcx rdx r8`-`r11`, `xmm1`-`xmm5`, the upper halves of the `ymm` registers, and the stack below `rsp` as it
is after the return, in the region that holds it. The 32 bytes above the return address do count. A value a *called* function leaves in one of
these registers still counts when its caller uses it, because both are compared together. L1 is unchanged: every
register and flag after every instruction. Tests: `return_ruling()`, and `MAY(...)` in `plants.c`.
