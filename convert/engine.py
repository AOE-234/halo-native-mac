"""Converts whole Windows engines to C. See README.md.

  engine.py --out FOLDER [--hooks FILE.toml] [--rule DLL:NAME=RVA:BYTES] [--coop RULES] [--jobs N] DLL[=SLOT] [DLL[=SLOT] ...]

SLOT is the fixed place for the image (crates/hn-abi/src/memory.rs); without it, the place in the list counts. Every image
gets a folder with its C, image.c (the table hn-image reads) and manifest.json. The build ends with exit code 1 and the
addresses when anything is not converted, and nothing depends on the number of processes.
"""
import argparse
import collections
import dataclasses
import json
import multiprocessing
import pathlib
import pickle
import re
import shutil
import struct
import sys
import time
from typing import Any

import coop
import eh
import facts
import frames
import hooks
import image
import liveness
import registers
import slots
import waits
from capstone import x86_const as X

SHARD = 9000  # instructions in one C file
USED = re.compile(r"\b([gf])_([0-9a-f]+)\b")
IMPORT = re.compile(r"\by0_import_(\d+)\b")
IMP_CACHE = re.compile(r"\by0_imp_([0-9a-f]+)\b")
DIRECT_TABLE = re.compile(r"\by0_direct_([a-z0-9_]+)\[")


def c_name(img: Any) -> str:
    return re.sub(r"[^a-z0-9]", "_", img.name.removesuffix(".dll"))


@dataclasses.dataclass
class Job:
    img: Any
    lifter: frames.FrameLifter
    out: pathlib.Path
    engine: liveness.Engine | None = None
    outside: set[int] = dataclasses.field(default_factory=set)  # functions whose address is known somewhere
    shards: list[tuple[str, list[int]]] = dataclasses.field(default_factory=list)


JOB: Job  # set before each round of processes is started, so that they inherit it


def spread(work: Any, items: list[Any], jobs: int, size: int = 1) -> list[Any]:
    if jobs == 1:
        return [work(x) for x in items]
    with multiprocessing.get_context("fork").Pool(jobs) as pool:
        return pool.map(work, items, chunksize=size)


# --- which functions are there? ---
def visit(rva: int) -> tuple[int, int, list[int], list[int], list[int], list[int], int]:
    """Instructions, direct targets, code addresses it takes, and jumps and bytes that could not be followed."""
    lf, base = JOB.lifter, JOB.img.base
    code = lf.code_of(rva)
    targets, taken = set(code.outside), set()
    for i in code.by.values():
        if i.mnemonic == "call" and i.operands[0].type == X.X86_OP_IMM:
            targets.add(i.operands[0].imm)
        elif i.mnemonic == "lea" and i.operands[1].mem.base == X.X86_REG_RIP:
            taken.add(i.address + i.size + i.operands[1].mem.disp)
    bad = [a - base for a in (*code.untraced, *code.undecoded)]
    computed = sum(1 for a in code.cases)
    return rva, len(code.by), sorted(t - base for t in targets), sorted(t - base for t in taken if JOB.img.in_text(t)), \
        [a - base for a in code.untraced], bad, computed


def pointers(img: Any) -> set[int]:
    """Code addresses in the data, by the file's own list of addresses, and the ways in that the file names."""
    out = {img.pe.OPTIONAL_HEADER.AddressOfEntryPoint} - {0}
    for e in getattr(getattr(img.pe, "DIRECTORY_ENTRY_EXPORT", None), "symbols", []):
        if not e.forwarder and img.in_text(img.base + e.address):
            out.add(e.address)
    for blk in getattr(img.pe, "DIRECTORY_ENTRY_BASERELOC", []):
        for e in blk.entries:
            if e.type == 10 and img.in_text(v := struct.unpack_from("<Q", img.mem, e.rva)[0]):
                out.add(v - img.base)
    return out


