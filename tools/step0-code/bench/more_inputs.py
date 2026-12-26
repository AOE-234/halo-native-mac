"""Many more inputs for the 14 timed functions, and a comparison that knows about "not a number" (NaN).

usage: more_inputs.py make DECANTER_RECOMP DLL OUT_DIR
       more_inputs.py judge OUT_DIR RESULT.csv WRONG.bin [TRANSLATOR.csv ...]

make: every kind of data, every mix of pointers and numbers in the four arguments, eight starting places and float registers. An input stays when
the original Intel code (in Unicorn) finishes three calls without a fault and no input before it gave the same result. The 14 timed inputs come first.
judge: a result equal bit for bit is "same". Otherwise every 4-byte word that differs is looked at: it is let through only
if both sides hold a quiet NaN there (as a float, or as the top half of a double whose other half is equal). Anything else is wrong.
"""
import collections
import importlib
import multiprocessing
import pathlib
import pickle
import struct
import sys
import zlib
from typing import Any

# where in each buffer the pointers start, and the first float register
VARIANTS = ((0, 0.5), (0x1230, -3.0), (0x2460, 100.25), (0x10, 1e-5), (0x3690, 1e6), (0x4440, -0.75), (0x5000, 7.0), (0x6AB0, float("inf")))
CALLS = 3
RECORD = struct.Struct("<Q48s16s")


def _call(job: Any) -> Any:
    return globals()["one"](job)


def make(recomp: str, dll: str, out_dir: str) -> None:
    sys.path.insert(0, recomp)
    y0pe: Any = importlib.import_module("y0pe")
    mc: Any = importlib.import_module("make_cases")
    img = y0pe.Image(dll, base=mc.IMAGE)
    image = bytes(img.mem) + bytes(-len(img.mem) % 0x4000)
    text = next(s for s in img.sections if s[0] == ".text")
    fills = {k: mc.fill(k) for k in mc.KINDS}
    ref = mc.Reference(image, fills)
    global one  # ty: ignore[unresolved-global]

    def one(job: Any) -> Any:
        (rva, name, _, _), kind, shape, (shift, start) = job
        try:
            _, h, x0, buf = ref.run(rva, kind, shape, CALLS, False, shift, start, (text[1], text[2]))
        except (mc.U.UcError, SystemExit):  # a fault, or not finished within the limit
            return None
        row = struct.pack("<32s11Qff", name.encode(), rva, *mc.arguments(shape, shift), mc.KINDS.index(kind), CALLS, h, x0 & (2**64 - 1), x0 >> 64, 1, start, 0)
        return row, {"name": name, "kind": kind, "shape": shape, "shift": shift, "start": start, "xmm0": x0.to_bytes(16, "little"), "memory": zlib.compress(buf, 1)}

    timed = [(p, p[2], p[3], VARIANTS[0]) for p in mc.PICKS]
    shapes = [tuple(m >> b & 1 for b in range(4)) for m in range(16)]
    jobs = timed + [j for j in ((p, k, s, v) for p in mc.PICKS for k in mc.KINDS for s in shapes for v in VARIANTS) if j not in timed]
    with multiprocessing.get_context("fork").Pool(8) as pool:
        done = pool.map(_call, jobs, chunksize=4)
    two_nans(mc.U)
    if None in done[:len(timed)]:
        raise SystemExit("one of the timed inputs did not finish")
    finished = [d for d in done if d]
    kept, distinct = [], set()
    for n, d in enumerate(finished):  # one input for each different result; the timed ones always
        key = (d[1]["name"], d[1]["xmm0"], d[1]["memory"])
        if n < len(timed) or key not in distinct:
            kept.append(d)
        distinct.add(key)
    out = pathlib.Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    head = struct.pack("<11Q", 0x3042455354533048, len(kept), mc.IMAGE, len(image), text[1], text[2], mc.BUF, mc.ONE * mc.COUNT,
                       mc.STACK, mc.STACK_SIZE, mc.SP)
    (out / "cases.bin").write_bytes(head + b"".join(r for r, _ in kept) + b"".join(fills[k] for k in mc.KINDS) + image)
    (out / "expected.pickle").write_bytes(pickle.dumps([e for _, e in kept]))
    print(f"{len(jobs)} tried, {len(finished)} finish, {len(kept)} kept with a different result each:",
          dict(collections.Counter(e["name"] for _, e in kept)))


