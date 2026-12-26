#!/usr/bin/env python3
"""Proves that L1 and L2 catch wrong conversions and let right ones pass.

  test_l1_l2.py [--log FILE]

Every P(...) and ON(...) in code_compare/plants.c is one planted converter bug. Each is run through the same
code that judges a real converter and must be reported in its own instruction or function, with the
register, flag or byte. The same conversions without a bug must pass on many times more inputs. Needs no game file.
"""

import argparse
import dataclasses
import gc
import hashlib
import json
import math
import multiprocessing
import os
import random
import re
import struct
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

import code_compare

code_compare.ensure_tools()

import l1_check
from code_compare import fex, forms, functions, intel, native, reciprocals, trial, units
from code_compare.reciprocals import BadTable, Table, typical
from code_compare.reference import (
    GPR,
    STOP,
    Case,
    Lane,
    Machine,
    NoReference,
    Outcome,
    R,
    Region,
    U,
    decode,
)
from code_compare.verdict import differences, subject

HERE = Path(__file__).parent / "code_compare"
SOURCE = HERE / "plants.c"
SLOT = units.SLOT
SEEDS = (1, 2, 3)
LINES: list[str] = []


def say(text: str) -> None:
    print(text, flush=True)
    LINES.append(text)


class MadeTable(Table):
    """A made-up reciprocal table, the same as test_reciprocal() in plants.c."""

    def __init__(self) -> None:
        self.data = {}

    def answer(self, op: str, x: int) -> int:
        y = typical(op, x)
        plain = 0x800000 <= x & 0x7FFFFFFF < 0x7F800000 and 0 < y & 0x7FFFFFFF < 0x7F800000
        return y & ~0x7FF if plain else y


# --- the planted bugs


def assemble(texts: list[str], folder: Path) -> list[bytes]:
    """Each text in its own 64-byte slot, assembled by Apple's clang."""
    lines = [".intel_syntax noprefix", ".text"]
    for n, t in enumerate(texts):
        body = ".byte 0xe8, 0, 0, 0, 0" if t == "call away" else t.replace("; ", "\n").replace("call g_leaf", "call Lg_leaf")
        lines += [f".org {n * SLOT}, 0xcc", body, "1:" if "1f" in t and "1:" not in t else ""]
    lines.append(f".org {len(texts) * SLOT}, 0xcc")
    source = "\n".join(lines).replace("lea rax, [r8 + r9*2]", "Lg_leaf: lea rax, [r8 + r9*2]")
    (folder / "plants.s").write_text(source + "\n")
    subprocess.run(["clang", "-target", "x86_64-apple-macos11", "-c", str(folder / "plants.s"), "-o", str(folder / "plants.o")], check=True)
    data, at = (folder / "plants.o").read_bytes(), 32
    for _ in range(struct.unpack_from("<I", data, 16)[0]):
        kind, size = struct.unpack_from("<2I", data, at)
        if kind == 0x19:  # the only segment; __text is its first section
            where = struct.unpack_from("<I", data, at + 72 + 48)[0]
            return [data[where + n * SLOT : where + (n + 1) * SLOT] for n in range(len(texts))]
        at += size
    raise SystemExit("no code in the assembled file")