def discover(job: Job, jobs: int) -> tuple[dict[int, int], dict[str, Any]]:
    """Instructions of every function, and what was seen on the way. Functions without unwind data are found by following
    calls and jumps from the listed ones, and by code addresses in data and in lea; the last two are only taken when all of
    their code can be read, and the ones left out are named in the manifest."""
    img, lf = job.img, job.lifter
    listed = sorted(lf.by_start.keys() | lf.eh.code)
    spans = sorted((b, e) for f in lf.by_start.values() for b, e in ((f["start"], f["end"]), *f["chunks"]))
    inner = {}
    job.outside = pointers(img) | lf.eh.code

    def inside(rva: int) -> bool:
        import bisect
        k = bisect.bisect_right(spans, (rva, 1 << 60)) - 1
        return k >= 0 and rva < spans[k][1]

    size: dict[int, int] = {}
    maybe = job.outside - lf.known
    sure = set(listed)
    left_out: dict[int, str] = {}
    untraced: list[int] = []
    computed: dict[int, int] = {}
    todo = listed
    while todo:
        found = spread(visit, todo, jobs, 16)
        new: set[int] = set()
        for rva, n, targets, taken, lost, bad, jumps in found:
            if bad and rva not in sure:
                left_out[rva] = f"not code: {bad[0]:#x} cannot be read" if bad[0] not in lost else f"jump at {bad[0]:#x} cannot be followed"
                lf.known.discard(rva)
                continue
            if bad:
                raise SystemExit(f"{img.name}: {rva:#x}: cannot follow or read {[hex(b) for b in bad]}")
            untraced += lost
            size[rva], computed[rva] = n, jumps
            new |= {t for t in targets if t not in size}
            sure |= set(targets)
            job.outside |= set(taken)
            maybe |= set(taken) - lf.known
        for t in sorted(maybe):
            if inside(t) and t not in sure:
                inner[t] = True  # a place where a handler goes on, or a table: only convert/eh.py enters there
            elif t not in left_out:
                new.add(t)
        maybe = set()
        for t in new:
            if not img.in_text(img.base + t):
                raise SystemExit(f"{img.name}: code goes to {t:#x}, which is not code")
        todo = sorted(t for t in new if t not in size)
        lf.known |= set(todo)
    # A function without unwind data ends where another begins, and more of those are known now.
    again = [r for r in size if r not in lf.by_start]
    for rva, n, targets, _, lost, bad, jumps in spread(visit, again, jobs, 16):
        if bad or any(t not in lf.known for t in targets):
            raise SystemExit(f"{img.name}: {rva:#x} changed when all functions were known: {bad} {[hex(t) for t in targets if t not in lf.known]}")
        size[rva], computed[rva] = n, jumps
    return size, {"computed_jumps": sum(computed.values()), "untraced_jumps": untraced, "code_addresses_inside_functions": sorted(inner),
                  "left_out": {hex(k): v for k, v in sorted(left_out.items())}}


# --- the three rounds ---
def look(rva: int) -> tuple[int, facts.Facts]:
    return rva, facts.look(JOB.lifter.code_of(rva), JOB.lifter, escapes=False)


def names_of(lf: Any, rva: int) -> str:
    return lf.name(rva + (hooks.ORIGINAL if rva in lf.hooks.functions else coop.STOCK if rva in lf.twins else 0))


def handler_of(lf: frames.FrameLifter, rva: int) -> tuple[eh.Function, int, int] | None:
    f = lf.eh.functions.get(rva)
    return (f, rva, lf.img.base) if f else None


def draft_one(lf: frames.FrameLifter, rva: int, block: bool = False, name: str = "") -> tuple[str, list[str], Any, set[int], liveness.Shape, list[Any]]:
    code, name = lf.code_of(rva), name or names_of(lf, rva)
    handler = handler_of(lf, rva)
    lines, gaps = lf.body(name, code)
    direct = not block and not lf.fact(lf.img.base + rva).custom and registers.can_be_direct(lines)
    if handler and not direct:
        raise SystemExit(f"{lf.img.name}: {rva:#x} handles exceptions and needs the whole register block, which eh.py cannot do")
    plan = lf.plan(code, bool(handler or lf.handler(rva)) or lf.calls_setjmp(code)) if direct else None
    if plan:
        try:
            lines, gaps = lf.body(name, code, plan)
        except slots.NotLocal:
            plan = None
    lines = [y for x in lines for y in x.split("\n")]
    if handler:
        lines = eh.marked(lines, handler[0], lf.img.base)
    heads = waits.waiting(code, lf.lift.gpr, X)
    return name, lines, plan, heads, liveness.shape(lines, direct, registers.changed_vectors(lines), not handler), gaps


