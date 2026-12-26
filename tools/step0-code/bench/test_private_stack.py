"""Tests for the "no other thread can reach this" rule. No Intel code is run: it is assembled, then only read.

usage: STEP0_DECANTER=.../refs/decanter/recomp BUILD/venv/bin/python -m unittest test_private_stack -v   (in this folder)
"""
import importlib
import itertools
import os
import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest
from typing import Any

sys.path[:0] = [os.environ["STEP0_DECANTER"], str(pathlib.Path(__file__).parents[1])]  # no default: a missing one must fail

import loud_fences
import private_stack
import registers

BASE = 0x140000000
OPEN, CLOSE = "sub rsp, 0x38\nlea rcx, [rsp+0x20]", "mov dword ptr [rsp+0x20], 7\nmov eax, [rsp+0x20]\nadd rsp, 0x38\nret"
PUBLISH = "mov [r12], {}"  # r12 stands for memory another thread can read
CODE = {
    # called functions
    "gives_back": "mov dword ptr [rcx], 1\nmov rax, rcx\nret",
    "gives_back_deep": "sub rsp, 0x28\ncall gives_back\nadd rsp, 0x28\nret",
    "gives_back_tail": "add rcx, 8\njmp gives_back",
    "uses": "mov dword ptr [rcx], 1\nxor eax, eax\nret",
    "leaks": "mov [r12], rcx\nret",
    "even": "test edx, edx\nje 1f\ndec edx\ncall odd\n1: mov [r12], rcx\nret",  # the leak is only here
    "odd": "dec edx\ncall even\nret",
    "calm_even": "test edx, edx\nje 1f\ndec edx\ncall calm_odd\n1: mov dword ptr [rcx], 5\nxor eax, eax\nret",
    "calm_odd": "dec edx\ncall calm_even\nxor eax, eax\nret",
    "ring_a": "test edx, edx\nje 1f\ncall ring_b\n1: mov rax, rcx\nret",  # the returned address comes round the ring
    "ring_b": "call ring_c\nret",
    "ring_c": "dec edx\ncall ring_a\nret",
    # hole 1: a called function hands the address back
    "returned": f"{OPEN}\ncall gives_back\n{PUBLISH.format('rax')}\n{CLOSE}",
    "returned_deep": f"{OPEN}\ncall gives_back_deep\n{PUBLISH.format('rax')}\n{CLOSE}",
    "returned_tail": f"{OPEN}\ncall gives_back_tail\n{PUBLISH.format('rax')}\n{CLOSE}",
    "returned_ring": f"{OPEN}\ncall ring_b\n{PUBLISH.format('rax')}\n{CLOSE}",
    # hole 2: the address goes through a register that is not a general one
    "by_vmovq": f"{OPEN}\nvmovq xmm0, rcx\nvmovq [r12], xmm0\n{CLOSE}",
    "by_movq": f"{OPEN}\nmovq xmm0, rcx\nmovq [r12], xmm0\n{CLOSE}",
    "by_vpinsrq": f"{OPEN}\nvpinsrq xmm0, xmm0, rcx, 1\nvmovups [r12], xmm0\n{CLOSE}",
    "by_mmx": f"{OPEN}\nmovq mm0, rcx\nmovq [r12], mm0\n{CLOSE}",
    # hole 3: functions that call each other
    "into_even": f"{OPEN}\ncall even\n{CLOSE}",
    "into_odd": f"{OPEN}\ncall odd\n{CLOSE}",
    # other ways out
    "stored": f"{OPEN}\n{PUBLISH.format('rcx')}\n{CLOSE}",
    "stored_with_offset": f"{OPEN}\nlea rbx, [rcx+8]\n{PUBLISH.format('rbx')}\n{CLOSE}",
    "passed": f"{OPEN}\ncall leaks\n{CLOSE}",
    "passed_unknown": f"{OPEN}\ncall r13\n{CLOSE}",
    "exchanged": f"{OPEN}\nxchg [r12], rcx\n{CLOSE}",
    "pushed": f"{OPEN}\npush rcx\npop rax\n{CLOSE}",
    "maybe_kept": f"{OPEN}\ncmp edx, 1\ncmove rcx, r8\n{PUBLISH.format('rcx')}\n{CLOSE}",
    "after_fill": f"{OPEN}\nmov rdi, rcx\nmov ecx, 2\nxor eax, eax\nrep stosd\n{PUBLISH.format('rdi')}\n{CLOSE}",
    # nothing gets out: these must be left unordered, or the rule is only saying "no" to everything
    "local_only": f"{OPEN}\n{CLOSE}",
    "passed_to_user": f"{OPEN}\ncall uses\n{PUBLISH.format('rax')}\n{CLOSE}",
    "returned_unused": f"{OPEN}\ncall gives_back\nxor eax, eax\n{PUBLISH.format('rax')}\n{CLOSE}",
    "calm_ring": f"{OPEN}\nxor edx, edx\ncall calm_even\n{CLOSE}",
    # pushes and pops
    "saves": f"push rbx\npush rdi\n{OPEN}\ncall uses\nmov dword ptr [rsp+0x20], 7\nadd rsp, 0x38\npop rdi\npop rbx\nret",
    "saves_but_leaks": f"push rbx\n{OPEN}\ncall leaks\nadd rsp, 0x38\npop rbx\nret",
    "stores_at_rsp": "sub rsp, 8\nmov rax, [r12]\nmov [rsp], rax\nadd rsp, 8\nret",
    "barrier": "mov [r12], rax\nmfence\nmov rax, [r13]\nret",
    "soft_barriers": "mov [r12], rax\nsfence\nlfence\nmov rax, [r13]\nret",
}
GETS_OUT = ("returned", "returned_deep", "returned_tail", "returned_ring", "by_vmovq", "by_movq", "by_vpinsrq", "by_mmx", "into_even",
            "into_odd", "stored", "stored_with_offset", "passed", "passed_unknown", "exchanged", "pushed", "maybe_kept", "after_fill")
