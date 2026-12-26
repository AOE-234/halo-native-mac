"""Finds every instruction form a set of Windows DLLs can reach, and cuts out real examples to test.

A form is the instruction's name and prefixes, plus everything about its operands that can take a
converter down another path: kind, size, shape of the address, registers used twice, and the
constant itself where it selects what the instruction does.
"""

import bisect
import collections
import json
import multiprocessing
import struct
from pathlib import Path
from typing import Any

from . import intel
from .reference import C, X, pefile

JOBS = 8
LONGEST = 0x4000  # how far a function without a .pdata entry is followed at most
CHOOSES = {"shufps", "shufpd", "pshufd", "pshuflw", "pshufhw", "blendps", "blendpd", "pblendw", "palignr", "insertps", "extractps", "roundss", "roundsd", "roundps", "roundpd", "cmpss", "cmpsd", "cmpps", "cmppd", "dpps", "dppd", "psrldq", "pslldq", "pinsrw", "pextrw", "pinsrd", "pextrd", "pinsrb", "pextrb", "pinsrq", "pextrq", "mpsadbw", "psraw", "psrad", "psrlw", "psrld", "psrlq", "psllw", "pslld", "psllq"}
CHOOSES |= intel.SHIFTS | intel.ROTATES | intel.DOUBLE | {"bt", "bts", "btr", "btc", "enter", "ret"}
HIGH = {"ah", "bh", "ch", "dh"}
PRIVILEGED = {"in", "out", "insb", "insw", "insd", "outsb", "outsw", "outsd", "iretd", "iretq", "iret", "retf", "retfq", "hlt", "cli", "sti", "int1", "into"}
JUMPS = {"jmp", "loop", "loope", "loopne", "jrcxz", "jecxz"}


def is_jump(name: str) -> bool:
    return name in JUMPS or name[0] == "j"


def whole(name: str) -> str:
    """rax for eax, ax, al and ah; zmm-style names lose nothing."""
    if name[0] in "xyz" and name[1:3] == "mm":
        return "v" + name[3:]
    if name in HIGH or name in ("al", "bl", "cl", "dl"):
        return f"r{name[0]}x"
    if name[0] == "r" and name[1].isdigit():
        return name.rstrip("dwb")
    core = name.lstrip("re") if name not in ("r", "e") else name
    core = core.removesuffix("l") if core in ("sil", "dil", "bpl", "spl") else core
    return "r" + core


def key_of(i: Any, inside: bool) -> str:
    """The form's name. inside: a direct jump that stays in its own function."""
    m = i.mnemonic.removeprefix("bnd ").removeprefix("notrack ")
    if m == "repz ret":
        m = "ret"
    if m[0] == "v" or m.removeprefix("v") in CHOOSES:
        choosing = True
    else:
        choosing = intel.plain(m) in CHOOSES
    parts, seen = [], []
    for op in i.operands:
        if op.type == X.X86_OP_REG:
            n = i.reg_name(op.reg)
            w = whole(n)
            kind = "high" if n in HIGH else "rsp" if w == "rsp" else n.rstrip("0123456789") if w[0] == "v" else "r"
            if n == "cl" and intel.counted(m):
                kind = "cl"
            parts.append(f"{kind}{op.size * 8 if kind in ('r', 'rsp') else ''}{'=' if w in seen else ''}")
            seen.append(w)
        elif op.type == X.X86_OP_IMM:
            if is_jump(m) or m == "call":
                parts.append("near" if inside else "away")
            elif choosing:
                parts.append(f"#{op.imm & 0xFFFF:x}")
            else:
                parts.append(f"imm{i.encoding.imm_size * 8}{'-' if op.imm < 0 else ''}")
        else:
            q = op.mem
            shape = []
            if q.segment in (X.X86_REG_GS, X.X86_REG_FS):
                shape.append("gs")
            for r in (q.base, q.index):
                if r:
                    n = i.reg_name(r)
                    w = whole(n) if n not in ("rip", "eip") else n
                    label = {"rip": "rip", "rsp": "rsp"}.get(w, "r" if n[0] == "r" else "r32")
                    shape.append(label + ("=" if w in seen else "") + (f"*{q.scale}" if r == q.index and not (r == q.base and len(shape) == 0) else ""))
                    seen.append(w)
            if q.disp or not shape:
                shape.append(f"d{i.encoding.disp_size * 8}{'-' if q.disp < 0 else ''}")
            parts.append(f"m{op.size * 8}[{'+'.join(shape)}]")
    return f"{m} {', '.join(parts)}".strip()