def forms(lf: frames.FrameLifter, rva: int, note: Any = None) -> tuple[list[Any], list[tuple[str, liveness.Shape]]]:
    """Every C function that one function becomes, for text_of(): itself, its form for large groups (coop.py), and the way in
    that chooses between them or goes through a hook. note(lifter, plan, heads, shape, lines, gaps) sees the first two."""
    kept: list[Any] = []
    shapes: list[tuple[str, liveness.Shape]] = []
    twin, n, plain, large = lf.twins.get(rva), lf.hooks.functions.get(rva), lf.name(rva), lf.name(rva + coop.LARGE)
    for by, called in ((lf, names_of(lf, rva)), *([(twin, large)] if twin else [])):
        name, lines, plan, heads, shape, gaps = draft_one(by, rva, name=called)
        kept.append((name, lines, plan, heads, handler_of(lf, rva)))
        shapes.append(("f_" + name, shape))
        if note:
            note(by, plan, heads, shape, lines, gaps)
    if twin or n is not None:
        way_in = coop.beginning(plain, names_of(lf, rva), large, twin.ask) if twin else [f"void f_{plain}(y0_ctx* c){{", f"y0_hook_{n}(c,f_{names_of(lf, rva)});return;", "}"]
        kept.append((plain, way_in, None, set()))
        shapes.append(("f_" + plain, liveness.shape(way_in, bool(twin), 0)))
    return kept, shapes


def draft(k: int) -> tuple[list[tuple[str, liveness.Shape]], list[Any], collections.Counter[str], list[int]]:
    lf, count = JOB.lifter, collections.Counter[str]()
    shapes, keep, gaps, flags = [], [], [], []

    def note(by: Any, plan: Any, heads: set[int], shape: liveness.Shape, lines: list[str], missing: list[Any]) -> None:
        gaps.extend(missing)
        if by.flags_wanted or by.flags_after_call:
            flags.append(rva)
        if by is lf:  # the counts are of the file as it is
            count["registers_as_arguments"] += shape.direct
            count["frames_in_variables"] += plan is not None
            count["wait_loops"] += len(heads)
            count["pauses"] += lines.count("WAIT_AGAIN;")

    for rva in JOB.shards[k][1]:
        kept, more = forms(lf, rva, note)
        keep += kept
        shapes += more
    (JOB.out / f"{JOB.shards[k][0]}.draft").write_bytes(pickle.dumps(keep))
    return shapes, gaps, count, flags


def text_of(engine: liveness.Engine, name: str, lines: list[str], plan: Any, heads: set[int], handler: tuple[eh.Function, int, int] | None = None) -> str:
    if engine.shapes["f_" + name].direct:
        return registers.direct(name, lines, heads, plan, engine, handler)
    return registers.plain(name, lines, heads)


def text_of_one(lf: frames.FrameLifter, rva: int) -> str:
    """One function alone, for the tests."""
    name, lines, plan, heads, shape, _ = draft_one(lf, rva)
    return text_of(liveness.Engine({"f_" + name: shape}, set()), name, lines, plan, heads, handler_of(lf, rva))


def shard_text(parts: list[str], lf: Any, cxx: bool = False) -> str:
    body = "".join(parts)
    used = sorted(set(USED.findall(body)), key=lambda u: (u[0], int(u[1], 16)))
    head = ['#include "converted_eh.h"\nextern "C" {\n' if cxx else '#include "converted.h"\n']
    head += [f"void {rule}(hn_guest_ctx*,hn_guest_fn*);\nY0I void y0_hook_{n}(y0_ctx* c,void(*original)(y0_ctx*)){{{rule}((hn_guest_ctx*)c,(hn_guest_fn*)original);}}\n"
             for n, rule in lf.hooks.rules.items() if f"y0_hook_{n}(" in body]
    head += [f"uint8_t {ask}(void);\n" for ask in coop.QUESTIONS if f"{ask}()" in body]
    # The two forms of coop.py are private to the file, which also has the way in: outside there is one function, as before.
    head += [("static " if int(n, 16) >= coop.STOCK else "") + (f"void f_{n}(y0_ctx*);\n" if kind == "f" else f"y0_converted g_{n};\n") for kind, n in used]
    head += [f"extern y0_converted *const y0_direct_{name}[];\n" for name in sorted(set(DIRECT_TABLE.findall(body)))]
    slot_of = {n: a for a, n in lf.hooks.imports.items()}
    head += [f"static void y0_import_{n}(y0_ctx* c){{y0_dispatch(c,Y0_LD(uint64_t,0x{slot_of[int(n)]:x}ULL));}}\n" for n in sorted(set(IMPORT.findall(body)))]
    head += [
        # Import slots are filled once in Loader::load_checked and never change; release on va publishes fn to off-turn threads.
        f"Y0I void y0_imp_{rva}(y0_ctx* c){{static struct{{uint64_t va;void(*fn)(y0_ctx*);}} _ic;"
        f"uint64_t _ct=Y0_LD(uint64_t,0x{lf.img.base + int(rva, 16):x}ULL);"
        f"if(__builtin_expect(_ct&&__atomic_load_n(&_ic.va,__ATOMIC_ACQUIRE)==_ct,1)){{__atomic_load_n(&_ic.fn,__ATOMIC_RELAXED)(c);return;}}"
        f"void(*_f)(y0_ctx*)=hn_guest_function(_ct);"
        f"if(_f){{__atomic_store_n(&_ic.fn,_f,__ATOMIC_RELAXED);__atomic_store_n(&_ic.va,_ct,__ATOMIC_RELEASE);_f(c);return;}}y0_dispatch(c,_ct);}}\n"
        for rva in sorted(set(IMP_CACHE.findall(body)), key=lambda x: int(x, 16))
    ]
    return "".join(head) + body + ("}\n" if cxx else "")