def two_nans(u: Any) -> None:
    """When two NaNs meet, Intel's manual says the first operand's is kept. Prints what Unicorn does instead."""
    x: Any = importlib.import_module("unicorn.x86_const")
    for name, code in (("mulps", b"\x0f\x59\xc1"), ("addps", b"\x0f\x58\xc1"), ("addss", b"\xf3\x0f\x58\xc1")):
        for a, b in ((0x7FC00001, 0xFFC00002), (0xFFC00000, 0xFFC138C3), (0xFFC138C3, 0xFFC00000)):
            uc = u.Uc(u.UC_ARCH_X86, u.UC_MODE_64)
            uc.mem_map(0x1000, 0x1000)
            uc.mem_write(0x1000, code)
            uc.reg_write(x.UC_X86_REG_XMM0, a)
            uc.reg_write(x.UC_X86_REG_XMM1, b)
            uc.emu_start(0x1000, 0x1000 + len(code))
            got = uc.reg_read(x.UC_X86_REG_XMM0) & 0xFFFFFFFF
            print(f"Unicorn, {name} of {a:08x} and {b:08x}: {got:08x}, Intel: {a:08x}", "" if got == a else "<- Unicorn differs")


def quiet(word: int) -> bool:
    return word & 0x7FC00000 == 0x7FC00000


def compare(got: bytes, want: bytes) -> tuple[int, set[tuple[str, str]], int]:
    """Words that differ only in which quiet NaN they hold, those pairs, and words that really differ."""
    a, b = (struct.unpack(f"<{len(x) // 4}I", x) for x in (got, want))
    nan, pairs, wrong = 0, set(), 0
    for x, y in zip(a, b):
        if x == y:
            continue
        if quiet(x) and quiet(y):
            nan += 1
            pairs.add((f"{x:08x}", f"{y:08x}"))
        else:
            wrong += 1
    return nan, pairs, wrong


def answers(path: str) -> tuple[collections.Counter[str], dict[tuple[str, int], str]]:
    lines = pathlib.Path(path).read_text().splitlines()
    if lines[-1] != "#done":
        raise SystemExit(f"{path} is incomplete")
    same = collections.Counter(x.split(",")[2] for x in lines if x.startswith("#same"))
    wrong = {}
    for x in lines:
        if x.startswith("#WRONG"):
            _, _, build, case, memory, xmm0 = x.split(",")
            wrong[build, int(case.split()[1])] = memory.split()[1] + " " + xmm0.split()[1]
    return same, wrong


def judge(folder: str, result: str, dump: str, *translators: str) -> None:
    expected = pickle.loads((pathlib.Path(folder) / "expected.pickle").read_bytes())
    same, wrong = answers(result)
    kept, seen, bad = pathlib.Path(dump).read_bytes() if pathlib.Path(dump).exists() else b"", set(), 0
    size = RECORD.size + len(zlib.decompress(expected[0]["memory"]))
    print(f"{len(expected)} inputs. Bit for bit the same, per build:", dict(same))
    other: dict[str, dict[tuple[str, int], str]] = {}
    for path in translators:
        ok, no = answers(path)
        print("translator:", dict(ok), "not the same:", len(no))
        other.update({b: {k: v for k, v in no.items() if k[0] == b} for b in {k[0] for k in no}})
    for at in range(0, len(kept), size):
        case, build, x0 = RECORD.unpack_from(kept, at)
        name, e = build.rstrip(b"\0").decode(), expected[case]
        nan, pairs, words = compare(x0 + kept[at + RECORD.size:at + size], e["xmm0"] + zlib.decompress(e["memory"]))
        seen.add((name, case))
        bad += words > 0
        agree = [b for b, no in other.items() if no.get((b, case)) == wrong[name, case]]
        print(f"{name}: case {case} {e['name']} {e['kind']} {e['shape']}+{e['shift']:x} from {e['start']}: {nan} words hold another quiet NaN {sorted(pairs)[:4]},"
              f" {words} really differ; same bits as: {agree}")
    if seen != set(wrong):
        raise SystemExit("some differing results were not kept, so they cannot be judged")
    print(f"{len(seen)} results differ in NaN bits, {bad} really wrong")
    if bad:
        raise SystemExit(1)


if __name__ == "__main__":
    {"make": make, "judge": judge}[sys.argv[1]](*sys.argv[2:])