Ranges = list[tuple[int, int]]


def within(ranges: Ranges, t: int) -> bool:
    return any(a <= t < b for a, b in ranges)


def table_targets(mem: Any, i: Any, ranges: Ranges) -> list[int]:
    """Visual Studio's jump tables: 4-byte places, read with a scaled index and the table's own place as offset."""
    out: list[int] = []
    for op in i.operands:
        if op.type == X.X86_OP_MEM and op.mem.index and op.mem.scale == 4 and op.size == 4 and 0x1000 <= op.mem.disp < len(mem) - 4:
            at = op.mem.disp
            while at + 4 <= len(mem) and within(ranges, t := struct.unpack_from("<I", mem, at)[0]):
                out.append(t)
                at += 4
    return out


def walk(mem: Any, md: Any, entry: int, ranges: Ranges) -> tuple[dict[int, Any], set[int], int]:
    """Follows one function's code through all its pieces. Returns its instructions, the places it calls and jumps not followed.

    A straight run that ends in bytes no program may run is data after a call that never returns, so it
    is dropped back to that call.
    """
    seen: dict[int, Any] = {}
    calls: set[int] = set()
    todo, tables, blind = [entry], [], 0
    while todo:
        at = todo.pop()
        run: list[tuple[int, Any]] = []
        found: list[int] = []  # a run's jumps, calls and tables only count once it has ended well
        keep, called, listed = 0, set(), []
        good = True
        while within(ranges, at) and at not in seen:
            i = next(md.disasm(bytes(mem[at : at + 16]), at, 1), None)
            m = i.mnemonic.rsplit(" ", 1)[-1] if i and i.mnemonic.startswith(("bnd", "notrack", "repz ret")) else i.mnemonic if i else ""
            if i is None or intel.plain(m) in PRIVILEGED:
                good = False
                break
            run.append((at, i))
            direct = i.operands and i.operands[0].type == X.X86_OP_IMM
            listed += table_targets(mem, i, ranges)
            if m == "call":
                if direct:
                    called.add(i.operands[0].imm)
                keep = len(run)
                todo += found
                calls |= called
                tables += listed
                found, called, listed = [], set(), []
            elif is_jump(m):
                if direct:
                    to = i.operands[0].imm
                    if within(ranges, to):
                        found.append(to)
                    else:
                        called.add(to)
                elif tables or listed:
                    found += tables + listed
                elif i.operands[0].type == X.X86_OP_REG:
                    blind += 1
                if m == "jmp":
                    break
            elif m in ("ret", "ud2") or m in ("int3", "int") and i.bytes[-1] in (0xCC, 0x29):
                break
            at += i.size
        if good:
            todo += found
            calls |= called
            tables += listed
            keep = len(run)
        seen.update(run[:keep])
    return seen, calls, blind


_image: dict[str, Any] = {}


def _whole_functions(mem: Any, entries: list[tuple[int, int, int]]) -> list[tuple[int, Ranges]]:
    """(entry, pieces) of each function, by following the chain in its unwind data. A piece can be a jump table."""
    whole_of: dict[int, Ranges] = collections.defaultdict(list)
    for start, end, unwind in entries:
        root = start
        for _ in range(32):
            if not mem[unwind] >> 3 & 4:
                break
            root, _, unwind = struct.unpack_from("<3I", mem, unwind + 4 + 2 * (mem[unwind + 2] + 1 & ~1))
        whole_of[root].append((start, end))
    return [(root, sorted(set(r))) for root, r in whole_of.items()]


