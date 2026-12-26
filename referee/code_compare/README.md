# L1 and L2: converted code against Intel

`../l1_check.py` tries every instruction form that the DLLs use and compares every register, flag, vector and byte.
`../l2_check.py` runs whole functions and compares what their caller may still use (ruling 12). Both take Unicorn's
answer under the rules in `RULINGS.md`. Unicorn is GPL-2.0: it is a test
tool, stays in `referee/`, and is never linked into anything that ships.

    referee/l1_check.py --converter "COMMAND" --out OUT --table TABLE halo3.dll [companion DLLs]
    referee/l2_check.py --converter "COMMAND" --out OUT --table TABLE --dll halo3.dll --pick 500 [--states DIR]
    referee/test_l1_l2.py          the planted bugs: run it after any change here

Exit 0: all equal. 1: a difference, or something not converted. 2: could not run. 3: nothing differs, but something was
not judged. `OUT/l1.json` and `OUT/l2.json` name each instruction, register, bit and input. Tools load from uv's cache, offline.

## What a converter must do

It is called as `COMMAND JOB.json FOLDER`. `JOB.json` has `level` (1 or 2), `image` (a flat memory image), `base`, `sections`
(name, offset, size, flags) and `units` (`address`, `size`, `name`, sometimes `ranges`). It writes C into FOLDER and `build.json`:

    {"header": "...", "include": ["..."], "sources": ["..."], "defines": ["..."],
     "functions": {"ADDRESS": "SYMBOL"}, "unconverted": {"ADDRESS": "reason"}}

Every unit must be in one of the last two. `decanter.py` does this for decanter and for forks that keep its `FnLifter`:
`--converter "python3 referee/code_compare/decanter.py FOLDER_OF_THE_CONVERTER"`. `guest.h` shows how the test
calls the result. Differences and faults in converted code are caught and reported; they do not crash the test.

## The reciprocal table

Recorded from today's app and passed through `reciprocals.rule()` (ruling 9). Never kept in git. `manifest.json`:

    {"schema": 1, "fraction_bits": 23, "exponents": [0,126,127,253,254,255], "recorded_from": {"app": "..."},
     "rcp":   {"answers": FILE, "answers_sha256": "...", "samples": FILE, "samples_sha256": "..."},
     "rsqrt": {the same}}

`answers`: u32, little-endian, for sign 0 then 1, each exponent in that order, each of the 2^23 fractions. Other exponents
follow by an exact power of two. `samples`: pairs (input, answer) at all exponents, which check that rule. A missing
file, wrong size, wrong checksum or missing entry stops the check: an answer is never guessed.

## A state saved from play

`NAME.json` with `schema` 1, `dll_sha256`, `function` (offset in the DLL), `image_base`, `gs_base`, `registers` (16 names and
`rflags`), 16 `vectors` of 256 bits, and `memory`: `{"address", "file"}` in whole 16 KB pages, the image and the stack included.
Numbers are strings such as `"0x1f"`. No recorder for these states exists yet.
