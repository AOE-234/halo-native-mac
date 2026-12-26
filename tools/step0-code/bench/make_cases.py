"""Writes the shared case file and the C for every build of the chosen functions.

usage: make_cases.py DECANTER_RECOMP DLL I08_OUT CANDIDATES.json OUT_DIR
"""
import glob
import importlib
import json
import math
import multiprocessing
import pathlib
import random
import re
import struct
import sys
from typing import Any

import dead_saves
import private_stack
import registers
import unicorn as U
from unicorn import x86_const as R

IMAGE, BUF, STACK, STOP = 0x80_0000_0000, 0x90_0000_0000, 0xA0_0000_0000, 0xB0_0000_0000
ONE, COUNT, STACK_SIZE = 0x20000, 6, 0x100000
SP = STACK + 0x80000 - 8
TARGET = 600_000  # instructions per timed sample
# rva, what the code does, input data, which of the four arguments are the number 48 instead of a pointer
PICKS = [
    (0x4394D0, "solver_4x4", "floats", (0, 0, 0, 0)), (0x43D540, "collision_simplex", "floats", (0, 0, 0, 0)),
    (0x5404F0, "audio_filter", "floats", (0, 0, 0, 1)), (0x5399A0, "audio_mix", "floats", (0, 0, 1, 0)),
    (0x6093A0, "matrix_solve", "floats", (0, 0, 0, 0)), (0x13A1D4, "struct_copy", "floats", (0, 0, 0, 0)),
    (0x6EDEC0, "cipher_rounds", "floats", (1, 0, 0, 0)), (0x3E4058, "zlib_trees", "bytes", (0, 1, 1, 1)),
    (0x6B4E60, "table_shuffle", "floats", (0, 0, 0, 0)), (0xBC9A8, "object_scan", "small", (0, 0, 0, 0)),
    (0x1982A4, "bitstream_read", "pointers", (0, 0, 0, 0)), (0x2533F8, "surface_tests", "small", (0, 1, 0, 0)),
    (0x6F4550, "sin_cos", "floats", (0, 0, 0, 0)), (0x61F3C, "match_finder", "pointers", (0, 0, 1, 0)),
]
KINDS = ("floats", "bytes", "small", "pointers", "mixed")