class Plants:
    """The hand-made conversions, built once, and what each planted bug belongs to."""

    def __init__(self, folder: Path) -> None:
        text = SOURCE.read_text()
        found = re.findall(r"^// (L2 )?([^\n]+)\nUNIT\((\w+)\)(.*?)(?=^// |\Z)", text, re.MULTILINE | re.DOTALL)
        self.symbols = [(bool(two), asm, name) for two, asm, name, _ in found if name != "f_helper"]
        self.bugs: list[tuple[str, str]] = []  # (bug, function)
        for _, _, name, body in found:
            for bug in dict.fromkeys(re.findall(r"\b(?:P|ON)\((\w+)", body)):
                self.bugs.append((bug, name))
        names = [b for b, _ in self.bugs]
        assert len(names) == len(set(names)), "a planted bug may only belong to one function"
        everywhere = set(re.findall(r"\b(?:P|ON)\((\w+)", text)) - {"name"}
        assert everywhere == set(names), f"planted bugs outside a function: {everywhere ^ set(names)}"
        self.allowed = re.findall(r"^    if \(MAY\((\w+)\)", text, re.MULTILINE)  # all in g_frame
        code = assemble([asm for _, asm, _ in self.symbols], folder)
        self.helper = units.CODE + len(code) * SLOT
        self.address = {name: units.CODE + n * SLOT for n, (_, _, name) in enumerate(self.symbols)}
        self.units: dict[str, units.Unit] = {}
        self.insns: dict[str, list[Any]] = {}
        image = bytearray(units.CODE - units.BASE) + b"".join(code) + units.HELPER
        self.image = bytes(image).ljust(-(-len(image) // 0x4000) * 0x4000, b"\xcc")
        for (two, asm, name), raw in zip(self.symbols, code):
            if two:
                body = decode(raw, self.address[name])
                last = next(k for k, i in enumerate(body) if i.mnemonic == "ret")
                self.insns[name] = body[: last + 1]
            else:
                insn = decode(raw, 0)[0]
                n = (self.address[name] - units.CODE) // SLOT
                self.units[name] = units.build(forms.key_of(insn, True), bytes(insn.bytes), "plants.c", n, self.helper)
        after = next(i.address + i.size for i in self.insns["g_frame"] if i.mnemonic == "call")
        lines = [f"enum {{ PLANT_none, {', '.join(f'PLANT_{b}' for b in names + self.allowed)} }};"]
        for k, v in {"helper": self.helper, "leaf": self.address["g_leaf"], "after_call": after, "return": self.address["f_call"] + 5}.items():
            lines.append(f"#define hn_{k} {v:#x}ull")
        (folder / "plants.h").write_text("\n".join(lines) + "\n")
        built = {self.address[name]: name for name in self.address} | {self.helper: "f_helper"}
        self.build = {"sources": [str(SOURCE)], "include": [str(folder)], "functions": built, "unconverted": {}}
        self.program = native.compile_all(self.build, folder)
        (folder / "plants.bin").write_bytes(self.image)
        self.folder = folder

    def one(self, name: str, seed: int, inputs: int, where: Path) -> trial.Verdict:
        """Judges one conversion exactly as l1_check.py and l2_check.py do."""
        where.mkdir(exist_ok=True)
        if name in self.units:
            o = argparse.Namespace(out=where, inputs=inputs, seed=seed)
            return l1_check.compare([self.units[name]], self.helper, self.program, self.build, o, MadeTable())[0]
        regions = functions.regions(str(self.folder / "plants.bin"), len(self.image), random.Random(seed))
        machine = Machine(regions, units.GS, MadeTable())
        return trial.judge(machine, self.program, [self.subject(name)], inputs, 8, seed, ("image", "scratch", "stack", "thread block"), where / "l2")[0]

    def subject(self, name: str) -> trial.Subject:
        parts = [name, "g_leaf"] if name == "g_frame" else [name]
        insns = [i for p in parts for i in self.insns[p]]
        code = [(self.address[p], b"".join(bytes(i.bytes) for i in self.insns[p])) for p in parts]
        return trial.Subject(name, name, self.address[name], sorted(self.build["functions"]).index(self.address[name]), code, functions.make, insns=insns, returned=True)


_plants: list[Plants] = []


def try_bug(job: tuple[int, int]) -> tuple[str, str, int, trial.Verdict]:
    n, seed = job
    bug, name = _plants[0].bugs[n]
    os.environ["PLANT"] = str(n + 1)
    verdict = _plants[0].one(name, seed, 96, _plants[0].folder / f"bug{n}-{seed}")
    gc.collect()
    return bug, name, seed, verdict


def try_right(job: tuple[str, int]) -> tuple[str, trial.Verdict]:
    os.environ["PLANT"] = "0"
    name, seed = job
    verdict = _plants[0].one(name, seed, 1000, _plants[0].folder / f"right-{name}-{seed}")
    gc.collect()
    return name, verdict


def try_allowed(job: tuple[int, int]) -> tuple[str, trial.Verdict]:
    n, seed = job
    p = _plants[0]
    os.environ["PLANT"] = str(1 + len(p.bugs) + n)
    verdict = p.one("g_frame", seed, 1000, p.folder / f"may{n}-{seed}")
    gc.collect()
    return p.allowed[n], verdict


EXACT = re.compile(r"^input \d+: (r\w+|flag \w+|xmm\d+|ymm\d+ upper half|memory \S+): Intel .+, converted .+")
BY_STATE = {"rare_path_wrong"}  # random inputs do not get there, see rare_paths()


def planted_bugs(p: Plants) -> int:
    _plants.append(p)
    with multiprocessing.get_context("fork").Pool(8) as pool:
        tried = pool.map(try_bug, [(n, seed) for n in range(len(p.bugs)) for seed in SEEDS], chunksize=3)
        right = pool.map(try_right, [(name, seed) for name in p.address for seed in SEEDS], chunksize=1)
        may = pool.map(try_allowed, [(n, seed) for n in range(len(p.allowed)) for seed in SEEDS], chunksize=1)
    assert len(p.allowed) == 3 and all(v.state == "pass" for _, v in may), may
    missed = set()
    for bug, name, seed, v in tried:  # the usual number of inputs, and every seed has to catch it
        ok = v.state == "fail" and bool(EXACT.match(v.why)) and v.name in (name, getattr(p.units.get(name), "name", ""))
        if not ok:
            missed.add(bug)
        if bug not in BY_STATE and (not ok or seed == SEEDS[0]):
            say(f"{'caught' if ok else 'MISSED'}  {bug}  | {p.units[name].text if name in p.units else name} | {v.failed} of {v.judged} | {v.why}")
    alarms = [(n, v) for n, v in right if v.state != "pass"]
    for n, v in alarms:
        say(f"FALSE ALARM  {n}: {v.state} {v.why} {v.rejected}")
    assert not alarms
    assert missed == BY_STATE, f"not caught with every seed: {missed}"
    say(f"allowed at a function's return: {', '.join(p.allowed)}, {sum(v.judged for _, v in may)} inputs, 0 false alarms")
    say(f"right conversions: {len(p.address)} instructions and functions, {sum(v.judged for _, v in right)} inputs, 0 false alarms")
    return len(p.bugs) - len(missed)


def rare_paths(p: Plants) -> int:
    """A branch random inputs never take: reported as not reached, and its bug caught from a saved state."""
    number = 1 + next(k for k, (b, _) in enumerate(p.bugs) if b == "rare_path_wrong")
    os.environ["PLANT"] = str(number)
    v = p.one("g_rare", 1, 96, p.folder / "rare")
    assert v.state == "pass" and v.reached == [4, 5], v  # all but "mov eax, 2"
    folder = p.folder / "states"
    folder.mkdir()
    stack = bytearray(0x4000)
    (folder / "image.mem").write_bytes(p.image)
    (folder / "stack.mem").write_bytes(stack)
    saved = {
        "schema": 1, "dll_sha256": "test", "function": hex(p.address["g_rare"] - units.BASE), "image_base": hex(units.BASE), "gs_base": hex(units.GS),
        "registers": {n: "0x0" for n in GPR} | {"rcx": "0x12345678", "rsp": hex(units.STACK + 0x2008), "rflags": "0x202"}, "vectors": ["0x0"] * 16,
        "memory": [{"address": hex(units.BASE), "file": "image.mem"}, {"address": hex(units.STACK), "file": "stack.mem"}],
    }  # fmt: skip
    (folder / "one.json").write_text(json.dumps(saved))
    s = functions.state(folder / "one.json", "test")
    names = tuple(f"memory {r.address:#x}" for r in s.regions)

    def judged() -> trial.Verdict:
        return trial.judge(Machine(s.regions, s.gs, None), p.program, [p.subject("g_rare")], 0, 1, 1, names, p.folder / "state", given=[s.case])[0]

    v = judged()
    assert v.state == "fail" and v.first == ["rax: Intel 0x2, converted 0x3 (bit 0)"], v
    say(f"caught  rare_path_wrong  | g_rare, from a saved state | {v.failed} of {v.judged} | {v.why}")
    os.environ["PLANT"] = "0"
    assert judged().state == "pass"
    for change, words in (({"schema": 2}, "schema"), ({"dll_sha256": "other"}, "another DLL"), ({"memory": saved["memory"][1:]}, "image itself"), ({"vectors": []}, "16 vector")):
        (folder / "one.json").write_text(json.dumps(saved | change))
        fails(lambda: functions.state(folder / "one.json", "test"), functions.BadState, words)
    return 1


# --- the referee's own rulings


def fails(call: Any, kind: type[Exception], words: str) -> None:
    try:
        call()
    except kind as e:
        assert words in str(e), e
    else:
        raise AssertionError(f"accepted: {words}")


def unicorn_alone(code: str, a: int, b: int) -> int:
    uc = U.Uc(U.UC_ARCH_X86, U.UC_MODE_64)
    uc.mem_map(0x1000, 0x1000)
    uc.mem_write(0x1000, bytes.fromhex(code))
    uc.reg_write(R.UC_X86_REG_XMM0, a)
    uc.reg_write(R.UC_X86_REG_XMM1, b)
    uc.emu_start(0x1000, 0x1000 + len(code) // 2)
    return uc.reg_read(R.UC_X86_REG_XMM0)


def machine_for(code: bytes, table: Table | None = None) -> tuple[Machine, Case]:
    image = (bytes(0x1000) + code + b"\xc3").ljust(0x4000, b"\xcc")
    m = Machine([Region(units.BASE, 0x4000, [image]), Region(units.STACK, 0x4000, [bytes(0x4000)])], units.GS, table)
    m.allow([(units.CODE, code + b"\xc3")])
    regs = [0] * 16
    regs[4] = units.STACK + 0x2000
    return m, Case(0, regs, 0x202, [0] * 16, (0, 0), [(regs[4], STOP)])


def answer(code: str, table: Table | None = None, **regs: int) -> Any:
    m, case = machine_for(bytes.fromhex(code), table)
    for name, v in regs.items():
        if name in GPR:
            case.regs[GPR.index(name)] = v
        else:
            case.ymm[int(name[3:])] = v
    return m.run(case, units.CODE)


def nan_rulings() -> None:
    """The two known faults in Unicorn [01r], both decided by Intel SDM volume 1, table 4-7: the first operand, made quiet."""
    q1, q2, s1, s2 = 0x7FC00001, 0xFFC00002, 0x7F800003, 0xFFA00004
    faults = {"two quiet NaNs": (q1, q2, q1), "a signalling and a quiet NaN": (s1, q2, s1 | 0x400000)}
    for what, (a, b, intel_says) in faults.items():
        for op, code in {"addss": "f30f58c1", "subss": "f30f5cc1", "mulss": "f30f59c1", "divss": "f30f5ec1"}.items():
            alone, ruled = unicorn_alone(code, a, b), answer(code, xmm0=a, xmm1=b).ymm[0]
            assert alone == b, f"Unicorn no longer has the fault: {op}, {what}, {alone:x}"
            assert ruled == intel_says, f"{op}, {what}: {ruled:x}"
    for a, b, want in ((s1, s2, s1 | 0x400000), (q2, s1, q2), (0x3F800000, s2, s2 | 0x400000), (q1, 0x3F800000, q1)):
        assert answer("f30f58c1", xmm0=a, xmm1=b).ymm[0] == want
        packed = answer("0f58c1", xmm0=a << 64 | 0x40000000, xmm1=b << 64 | 0x3F800000).ymm[0]
        assert packed == want << 64 | 0x40400000
    d1, d2 = 0x7FF8000000000001, 0xFFF8000000000002
    assert answer("660f59c1", xmm0=d1 << 64 | d2, xmm1=d2 << 64 | d1).ymm[0] == d1 << 64 | d2
    # A chain: the corrected answer has to reach the next instruction. addss xmm0, xmm1; addss xmm0, xmm2
    assert answer("f30f58c1f30f58c2", xmm0=q1, xmm1=q2, xmm2=0xFFC00009).ymm[0] == q1
    # min and max give the second operand, and Unicorn has that right.
    assert answer("f30f5dc1", xmm0=q1, xmm1=q2).ymm[0] == q2 and answer("f30f5fc1", xmm0=0, xmm1=1 << 31).ymm[0] == 1 << 31
    say("rulings: both NaN faults of Unicorn are there and corrected in add, sub, mul and div")


def return_ruling() -> None:
    """Ruling 12, one change at a time: L1 sees every one of them, L2 those a caller could notice."""
    top = units.STACK + 0x2000
    regions = [Region(units.SCRATCH, 0x4000, [bytes(0x4000)]), Region(units.STACK, 0x4000, [bytes(0x4000)])]
    regs = [top if n == "rsp" else 5 for n in GPR]
    want = Outcome(regs, 0, 0, [9 << 128 | 3] * 16, 0x1F80, {units.SCRATCH: 1, top - 8: 1, top: 1}, {})
    vectors = struct.pack("<2Q", 3, 0) * 16 + struct.pack("<2Q", 9, 0) * 16
    right = native.Result("returned", "", regs, 0, 0x1F80, vectors, dict(want.memory))

    def seen(returned: bool, **change: Any) -> list[str]:
        found = differences(want, dataclasses.replace(right, **change), regions, ("scratch", "stack"), returned)
        return [subject(f) for f in found]

    assert seen(True) == seen(False) == []
    kept = {"rax", "rbx", "rsp", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15"}
    for n, name in enumerate(GPR):
        changed = {"regs": [v ^ (1 << 63) * (i == n) for i, v in enumerate(regs)]}
        assert seen(False, **changed) == [name] and seen(True, **changed) == [name] * (name in kept), name
    for n in range(32):
        for byte in (0, 15):
            data = bytes(v ^ (i == 16 * n + byte) for i, v in enumerate(vectors))
            name = f"xmm{n}" if n < 16 else f"ymm{n - 16} upper half"
            assert seen(False, vectors=data) == [name] and seen(True, vectors=data) == [name] * (n in (0, *range(6, 16))), name
    for name, bit in intel.FLAGS.items():
        assert seen(False, flags=bit) == [f"flag {name}"] and seen(True, flags=bit) == ["flag DF"] * (name == "DF"), name
    assert seen(False, mxcsr=0x3F80) == seen(True, mxcsr=0x3F80) == ["mxcsr"]
    for at, name, live in ((units.SCRATCH, "scratch+0x0", True), (top - 8, "stack+0x1ff8", False), (units.STACK, "stack+0x0", False), (top, "stack+0x2000", True), (top + 8, "stack+0x2008", True)):
        for value in (2, None):  # another value, or no change where Intel made one
            memory = {k: v for k, v in want.memory.items() if k != at} | ({at: value} if value else {})
            if memory != want.memory:
                assert seen(False, memory=memory) == [f"memory {name}"] and seen(True, memory=memory) == [f"memory {name}"] * live, name
    assert seen(True, status="stopped") and seen(True, status="fault")
    say("rulings: at a function's return, every register, flag and place that counts, and none that does not")


def other_rulings() -> None:
    one, two = 0x3F800000, 0x40000000
    assert unicorn_alone("c5f058c1", one, two) != 2 * two, "Unicorn learned AVX"
    assert answer("c5f058c2", ymm1=one | 5 << 200, ymm2=one, ymm0=7 << 200).ymm[0] == two  # vaddps xmm0, xmm1, xmm2
    a = sum(struct.unpack("<I", struct.pack("<f", v))[0] << 32 * i for i, v in enumerate((1.0, 2.0**-24, 2.0**-24, 2.0**-24)))
    ones = sum(one << 32 * i for i in range(4))
    pairs, in_a_row = Lane().do("dpps", a, ones, 0xF1), unicorn_alone("660f3a40c1f1", a, ones)
    assert pairs == 0x3F800001 and in_a_row == 0x3F800000, (hex(pairs), hex(in_a_row))
    full = 0x11223344_55667788
    # cmpxchg ecx, esi: equal, so RAX is left alone; bsf rax, rsi of zero keeps RAX.
    assert answer("0fb1f1", rax=full, rcx=0x55667788, rsi=5).regs[0] == full
    assert answer("480fbcc6", rax=full, rsi=0).regs[0] == full
    fails(lambda: answer("0fbcc6", rax=full, rsi=0), trial.Unsettled, "bsf")
    m, case = machine_for(bytes.fromhex("0fae00"))  # fxsave [rax], over memory full of ones
    at = case.regs[0] = units.STACK + 0x1000
    case.pokes += [(at + i, 2**64 - 1) for i in range(0, 512, 8)]
    saved = m.run(case, units.CODE).memory
    assert saved[at] >> 48 == 0 and at + 8 not in saved and at + 16 not in saved, saved
    fails(lambda: answer("0f53c1"), NoReference, "recorded table")
    assert answer("0f53c1", MadeTable(), xmm1=ones).ymm[0] == ones
    fails(lambda: answer("c4e271a8c2"), NoReference, "vfmadd213ps")
    effects = {("shl", 4, 0): (0, 0), ("shl", 4, 1): (0x8C5, 0x10), ("shl", 4, 2): (0xC5, 0x810), ("shr", 1, 9): (0xC4, 0x811), ("sar", 1, 9): (0xC5, 0x810),
               ("rol", 4, 32): (0, 0), ("ror", 4, 1): (0x801, 0), ("and", 8, 1): (0x8C5, 0x10), ("lock add", 4, 1): (0x8D5, 0), ("bt", 4, 1): (1, 0x894),
               ("mul", 8, 1): (0x801, 0xD4), ("div", 4, 1): (0, 0x8D5), ("inc", 4, 1): (0x8D4, 0), ("shld", 2, 17): (0, 0x8D5)}  # fmt: skip
    for (m, size, count), want in effects.items():
        assert intel.flag_effect(m, size, count) == want, (m, size, count)
    # An undefined flag is only left out while nothing defines it again. shl eax, 5; then the same and cmp eax, eax
    assert answer("c1e005").undefined == 0x810 and answer("c1e00539c0").undefined == 0
    say("rulings: AVX, dot product order, cmpxchg, bsf of zero, undefined flags")


# --- the reciprocal table and FEX's answers


def write_table(folder: Path, bits: int = 8) -> None:
    folder.mkdir()
    manifest: dict = {"schema": 1, "fraction_bits": bits, "exponents": list(reciprocals.EXPONENTS), "recorded_from": {"app": "a test"}}
    for op in reciprocals.OPERATIONS:
        inputs = [s << 31 | e << 23 | f << 23 - bits for s in (0, 1) for e in reciprocals.EXPONENTS for f in range(1 << bits)]
        others = [e << 23 | f << 23 - bits for e in (1, 2, 60, 125, 128, 129, 200, 252) for f in (0, 1, 77, 255)]
        made = MadeTable()
        files = {"answers": struct.pack(f"<{len(inputs)}I", *(made.answer(op, x) for x in inputs)),
                 "samples": b"".join(struct.pack("<2I", x, made.answer(op, x)) for x in others)}  # fmt: skip
        manifest[op] = {}
        for kind, data in files.items():
            (folder / f"{op}-{kind}.bin").write_bytes(data)
            manifest[op] |= {kind: f"{op}-{kind}.bin", f"{kind}_sha256": hashlib.sha256(data).hexdigest()}
    (folder / "manifest.json").write_text(json.dumps(manifest))


def reciprocal_table(root: Path) -> None:
    good = root / "table"
    write_table(good)
    table = Table(good, 8)
    report = table.judge(root)
    assert report["pass"] and report["rcp"]["checked"] == 12 << 8, report
    made = MadeTable()
    for op in reciprocals.OPERATIONS:
        for x in (0x3F800000, 0x40400000, 0x41200000, 0x00800000, 0x7E000000, 0, 0x80000000, 0x7F800000, 0xBF800000, 0x42F70000):
            assert table.answer(op, x) == made.answer(op, x), (op, hex(x))
    fails(lambda: table.answer("rcp", 0x3F800001), BadTable, "was not recorded")
    fails(lambda: Table(good), BadTable, "wrong schema")
    fails(lambda: Table(root / "nothing", 8), BadTable, "manifest.json")
    original = json.loads((good / "manifest.json").read_text())

    def refused(words: str, **change: Any) -> None:
        (good / "manifest.json").write_text(json.dumps(original | change))
        fails(lambda: Table(good, 8), BadTable, words)

    refused("wrong schema", schema=2)
    refused("wrong schema", exponents=[127])
    refused("which app", recorded_from={})
    refused("incomplete", rcp={"answers": "rcp-answers.bin"})
    refused("not the file", rcp=original["rcp"] | {"answers_sha256": "0" * 64})
    refused("outside the table", rcp=original["rcp"] | {"answers": "../rcp-answers.bin"})
    file = good / "rcp-answers.bin"
    data = file.read_bytes()

    def changed(new: bytes) -> dict:
        file.write_bytes(new)
        return {"rcp": original["rcp"] | {"answers_sha256": hashlib.sha256(new).hexdigest()}}

    refused("bytes instead of", **changed(data[:-4]))
    row = 2 << 8  # exponent 127, so 1.0 comes first
    for place, value in ((row, 0x3F800000 + 0x1900), (row + 1, 0), (0, 0x7F7FFFFF)):  # 1.5 * 2^-12 is 0xC00 steps above 1
        (good / "manifest.json").write_text(json.dumps(original | changed(data[: 4 * place] + struct.pack("<I", value) + data[4 * place + 4 :])))
        report = Table(good, 8).judge(root)
        assert not report["pass"] and report["rcp"]["outside"] == 1, report
    limit = 0x3F800000 + int(1.5 * 2**-12 * 2**23)
    assert reciprocals.allowed("rcp", 0x3F800000, limit) and not reciprocals.allowed("rcp", 0x3F800000, limit + 1)
    assert reciprocals.allowed("rsqrt", 0xBF800000, 0xFFC00000) and not reciprocals.allowed("rcp", 1, 0x7F7FFFFF)
    file.write_bytes(data)
    pairs = bytearray((good / "rsqrt-samples.bin").read_bytes())
    pairs[4] ^= 1
    (good / "rsqrt-samples.bin").write_bytes(pairs)
    (good / "manifest.json").write_text(json.dumps(original | {"rsqrt": original["rsqrt"] | {"samples_sha256": hashlib.sha256(pairs).hexdigest()}}))
    report = Table(good, 8).judge(root)
    assert not report["pass"] and report["rsqrt"]["samples_wrong"] == 1
    assert math.isclose(reciprocals.LIMIT, 1.5 / 4096)
    say("reciprocal table: a good one is accepted, damaged and wrong ones are refused")


def ruled_reciprocals(root: Path) -> None:
    """Ruling 9 on a made-up recording with the mistakes today's app makes."""
    raw, out = root / "raw", root / "ruled"
    out.mkdir()
    write_table(raw)
    wrong = {"rcp": {0x00008000: 0x7F000000, 0xFF000000: 0x80400000}, "rsqrt": {0x00008000: 0x64B504F3, 0xBF800000: 0x7FC00000, 0xFF800000: 0x7FC00000}}
    place = lambda x: 4 * (((x >> 31) * 6 + reciprocals.EXPONENTS.index(x >> 23 & 255) << 8) + (x >> 15 & 255))
    for op, cases in wrong.items():
        names = [f"{op}-answers.bin", f"{op}-samples.bin"]
        made = bytearray((raw / names[0]).read_bytes())
        for x, y in cases.items():
            assert not reciprocals.allowed(op, x, y)
            struct.pack_into("<I", made, place(x), y)
        (raw / names[0]).write_bytes(made)
        (raw / names[1]).write_bytes(b"".join(struct.pack("<2I", x, y) for x, y in cases.items()))
        report = reciprocals.rule(op, *(raw / n for n in names), *(out / n for n in names), out, 8)
        assert report["replaced"] == report["samples_replaced"] == len(cases), report
        done = (out / names[0]).read_bytes()
        for x in cases:
            assert struct.unpack_from("<I", done, place(x))[0] == reciprocals.named(op, x)
        struct.pack_into("<I", made, place(0x3F800000), 0x3F900000)  # an ordinary answer outside the limit is never excused
        (raw / names[0]).write_bytes(made)
        fails(lambda op=op, names=names: reciprocals.rule(op, *(raw / n for n in names), *(out / n for n in names), out, 8), BadTable, "not a case")
    say("recorded reciprocals: ruling 9 replaces only what the manual names, and refuses any other wrong answer")


def fex_answers(root: Path) -> None:
    folder = root / "fex"
    folder.mkdir()
    for name, rax in (("right", "0x3"), ("wrong", "0x4")):
        config = {"RegData": {"RAX": rax, "XMM0": ["0x40000000", "0x0"]}}
        (folder / f"{name}.asm").write_text(f"%ifdef CONFIG\n{json.dumps(config)}\n%endif\n")
        (folder / f"{name}.bin").write_bytes(bytes.fromhex("b801000000 83c002 b90000803f 660f6ec1 f30f58c0 f4"))
    (folder / "bare.asm").write_text("%ifdef CONFIG\n{}\n%endif\n")
    report = fex.check(folder)
    assert report["checked"] == 2 and report["wrong"] == {"wrong.asm": "RAX: FEX 0x4, reference 0x3"} and report["not_run"] == {"bare.asm": "not assembled"}, report
    say("FEX: the reader finds a wrong answer in a made-up test. None of FEX's own tests is on this Mac")


# --- the command itself


def command_line(p: Plants, root: Path) -> None:
    """l1_check.py from outside: exit codes, the exact words, no old report left behind."""
    ready = [n for n in p.units if n not in ("f_call",)]
    listed = {p.units[n].name + (f" ({n})" if n in ("f_cmpneg",) else ""): n for n in ready}
    known = {}
    for key, n in listed.items():
        raw = bytes(p.units[n].insn.bytes)
        known[key] = {"count": 1, "examples": [["plants", 0, raw.hex()]]}
    (root / "forms.json").write_text(json.dumps({"dlls": {}, "only_in_unreached_bytes": [], "forms": known}))
    converter = root / "convert.py"
    converter.write_text(
        "import json, sys\nfrom pathlib import Path\njob, out = json.loads(Path(sys.argv[2]).read_text()), Path(sys.argv[3])\n"
        "names = json.loads(Path(sys.argv[1]).read_text())\n"
        "found = {hex(u['address']): names.get(u['name'], 'f_helper') for u in job['units']}\n"
        "left = {k: 'left out on purpose' for k, v in found.items() if v == names.get('leave out')}\n"
        "build = names['build'] | {'functions': {k: v for k, v in found.items() if k not in left}, 'unconverted': left}\n"
        "(out / 'build.json').write_text(json.dumps(build))\n"
    )
    base = {"build": {"sources": [str(SOURCE)], "include": [str(p.folder)]}, **listed}

    def run(expected: int, words: str, plant: str = "", options: tuple[str, ...] = (), **more: Any) -> str:
        out = root / "cli"
        out.mkdir(exist_ok=True)
        (out / "l1.json").write_text("an old report")
        (root / "names.json").write_text(json.dumps(base | more))
        number = 0 if not plant else 1 + [b for b, _ in p.bugs].index(plant)
        cmd = [sys.executable, str(Path(__file__).parent / "l1_check.py"), "--converter", f"{sys.executable} {converter} {root / 'names.json'}",
               "--out", str(out), "--forms", str(root / "forms.json"), "--inputs", "32", *options]  # fmt: skip
        done = subprocess.run(cmd, check=False, capture_output=True, text=True, env=os.environ | {"PLANT": str(number)})
        assert done.returncode == expected and words in done.stdout and not done.stderr, (done.returncode, done.stdout[-1500:], done.stderr[-1500:])
        assert not (out / "l1.json").exists() or json.loads((out / "l1.json").read_text())["exit"] == expected
        return done.stdout

    run(3, "L1 INCOMPLETE")
    text = run(0, "L1 PASS EXCEPT fex", options=("--allow-open", "fex"))
    assert f"{len(listed)} of {len(listed)} forms equal, 0 differ" in text, text
    text = run(1, "L1 FAIL", plant="add32_keeps_upper_half", options=("--allow-open", "fex"))
    assert re.search(r"DIFFERS  add r32, r32  \| add eax, esi .* input \d+: rax: Intel 0x\w+, converted 0x\w+ \(bits? ", text), text
    text = run(1, "not converted: left out on purpose", options=("--allow-open", "fex"), **{"leave out": "f_add64"})
    run(2, "L1 COULD NOT RUN", options=("--allow-open", "everything"))
    run(2, "L1 COULD NOT RUN", build={"sources": ["/nothing.c"]})
    say("l1_check.py: exit 0, 1, 2 and 3 each as promised, with the instruction, register and bits")


def main() -> None:
    a = argparse.ArgumentParser()
    a.add_argument("--log", type=Path)
    o = a.parse_args()
    with tempfile.TemporaryDirectory() as d:
        root = Path(d).resolve()
        (root / "plants").mkdir()
        nan_rulings()
        other_rulings()
        return_ruling()
        reciprocal_table(root)
        ruled_reciprocals(root)
        fex_answers(root)
        p = Plants(root / "plants")
        caught = planted_bugs(p) + rare_paths(p)
        command_line(p, root)
        assert caught == len(p.bugs) >= 80, (caught, len(p.bugs))
        say(f"planted converter bugs caught: {caught} of {len(p.bugs)}")
    if o.log:
        o.log.write_text("\n".join(LINES) + "\n")
    print("L1 and L2 checks passed")


if __name__ == "__main__":
    main()