def finish(k: int) -> int:
    name = JOB.shards[k][0]
    kept = JOB.out / f"{name}.draft"
    cxx = name.startswith("handlers")
    text = shard_text([text_of(JOB.engine, *d) for d in pickle.loads(kept.read_bytes())], JOB.lifter, cxx)  # ty: ignore[invalid-argument-type]
    kept.unlink()
    (JOB.out / f"{name}.{'cc' if cxx else 'c'}").write_text(text)
    return len(text)


def divide(lf: frames.FrameLifter, size: dict[int, int]) -> list[tuple[str, list[int]]]:
    out: list[tuple[str, list[int]]] = []
    for kind, wanted in (("code", False), ("handlers", True)):  # eh.py makes C++ of these
        part: list[int] = []
        total = n = 0
        for rva in [r for r in sorted(size) if (r in lf.eh.functions) == wanted]:
            if part and total + size[rva] > SHARD:
                out.append((f"{kind}_{n:03}", part))
                part, total, n = [], 0, n + 1
            part.append(rva)
            total += size[rva]
        if part:
            out.append((f"{kind}_{n:03}", part))
    return out


def table(lf: Any, size: dict[int, int], engine: liveness.Engine | None = None) -> str:
    img = lf.img
    rows = sorted(size)
    cname = c_name(img)
    direct_ok: list[bool] = []
    for r in rows:
        nm = lf.name(r)
        ok = (
            engine is not None
            and engine.shapes["f_" + nm].direct
            and not lf.facts[r].custom
            and not lf.facts[r].inherits
            and r not in lf.hooks.functions
            and (engine.leave["f_" + nm] & liveness.HIGH) == liveness.HIGH
            and not (liveness.seen(engine.entry["f_" + nm]) & (0b11 << 10))
        )
        direct_ok.append(ok)
    return "".join([
        '#include "converted.h"\n',
        *(f"void f_{lf.name(r)}(y0_ctx*);\n" for r in rows),
        *(f"y0_converted g_{lf.name(r)};\n" for r, ok in zip(rows, direct_ok, strict=True) if ok),
        f"y0_converted *const y0_direct_{cname}[{len(rows)}] = {{\n",
        *(f"g_{lf.name(r)},\n" if ok else "(y0_converted*)0,\n" for r, ok in zip(rows, direct_ok, strict=True)),
        "};\n",
        f"static const hn_converted_function functions[{len(rows)}] = {{\n",
        *(f"{{0x{r:x},0,(hn_guest_fn*)f_{lf.name(r)}}},\n" for r in rows),
        "};\n",
        f"const hn_converted_image hn_converted_{cname} = {{\n",
        f'"{img.name}", {{{",".join(f"0x{b:02x}" for b in bytes.fromhex(img.sha256))}}},\n',
        f"0x{img.base:x}ULL, 0x{img.preferred:x}ULL, 0x{img.size:x}, 0x{img.pe.OPTIONAL_HEADER.AddressOfEntryPoint:x}, functions, {len(rows)}}};\n",
    ])