def load(path: str) -> dict[str, Any]:
    if path not in _image:
        pe = pefile.PE(path, fast_load=True)
        mem = bytearray(pe.OPTIONAL_HEADER.SizeOfImage)
        parts = []
        for s in pe.sections:
            data = s.get_data()[: s.Misc_VirtualSize or None]
            mem[s.VirtualAddress : s.VirtualAddress + len(data)] = data
            if s.Characteristics & 0x20000000:
                parts.append((s.VirtualAddress, s.VirtualAddress + max(s.Misc_VirtualSize, s.SizeOfRawData)))
        d = pe.OPTIONAL_HEADER.DATA_DIRECTORY[3]
        entries = [e for e in struct.iter_unpack("<3I", mem[d.VirtualAddress : d.VirtualAddress + d.Size // 12 * 12]) if e[0]]
        _image[path] = {"mem": bytes(mem), "entries": entries, "code": parts, "functions": _whole_functions(mem, entries), "starts": {e[0] for e in entries}}
    return _image[path]


def _gaps(mem: Any, md: Any, seen: dict[int, Any], low: int, high: int) -> set[str]:
    """Forms that only appear when bytes no path reaches are read as code. Almost all are tables and padding."""
    out, at = set(), low
    for a in [*sorted(seen), high]:
        while at < a:
            i = next(md.disasm(bytes(mem[at : min(at + 16, a)]), at, 1), None)
            if i and i.mnemonic not in ("nop", "int3"):
                out.add(key_of(i, True))
            at += i.size if i else 1
        if a < high:
            at = max(at, a + seen[a].size)
    return out


def _scan(job: tuple[str, list[tuple[int, Ranges]]]) -> tuple[str, dict, set[int], int, int, set[str]]:
    path, functions = job
    image = load(path)
    md = C.Cs(C.CS_ARCH_X86, C.CS_MODE_64)
    md.detail = True
    forms: dict[str, list] = {}
    calls: set[int] = set()
    unreached: set[str] = set()
    count = blind = 0
    for entry, ranges in functions:
        seen, called, lost = walk(image["mem"], md, entry, ranges)
        calls |= called
        blind += lost
        count += len(seen)
        if entry in image["starts"]:
            for low, high in ranges:
                unreached |= _gaps(image["mem"], md, {a: i for a, i in seen.items() if low <= a < high}, low, high)
        for at, i in seen.items():
            direct = i.operands and i.operands[0].type == X.X86_OP_IMM
            f = forms.setdefault(key_of(i, bool(direct and within(ranges, i.operands[0].imm))), [0, []])
            f[0] += 1
            code = i.bytes.hex()
            if len(f[1]) < 6 and all(code != e[2] for e in f[1]):
                f[1].append((Path(path).name, at, code))
    return path, forms, calls, count, blind, unreached


def collect(paths: list[str]) -> dict:
    """Every reachable form in the DLLs, how often it occurs, and up to 3 different real examples."""
    jobs, known = [], {}
    for p in paths:
        functions = load(p)["functions"]
        known[p] = sorted(r for _, f in functions for r in f)
        jobs += [(p, functions[k : k + 600]) for k in range(0, len(functions), 600)]
    forms: dict[str, list] = {}
    unreached: set[str] = set()
    facts = {Path(p).name: {"functions": len(load(p)["functions"]), "found_by_call": 0, "instructions": 0, "jumps_not_followed": 0} for p in paths}
    with multiprocessing.get_context("fork").Pool(JOBS) as pool:
        while jobs:
            called: dict[str, set[int]] = collections.defaultdict(set)
            for path, found, calls, count, blind, gaps in pool.imap(_scan, jobs):
                fact = facts[Path(path).name]
                fact["instructions"] += count
                fact["jumps_not_followed"] += blind
                called[path] |= calls
                unreached |= gaps
                for k, (n, examples) in found.items():
                    f = forms.setdefault(k, [0, []])
                    f[0] += n
                    f[1] += examples
            jobs = []
            for p, calls in called.items():  # small functions without a .pdata entry
                new = []
                for t in sorted(calls):
                    if within(load(p)["code"], t) and not _inside(known[p], t):
                        new.append((t, min([t + LONGEST, *_next(known[p], t)])))
                known[p] = sorted(known[p] + new)
                facts[Path(p).name]["found_by_call"] += len(new)
                if new:
                    jobs.append((p, [(r[0], [r]) for r in new]))
    return {"dlls": facts, "only_in_unreached_bytes": sorted(unreached - forms.keys()), "forms": {k: {"count": n, "examples": _varied(e)} for k, (n, e) in sorted(forms.items())}}


def _inside(ranges: Ranges, t: int) -> bool:
    k = bisect.bisect_right(ranges, (t, 1 << 60)) - 1
    return k >= 0 and ranges[k][0] <= t < ranges[k][1]


def _next(ranges: Ranges, t: int) -> list[int]:
    k = bisect.bisect_right(ranges, (t, 1 << 60))
    return [ranges[k][0]] if k < len(ranges) else []


def _varied(examples: list) -> list:
    """Three examples that differ as much as possible in their bytes, so that other registers get a turn."""
    chosen = [examples[0]]
    for _ in range(2):
        rest = [e for e in examples if all(e[2] != c[2] for c in chosen)]
        if not rest:
            break
        chosen.append(max(rest, key=lambda e: min(sum(a != b for a, b in zip(e[2], c[2])) for c in chosen)))
    return chosen


def save(result: dict, path: Path) -> None:
    path.write_text(json.dumps(result, indent=0))