def fill(kind: str) -> bytes:
    rng, n = random.Random(7), ONE * COUNT
    if kind == "floats":
        return struct.pack(f"<{n // 4}f", *(rng.uniform(-2, 2) for _ in range(n // 4)))
    if kind == "bytes":
        return rng.randbytes(n)
    if kind == "small":
        return struct.pack(f"<{n // 4}I", *(rng.randrange(1, 60) for _ in range(n // 4)))
    if kind == "mixed":  # floats in the 1st, 3rd and 5th buffer, small whole numbers in the others
        f, i = fill("floats"), fill("small")
        return b"".join((i if k % 2 else f)[k * ONE:(k + 1) * ONE] for k in range(COUNT))
    return struct.pack(f"<{n // 8}Q", *(BUF + rng.randrange(n // 32) * 16 for _ in range(n // 8)))


def digest(b: bytes) -> int:
    h = 0xCBF29CE484222325
    for v in struct.unpack(f"<{len(b) // 8}Q", b):
        h = ((h ^ v) * 0x100000001B3) & (2**64 - 1)
    return h


class Reference:
    """The original Intel instructions, run by Unicorn."""

    def __init__(self, image: bytes, fills: dict[str, bytes]) -> None:
        self.image, self.fills = image, fills

    def run(self, rva: int, kind: str, shape: Any, calls: int, detail: bool, shift: int = 0, start: float = 0.5, code: tuple[int, int] | None = None) -> Any:
        """With code=(start, size), reading the return page or writing to the code counts as a fault, as it would outside Unicorn."""
        uc = U.Uc(U.UC_ARCH_X86, U.UC_MODE_64)
        uc.mem_map(IMAGE, len(self.image))
        uc.mem_write(IMAGE, self.image)
        for at, size in ((BUF, ONE * COUNT), (STACK, STACK_SIZE), (STOP, 0x1000)):
            uc.mem_map(at, size, U.UC_PROT_EXEC if code and at == STOP else U.UC_PROT_ALL)
        if code:
            uc.mem_protect(IMAGE + (code[0] & -0x1000), (code[0] % 0x1000 + code[1] + 0xFFF) & -0x1000, U.UC_PROT_READ | U.UC_PROT_EXEC)
        uc.mem_write(BUF, self.fills[kind])
        n = {"insns": 0, "loads": 0, "stores": 0, "stack": 0, "image_writes": 0, "split16": 0, "unaligned": 0}
        if detail:
            uc.hook_add(U.UC_HOOK_CODE, lambda *_: n.__setitem__("insns", n["insns"] + 1))

            def access(_u: Any, how: int, at: int, size: int, _v: int, _d: Any) -> None:
                n["stores" if how == U.UC_MEM_WRITE else "loads"] += 1
                n["stack"] += STACK <= at < STACK + STACK_SIZE
                n["image_writes"] += how == U.UC_MEM_WRITE and at < BUF
                n["unaligned"] += at % size != 0
                n["split16"] += at % 16 + size > 16

            uc.hook_add(U.UC_HOOK_MEM_READ | U.UC_HOOK_MEM_WRITE, access)
        for k in range(16):
            uc.reg_write(R.UC_X86_REG_XMM0 + k, xmm(k, start))
        args = arguments(shape, shift)
        frame = struct.pack("<9Q", STOP, 0, 0, 0, 0, BUF + 4 * ONE, 48, BUF + 5 * ONE, 48)
        for _ in range(calls):
            uc.mem_write(SP, frame)
            for reg, v in zip((R.UC_X86_REG_RCX, R.UC_X86_REG_RDX, R.UC_X86_REG_R8, R.UC_X86_REG_R9), args):
                uc.reg_write(reg, v)
            for reg in (R.UC_X86_REG_RAX, R.UC_X86_REG_R10, R.UC_X86_REG_R11):
                uc.reg_write(reg, 0)
            for k in range(6):
                uc.reg_write(R.UC_X86_REG_XMM0 + k, xmm(k, start))
            uc.reg_write(R.UC_X86_REG_RSP, SP)
            uc.reg_write(R.UC_X86_REG_MXCSR, 0x1F80)
            uc.emu_start(IMAGE + rva, STOP, count=3_000_000)
            if uc.reg_read(R.UC_X86_REG_RIP) != STOP:
                raise SystemExit(f"{rva:x} did not return")
        buf = bytes(uc.mem_read(BUF, ONE * COUNT))
        return n, digest(buf), uc.reg_read(R.UC_X86_REG_XMM0), buf


def arguments(shape: Any, shift: int = 0) -> list[int]:
    return [48 if s else BUF + k * ONE + shift for k, s in enumerate(shape)]


def xmm(k: int, start: float) -> int:
    return struct.unpack("<I", struct.pack("<f", start + k / 8))[0]


def _call(pick: Any) -> Any:
    return globals()["measure"](pick)


def main(recomp: str, dll: str, i08: str, candidates: str, out_dir: str) -> None:
    sys.path.insert(0, recomp)
    y0pe: Any = importlib.import_module("y0pe")
    liftfn: Any = importlib.import_module("liftfn")
    out = pathlib.Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    img = y0pe.Image(dll, base=IMAGE)
    image = bytes(img.mem) + bytes(-len(img.mem) % 0x4000)
    fills = {k: fill(k) for k in KINDS}
    closures = {c["rva"]: c["closure"] for c in json.loads(pathlib.Path(candidates).read_text())}
    global measure  # ty: ignore[unresolved-global]
    ref = Reference(image, fills)

    def measure(pick: Any) -> Any:
        rva, name, kind, shape = pick
        n1, *_ = ref.run(rva, kind, shape, 1, True)
        n2, *_ = ref.run(rva, kind, shape, 2, True)
        calls = max(1, round(TARGET / max(1, n2["insns"] - n1["insns"])))
        _, h, x0, buf = ref.run(rva, kind, shape, calls, False)
        bad = sum(map(math.isnan, (v for v in struct.unpack(f"<{len(buf) // 4}f", buf)))) if kind == "floats" else 0
        fact = {"name": name, "rva": hex(rva), "functions": len(closures[rva]), "calls": calls, "first": n1,
                "second_insns": n2["insns"] - n1["insns"], "nan_after": bad}
        row = struct.pack("<32s11Qff", name.encode(), rva, *(48 if s else BUF + k * ONE for k, s in enumerate(shape)),
                          KINDS.index(kind), calls, h, x0 & (2**64 - 1), x0 >> 64, fact["second_insns"], 0.5, 0)
        return fact, row

    with multiprocessing.get_context("fork").Pool(7) as pool:
        done = pool.map(_call, PICKS, chunksize=1)
    facts, rows = [f for f, _ in done], [r for _, r in done]
    for f in facts:
        print(f, flush=True)
    text = next(s for s in img.sections if s[0] == ".text")
    head = struct.pack("<11Q", 0x3042455354533048, len(rows), IMAGE, len(image), text[1], text[2], BUF, ONE * COUNT,
                       STACK, STACK_SIZE, SP)
    (out / "cases.bin").write_bytes(head + b"".join(rows) + b"".join(fills[k] for k in KINDS) + image)

    # decanter: once with its own stack rule, once with the proven one.
    funcs = {f["start"]: f for f in img.functions()[0]}
    need = sorted({r for p in PICKS for r in closures[p[0]]})
    known = set(funcs)
    safe = private_stack.install(liftfn)(img)
    stock = liftfn.FnLifter(img)
    stock.abi_flags = stock.abi_calls = True
    handlers = {r: {**f, "unwind": {**f["unwind"], "flags": f["unwind"]["flags"] | 1}} for r, f in funcs.items()}
    saves: dict[str, int] = {}
    for label, lifter in (("stock", stock), ("handlers", stock), ("safe", safe)):
        if label == "safe":
            registers.install(liftfn)
        parts = ['#include "y0ctx.h"\n#include "y0rt.h"\n#include "y0eh.h"\n']
        parts += [f"static void f_{r:x}(y0_ctx*);\n" for r in need]
        if label == "safe":
            parts += [f"static NONE uint64_t g_{r:x}(y0_ctx* restrict c,{registers.PARAMETERS});\n" for r in need]
        bodies: dict[str, str] = {}
        for r in need:
            src, gaps, _ = lifter.lift_function((handlers if label == "handlers" else funcs)[r], known_starts=known)
            if gaps:
                raise SystemExit(f"{label}: {r:x} has unconverted instructions {gaps}")
            bodies[f"{r:x}"] = "static " + src + "\n"
        if label == "safe":
            bodies, saves = dead_saves.clean(bodies)
        parts += bodies.values()
        parts.append("#include \"table.h\"\nTABLE(y0_ctx) = {" + ",".join(f"f_{p[0]:x}" for p in PICKS) + "};\n")
        (out / f"dec_{label}.c").write_text("".join(parts))
    if registers.stats["not_direct"]:
        raise SystemExit(f"a function kept the old call form: {registers.stats}")
    print("private stack rule:", safe.stats, "flags:", registers.stats, "register saves:", saves)

    bodies: dict[int, str] = {}
    wanted = {f"{r:x}": r for r in need}
    for path in glob.glob(f"{i08}/f_*.c"):
        for m in re.finditer(r"^void f_([0-9a-f]+)\(ctx_t \*restrict c\)\n\{.*?^\}$", pathlib.Path(path).read_text(), re.MULTILINE | re.DOTALL):
            if m[1] in wanted:
                bodies[wanted[m[1]]] = re.sub(r'^#line .*\n', "", m[0], flags=re.MULTILINE)
    missing = set(need) - set(bodies)
    if missing:
        raise SystemExit(f"Installation 08 output lacks {[hex(m) for m in missing]}")
    (out / "i08.c").write_text(
        '#include "i08rt.h"\n#define i08_image ' + hex(IMAGE) + "ull\n" + "".join(f"static void f_{r:x}(ctx_t *restrict c);\n" for r in need)
        + "\n".join("static " + bodies[r] for r in need) + '\n#include "table.h"\nTABLE(ctx_t) = {'
        + ",".join(f"(void (*)(ctx_t *))f_{p[0]:x}" for p in PICKS) + "};\n")
    (out / "facts.json").write_text(json.dumps({"cases": facts, "private_stack": safe.stats}, indent=1))


if __name__ == "__main__":
    main(*sys.argv[1:])