def convert(dll: str, slot: int, out: pathlib.Path, hook_files: list[pathlib.Path], jobs: int, rules: tuple[str, ...] = (), group: pathlib.Path | None = None) -> dict[str, Any]:
    global JOB
    began = time.monotonic()
    img = image.Image(dll, slot)
    changes = coop.rules_for(group, img) if group else []  # first, because a wrong file is not worth the minutes
    lf = frames.FrameLifter(img)
    where = out / img.name.removesuffix(".dll")
    shutil.rmtree(where, ignore_errors=True)
    where.mkdir(parents=True)
    lf.eh = eh.survey(lf)
    JOB = Job(img, lf, where)
    size, seen = discover(JOB, jobs)
    for file in hook_files:
        if hooks.wanted(file) == img.name:
            lf.hooks = hooks.read(file, img, lf.known)
    for rule in rules:
        if rule.split(":")[0].lower() == img.name:
            hooks.rule(rule.partition(":")[2], img, lf.known, lf.hooks)
    lf.twins = coop.twins(changes, lf)
    order = sorted(size)
    lf.facts = facts.finish(dict(spread(look, order, jobs, 32)), hooked=lf.hooks.functions)
    lf.unknown_area = max((f.area for f in lf.facts.values() if f.area is not None), default=facts.HOME)
    coop.agree(lf)
    JOB.shards = divide(lf, size)
    numbers = list(range(len(JOB.shards)))
    done = spread(draft, numbers, jobs)
    gaps = [g for d in done for g in d[1]]
    flags = [r for d in done for r in d[3]]
    if flags:
        raise SystemExit(f"{img.name}: these count on a status flag across a call: {[hex(r) for r in flags]}")
    if gaps:
        raise SystemExit(f"{img.name}: {len(gaps)} instructions not converted: " + ", ".join(f"{a:#x} {m} ({why})" for a, m, why in gaps[:20]))
    shapes = {n: s for d in done for n, s in d[0]}
    called = {node[3] for s in shapes.values() for node in s.nodes if node[3]}
    JOB.engine = liveness.Engine(shapes, called - {"f_" + lf.name(r) for r in JOB.outside})
    JOB.engine.settle()
    JOB.engine.direct_slot = (getattr(img, "slot", img.name_off // image.IMAGE_SLOT), img.base, c_name(img))
    written = sum(spread(finish, numbers, jobs))
    (where / "image.c").write_text(table(lf, size, JOB.engine))
    count = sum((d[2] for d in done), collections.Counter[str]())
    custom = sorted(r for r, f in lf.facts.items() if f.custom)
    report = {
        "image": img.name, "sha256": img.sha256, "base": hex(img.base), "listed_functions": len(lf.by_start), "functions": len(size),
        "instructions": sum(size.values()), "unconverted": len(gaps), **{k: count[k] for k in sorted(count)}, "bytes_of_c": written, "files": len(numbers) + 1,
        "hooks": lf.hooks.count(), "coop_rules": [hex(r.rva) for r in changes], "own_calling_rules": [hex(r) for r in custom], "argument_space": lf.unknown_area,
        "exceptions": lf.eh.count(), "handlers": {hex(r): hex(h) for r in order if (h := lf.handler(r))},
        "calls_setjmp": [hex(r) for r in order if r in lf.by_start and lf.calls_setjmp(lf.code_of(r))] if any(n in lf_setjmp() for _, n in img.imports.values()) else [],
        **{k: [hex(x) for x in v] if isinstance(v, list) else v for k, v in seen.items()}}
    (where / "manifest.json").write_text(json.dumps(report, indent=1) + "\n")
    short = {k: v if isinstance(v, (int, str)) or k == "exceptions" else len(v) for k, v in report.items() if k != "sha256"}
    print(json.dumps(short), f"{time.monotonic() - began:.1f} s", flush=True)
    return report


def lf_setjmp() -> frozenset[str]:
    import liftfn
    return liftfn.SETJMP


def main() -> None:
    p = argparse.ArgumentParser(description="Converts Windows engines to C.")
    p.add_argument("--out", type=pathlib.Path, required=True)
    p.add_argument("--hooks", type=pathlib.Path, action="append", default=[])
    p.add_argument("--rule", action="append", default=[])
    p.add_argument("--coop", type=pathlib.Path)
    p.add_argument("--jobs", type=int, default=8)
    p.add_argument("dll", nargs="+")
    a = p.parse_args()
    for n, d in enumerate(a.dll):
        path, _, slot = d.rpartition("=") if re.search(r"=\d+$", d) else (d, "", str(n))
        convert(path, int(slot), a.out, a.hooks, a.jobs, tuple(a.rule), a.coop)


if __name__ == "__main__":
    sys.setrecursionlimit(10000)
    main()