STAYS_IN = ("local_only", "passed_to_user", "returned_unused", "calm_ring")


def assemble() -> tuple[bytes, dict[str, int]]:
    text = ".intel_syntax noprefix\n.text\n" + "".join(f".p2align 4, 0xcc\n{n}:\n{body}\n{n}_end:\n" for n, body in CODE.items())
    with tempfile.TemporaryDirectory() as folder:
        obj = f"{folder}/code.o"
        subprocess.run(["clang", "-target", "x86_64-linux-gnu", "-x", "assembler", "-c", "-", "-o", obj], input=text, text=True, check=True)
        elf = pathlib.Path(obj).read_bytes()
    at, = struct.unpack_from("<Q", elf, 40)
    size, count, names = struct.unpack_from("<HHH", elf, 58)
    sections = [struct.unpack_from("<IIQQQQIIQQ", elf, at + size * k) for k in range(count)]

    def word(table: int, k: int) -> str:
        start = sections[table][4] + k
        return elf[start:elf.index(b"\0", start)].decode()

    by_name = {word(names, s[0]): s for s in sections}
    if any(n.startswith(".rela.text") for n in by_name):
        raise AssertionError("the assembler left addresses open")
    code, table = by_name[".text"], by_name[".symtab"]
    symbols = {}
    for k in range(table[4], table[4] + table[5], 24):
        name, _, _, _, value, _ = struct.unpack_from("<IBBHQQ", elf, k)
        symbols[word(table[6], name)] = value
    return elf[code[4]:code[4] + code[5]], symbols


class Image:
    """The little of decanter's y0pe.Image that lifting one function needs."""
    base, name_off = BASE, 0
    imports: dict[int, Any] = {}  # noqa: RUF012

    def __init__(self, code: bytes, symbols: dict[str, int]) -> None:
        self.bytes, self.text = code, (".text", 0, len(code), 0x20000000)
        self.starts = [{"start": symbols[n], "end": symbols[n + "_end"], "unwind": {"flags": 0}, "chunks": []} for n in CODE]

    def code(self, va: int, n: int) -> bytes:
        return self.bytes[va - BASE:va - BASE + n]

    def is_ro(self, _rva: int) -> bool:
        return False

    def section_of(self, _rva: int) -> str:
        return ".text"

    def in_text(self, va: int) -> bool:
        return 0 <= va - BASE < len(self.bytes)

    def u32(self, rva: int) -> int:
        return struct.unpack_from("<I", self.bytes, rva)[0]

    def functions(self) -> Any:
        return self.starts, 0, 0


lift: Any = importlib.import_module("lift")
liftfn: Any = importlib.import_module("liftfn")
loud_fences.install(lift)
IMAGE = Image(*assemble())
FUNCTION = dict(zip(CODE, IMAGE.starts))
lifter: Any = private_stack.install(liftfn)


def private(lf: Any, name: str) -> set[str]:
    f = FUNCTION[name]
    insns = lf.disasm_range(f["start"], f["end"])
    found = lf.private_insns(insns, {i.address for i in insns}, None, False)
    return {f"{i.mnemonic} {i.op_str}" for i in insns if i.address in found}


def convert(name: str) -> tuple[str, Any]:
    body, gaps, _ = lifter(IMAGE).lift_function(FUNCTION[name], known_starts={f["start"] for f in IMAGE.starts})
    return body, gaps


class AddressesThatGetOut(unittest.TestCase):
    def test_every_way_out_is_seen(self) -> None:
        for name in GETS_OUT:
            with self.subTest(name):
                self.assertEqual(private(lifter(IMAGE), name), set())

    def test_frames_nothing_leaves_are_private(self) -> None:
        for name in STAYS_IN:
            with self.subTest(name):
                self.assertIn("mov dword ptr [rsp + 0x20], 7", private(lifter(IMAGE), name))

    def test_the_order_of_asking_does_not_matter(self) -> None:
        names = ("into_even", "into_odd", "calm_ring", "returned_ring", "returned", "passed_to_user")
        for order in itertools.permutations(names):
            lf = lifter(IMAGE)
            got = {n: bool(private(lf, n)) for n in order}
            self.assertEqual(got, {n: n in STAYS_IN for n in names}, order)


class PushesAndPops(unittest.TestCase):
    def check(self) -> None:
        body, _ = convert("saves")
        self.assertEqual(body.count("Y0_STP(uint64_t,"), 3, body)  # two saved registers and one return address
        self.assertNotRegex(body, r"Y0_(LD|ST)\(uint64_t,(c->|_g_)rsp[,)]")
        body, _ = convert("saves_but_leaks")
        self.assertNotRegex(body, r"Y0_STP\(uint64_t,(c->|_g_)rsp,")
        self.assertRegex(body, r"Y0_ST\(uint64_t,(c->|_g_)rsp,")

    def test_in_decanters_own_text_and_after_registers_py(self) -> None:
        """registers.py renames rsp before the rule sees the text. That is how the rule once came to match nothing."""
        original = liftfn.promote_regs
        try:
            self.check()
            registers.install(liftfn)
            self.assertIn("_g_rsp", convert("saves")[0])
            self.check()
        finally:
            liftfn.promote_regs = original


class Barriers(unittest.TestCase):
    def test_mfence_stops_loudly(self) -> None:
        body, gaps = convert("barrier")
        self.assertEqual([g[1] for g in gaps], ["mfence"])
        self.assertIn('unsupported:mfence', body)

    def test_the_two_harmless_ones_do_not(self) -> None:
        self.assertEqual(convert("soft_barriers")[1], [])


if __name__ == "__main__":
    unittest.main()
