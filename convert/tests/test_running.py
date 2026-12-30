"""Small functions, converted, compiled and run next to Unicorn: status flags, where the turn is handed over, large groups.

  python -m unittest discover -s convert/tests -v
"""
import pathlib
import random
import struct
import tempfile
import unittest
from typing import Any

import cases
import coop
import engine
import facts
import frames
import hooks
import liveness
import running
from running import DATA, PAGE, STACK, State
from test_converter import Image

# A counter's own test, with something in between that leaves the flags alone. rax counts the rounds.
BETWEEN = [f"{cmp}{kind} xmm0, xmm1" for cmp in ("cmpeq", "cmplt", "cmple", "cmpunord", "cmpneq", "cmpnlt", "cmpnle", "cmpord") for kind in ("ps", "pd", "ss", "sd")] \
    + ["cmpleps xmm0, [rdx]", "cmpltss xmm0, dword ptr [rdx]", "vcmpleps xmm0, xmm0, xmm1", "vcmpltps ymm0, ymm0, ymm1", "vcmpneqss xmm0, xmm0, xmm1", "pcmpeqd xmm0, xmm1",
       "prefetchw [rdx]", "prefetcht0 [rdx]", "prefetchnta [rdx]"]
COUNTS = {f"between{n}": f"xor eax, eax\n1: add eax, 1\nsub ecx, 1\n{x}\njns 1b\nret" for n, x in enumerate(BETWEEN)}
# These do set them, and what the `sub` left does not matter.
SETS = {f"sets{n}": f"sub ecx, 1\n{x}\nsetb al\nsete cl\nmovzx eax, al\nmovzx ecx, cl\nlea eax, [rax+rcx*2]\nret"
        for n, x in enumerate(["comiss xmm0, xmm1", "ucomisd xmm0, xmm1", "ptest xmm0, xmm1", "cmpsd"])}
# An engine's lock for readers and writers: count in; a writer there? count out and pause.
LOCK = "1: lock inc dword ptr [rdx]\ncmp dword ptr [rcx], 0\nje 2f\nlock dec dword ptr [rdx]\npause\njmp 1b\n2: mov eax, [rdx]\nret"
# Waits without a PAUSE, and works through ten bodies whose work lies elsewhere.
WAIT = "1: cmp dword ptr [rcx], 0\njne 1b\nmov eax, 7\nret"
WORK = "xor eax, eax\n1: cmp dword ptr [rcx], 5\nje 3f\n2: add rcx, 4\ncmp dword ptr [rcx], 9\njne 1b\nret\n3: add eax, 1\njmp 2b"


def memory(words: list[int]) -> dict[int, bytes]:
    return {STACK: bytes(running.SIZE), DATA: struct.pack(f"<{len(words)}I", *words).ljust(PAGE, b"\0")}


class Running(unittest.TestCase):
    def setUp(self) -> None:
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)

    def build(self, code: dict[str, str]) -> tuple[Image, frames.FrameLifter, running.Native]:
        img = Image(code)
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        text = '#include "converted.h"\n' + "".join(running.alone(lf, img.at[n]).replace('#include "converted.h"\n', "") for n in code)
        return img, lf, running.Native(pathlib.Path(self.folder.name), text, img.base, [lf.name(img.at[n]) for n in code])

    def same(self, img: Image, lf: frames.FrameLifter, name: str, states: list[State], ends: list[running.End]) -> None:
        code = lf.code_of(img.at[name])
        intel = running.Intel(bytes(img.mem), img.base, code.start, set(code.by))
        for state, mine in zip(states, ends, strict=True):
            real = intel.run(state)
            self.assertIsNotNone(real)
            if real:
                self.assertEqual(real.differences(mine), [])


class Flags(Running):
    def test_what_lies_between_a_count_and_its_test(self) -> None:
        img, lf, native = self.build(COUNTS)
        states = [State({"rcx": k, "rdx": DATA}, memory([1, 2, 3, 4])) for k in (0, 1, 5, 40)]
        ends = native.run(states * len(COUNTS), [n for n in range(len(COUNTS)) for _ in states])
        for n, name in enumerate(COUNTS):
            with self.subTest(BETWEEN[n]):
                mine = ends[4 * n:4 * n + 4]
                self.assertEqual([e.regs["rax"] for e in mine], [1, 2, 6, 41])
                if not BETWEEN[n].startswith("v"):  # Unicorn 2.1.4 has no AVX compare
                    self.same(img, lf, name, states, mine)

    def test_the_ones_that_do_set_them(self) -> None:
        img, lf, native = self.build(SETS)
        chance = random.Random(1)
        states = [State({"rcx": chance.choice([0, 1, 5]), "rsi": DATA, "rdi": DATA + 8}, memory([chance.randrange(3) for _ in range(4)]),
                        xmm=struct.pack("<8f", *(chance.choice([0.0, 1.0, 2.0]) for _ in range(8))).ljust(256, b"\0")) for _ in range(20)]
        ends = native.run(states * len(SETS), [n for n in range(len(SETS)) for _ in states])
        for n, name in enumerate(SETS):
            with self.subTest(name):
                self.same(img, lf, name, states, ends[20 * n:20 * n + 20])
                code = lf.code_of(img.at[name])
                self.assertIn(code.start, lf.flag_liveness(code)[0])


class Turns(Running):
    def test_a_lock_is_free_while_its_waiter_pauses(self) -> None:
        _, _, native = self.build({"lock": LOCK, "wait": WAIT})
        # A writer is there (first number). It leaves when it gets the turn, and sees how many readers are counted in.
        state = State({"rcx": DATA, "rdx": DATA + 4}, memory([1, 0]))
        end, = native.run([state], 0, waiting=1, watched=DATA + 4, released=DATA)
        self.assertEqual((end.yields, end.seen, end.regs["rax"]), (1, 0, 1))
        end, = native.run([State({"rcx": DATA}, memory([1, 0]))], 1, waiting=1, watched=DATA + 4, released=DATA)
        self.assertEqual((end.yields, end.regs["rax"]), (1, 7))

    def test_work_does_not_give_up_the_turn(self) -> None:
        img, lf, native = self.build({"work": WORK})
        state = State({"rcx": DATA}, memory([5, 1, 5, 5, 2, 5, 9]))
        end, = native.run([state], 0, waiting=1, watched=DATA, released=DATA + 0x100)
        self.assertEqual((end.yields, end.regs["rax"]), (0, 4))
        self.same(img, lf, "work", [state], [end])


# The kinds of change that rules make: a whole answer, a jump always, never, or to another place, a limit, a compare.
RULES = {
    "answer": ("mov eax, [rcx]\nadd eax, 5\nret", 0, "31c0c390"),
    "always": ("cmp ecx, 3\nja 1f\nmov eax, 1\nret\n1: mov eax, 2\nret", 3, "eb"),
    "never": ("cmp ecx, 5\n.byte 0x0f, 0x85, 6, 0, 0, 0\nmov eax, 1\nret\nmov eax, 2\nret", 3, "909090909090"),
    "elsewhere": ("test ecx, ecx\njne 1f\nmov eax, 1\nret\n1: mov eax, 2\nret\nmov eax, 3\nret", 2, "eb0c"),
    "limit": ("cmp ecx, 2\nja 1f\nmov eax, 1\nret\n1: mov eax, 2\nret", 2, "04"),
    "compare": ("cmp ecx, 2\njne 1f\nmov eax, 1\nret\n1: mov eax, 2\nret", 0, "83f90174"),
}
WANTED = {  # rcx from 0 to 6, small groups and large ones
    "always": ([1, 1, 1, 1, 2, 2, 2], [2] * 7), "never": ([2, 2, 2, 2, 2, 1, 2], [1] * 7), "elsewhere": ([1] + [2] * 6, [3] * 7),
    "limit": ([1, 1, 1, 2, 2, 2, 2], [1, 1, 1, 1, 1, 2, 2]), "compare": ([2, 2, 1, 2, 2, 2, 2], [1, 2, 1, 1, 1, 1, 1]),
}


class LargeGroups(Running):
    def lifter(self, code: dict[str, str]) -> frames.FrameLifter:
        lf = frames.FrameLifter(Image(code))
        facts.gather(lf)
        return lf

    def rules(self, lf: frames.FrameLifter, *lines: str, sha: str = "5" * 64) -> list[coop.Rule]:
        file = pathlib.Path(self.folder.name) / "rules.txt"
        file.write_text("\n".join([f"[small.dll {sha}]", *lines]))
        return coop.rules_for(file, lf.img)

    def test_every_kind_of_rule(self) -> None:
        code = {n: b for n, (b, _, _) in RULES.items()}
        lf = self.lifter(code)
        at = lf.img.at
        lines = [f"{at[n] + k:x} {lf.img.file_bytes(at[n] + k, len(new) // 2).hex()} {new} test" for n, (_, k, new) in RULES.items()]
        lf.twins = coop.twins(self.rules(lf, *lines), lf)
        coop.agree(lf)
        text = '#include "converted.h"\n' + "".join(running.alone(lf, at[n]).replace('#include "converted.h"\n', "") for n in code)
        native = running.Native(pathlib.Path(self.folder.name), text, lf.img.base, [lf.name(at[n]) for n in code])
        for n, name in enumerate(code):
            for large in (0, 1):
                with self.subTest(name, large=large):
                    if name == "answer":
                        end, = native.run([State({"rcx": DATA}, memory([10]))], n, large)
                        self.assertEqual((end.regs["rax"], end.asked), ((15, 0)[large], 1))
                        continue
                    ends = native.run([State({"rcx": k}, memory([0])) for k in range(7)], n, large)
                    self.assertEqual([e.regs["rax"] for e in ends], WANTED[name][large])

    def test_the_function_itself_stays_as_it_was(self) -> None:
        lf = self.lifter({"always": RULES["always"][0]})
        before = running.alone(lf, 0)
        lf.twins = coop.twins(self.rules(lf, "3 77 eb test"), lf)
        after = running.alone(lf, 0)
        body = before[before.index("NONE uint64_t g_0("):]
        self.assertIn(body.replace("_0(", f"_{lf.name(coop.STOCK)}("), after)
        self.assertNotIn(coop.ASK, before)

    def test_a_rule_for_going_on_asks_its_own_question(self) -> None:
        lf = self.lifter({"always": RULES["always"][0]})
        lf.twins = coop.twins(self.rules(lf, "goes-on 3 77 eb test"), lf)
        after = running.alone(lf, 0)
        self.assertIn(f"if({coop.GOES_ON}())", after)
        self.assertNotIn(coop.ASK, after)
        with self.subTest("two questions in one function"), self.assertRaises(coop.BadRule):
            coop.twins(self.rules(lf, "goes-on 3 77 eb x", "3 77 eb x"), lf)

    def test_anything_wrong_ends_the_build(self) -> None:
        code = {"always": RULES["always"][0], "caller": "call always\nret", "loose": "mov eax, ebx\nret"}
        lf = self.lifter(code)
        at = lf.img.at
        for why, line, sha in (("a wrong byte", "3 76 eb x", "5"), ("another file", "3 77 eb x", "6"), ("lengths", "3 77 ebeb x", "5"), ("no change", "3 77 77 x", "5"),
                               ("no hex", "3 zz eb x", "5"), ("too few words", "3 77 eb", "5"), ("never run", f"{at['always'] + 16:x} 0000 9090 x", "5"),
                               ("goes to no function", f"{at['caller']:x} {lf.img.file_bytes(at['caller'], 5).hex()} e800000100 x", "5")):
            with self.subTest(why), self.assertRaises(coop.BadRule):
                coop.twins(self.rules(lf, line, sha=sha * 64), lf)
        with self.subTest("a hook at the same function"), self.assertRaises(coop.BadRule):
            lf.hooks = hooks.Hooks(functions={at["always"]: 9})
            coop.twins(self.rules(lf, "3 77 eb x"), lf)
        with self.subTest("changes a register it has to keep"), self.assertRaises(coop.BadRule):
            lf = self.lifter(code)
            lf.twins = coop.twins(self.rules(lf, "3 7709 89c3 x"), lf)
            coop.agree(lf)


class Round2Execution(Running):
    def test_s4_div_and_idiv_16_32_64_match_unicorn(self) -> None:
        img, lf, native = self.build(cases.DIV_CASES)
        mem = memory([0])
        inputs: dict[str, list[tuple[int, int, int]]] = {
            "div16": [(100, 0, 7), (0xFFFF, 0x0000, 1), (0xFFFF, 0x0005, 6), (0x1234, 0x0003, 0x10)],
            "idiv16": [(100, 0, 7), (0xFFFF, 0xFFFF, 1), (0x8000, 0xFFFF, 1), (0xFFFF, 0xFFFF, 0xFFFF), (0xFE00, 0xFFFF, 7)],
            "div32": [(100, 0, 7), (0xFFFFFFFF, 0, 1), (0x12345678, 5, 9), (0, 1, 2)],
            "idiv32": [(100, 0, 7), (0xFFFFFFFF, 0xFFFFFFFF, 1), (0x80000000, 0xFFFFFFFF, 1), (0xFFFFFF9C, 0xFFFFFFFF, 7), (0x12345678, 0xFFFFFFFF, 0xFFFFFFFD)],
            "div64": [(100, 0, 7), (0xFFFFFFFFFFFFFFFF, 0, 1), (0x123456789ABCDEF0, 0, 0x12345), (0x123456789ABCDEF0, 5, 9)],
            "idiv64": [
                (100, 0, 7),
                (0xFFFFFFFFFFFFFFFF, 0xFFFFFFFFFFFFFFFF, 1),
                (0x8000000000000000, 0xFFFFFFFFFFFFFFFF, 1),
                (0xFFFFFFFFFFFFFF9C, 0xFFFFFFFFFFFFFFFF, 7),
                (0x123456789ABCDEF0, 3, 9),
                (0xFFFFFFFF00000000, 0xFFFFFFFFFFFFFFFE, 7),
            ],
        }
        names = list(cases.DIV_CASES)
        for idx, name in enumerate(names):
            states = [State({"rcx": a, "r8": d, "r9": b}, mem) for a, d, b in inputs[name]]
            with self.subTest(name):
                ends = native.run(states, idx)
                self.same(img, lf, name, states, ends)
        # Overflow & divide-by-zero must stop via y0_fault (exit 70), never crash/SIGFPE.
        faults = [
            ("div16", (10, 0, 0)),
            ("div16", (0, 1, 1)),
            ("idiv16", (0x8000, 0xFFFF, 0xFFFF)),  # INT16_MIN / -1
            ("idiv16", (0x0000, 0x8000, 0xFFFF)),  # INT32_MIN / -1
            ("div32", (10, 0, 0)),
            ("div32", (0, 1, 1)),
            ("idiv32", (0x80000000, 0xFFFFFFFF, 0xFFFFFFFF)),  # INT32_MIN / -1
            ("idiv32", (0, 0x80000000, 0xFFFFFFFF)),  # INT64_MIN / -1
            ("div64", (10, 0, 0)),
            ("idiv64", (0x8000000000000000, 0xFFFFFFFFFFFFFFFF, 0xFFFFFFFFFFFFFFFF)),  # INT64_MIN / -1
            ("idiv64", (0, 0x8000000000000000, 0xFFFFFFFFFFFFFFFF)),  # INT128_MIN / -1
        ]
        for name, (a, d, b) in faults:
            with self.subTest("fault", name=name), self.assertRaisesRegex(AssertionError, r"exit 70: fault"):
                native.run([State({"rcx": a, "r8": d, "r9": b}, mem)], names.index(name))

    def test_s5_rep_movs_and_stos_forward_overlap_backward_zero(self) -> None:
        code = {
            "movsb": "mov rsi, r8\nmov rdi, r9\nrep movsb\nmov rax, rdi\nxor rax, rsi\nret",
            "movsd": "mov rsi, r8\nmov rdi, r9\nrep movsd\nmov rax, rdi\nxor rax, rsi\nret",
            "movsq": "mov rsi, r8\nmov rdi, r9\nrep movsq\nmov rax, rdi\nxor rax, rsi\nret",
            "movsb_back": "mov rsi, r8\nmov rdi, r9\nstd\nrep movsb\ncld\nmov rax, rdi\nxor rax, rsi\nret",
            "stosb": "mov rdi, r8\nmov eax, r9d\nrep stosb\nmov rax, rdi\nret",
            "stosd": "mov rdi, r8\nmov eax, r9d\nrep stosd\nmov rax, rdi\nret",
            "stosq": "mov rdi, r8\nmov rax, r9\nrep stosq\nmov rax, rdi\nret",
            "stosd_back": "mov rdi, r8\nmov eax, r9d\nstd\nrep stosd\ncld\nmov rax, rdi\nret",
        }
        img, lf, native = self.build(code)
        buf = bytes((i * 13 + 7) & 0xFF for i in range(256)).ljust(PAGE, b"\0")
        mem = {STACK: bytes(running.SIZE), DATA: buf}
        # Disjoint forward, overlapping forward (pattern fill rdi=rsi+1 and rdi=rsi+4), overlapping rdi<rsi, self-copy, zero count with NULL ptrs.
        mov_tests = [
            ("movsb", [
                State({"rcx": 19, "r8": DATA, "r9": DATA + 64}, mem),
                State({"rcx": 16, "r8": DATA, "r9": DATA + 1}, mem),  # forward overlapping pattern fill
                State({"rcx": 16, "r8": DATA + 4, "r9": DATA}, mem),  # overlapping rdi < rsi
                State({"rcx": 16, "r8": DATA, "r9": DATA}, mem),      # identical src == dst
                State({"rcx": 0, "r8": 0, "r9": 0}, mem),             # zero count with NULL
            ]),
            ("movsd", [
                State({"rcx": 8, "r8": DATA, "r9": DATA + 64}, mem),
                State({"rcx": 8, "r8": DATA, "r9": DATA + 4}, mem),   # forward overlapping pattern fill
                State({"rcx": 0, "r8": 0, "r9": 0}, mem),
            ]),
            ("movsq", [
                State({"rcx": 4, "r8": DATA, "r9": DATA + 64}, mem),
                State({"rcx": 4, "r8": DATA, "r9": DATA + 8}, mem),
            ]),
            ("movsb_back", [
                State({"rcx": 12, "r8": DATA + 20, "r9": DATA + 90}, mem),
                State({"rcx": 8, "r8": DATA + 20, "r9": DATA + 19}, mem),
            ]),
            ("stosb", [
                State({"rcx": 23, "r8": DATA + 32, "r9": 0xAB}, mem),
                State({"rcx": 23, "r8": DATA + 32, "r9": 0}, mem),
                State({"rcx": 0, "r8": 0, "r9": 0xFF}, mem),
            ]),
            ("stosd", [
                State({"rcx": 8, "r8": DATA + 32, "r9": 0}, mem),
                State({"rcx": 8, "r8": DATA + 32, "r9": 0x12345678}, mem),
                State({"rcx": 0, "r8": 0, "r9": 1}, mem),
            ]),
            ("stosq", [
                State({"rcx": 4, "r8": DATA + 32, "r9": 0}, mem),
                State({"rcx": 4, "r8": DATA + 32, "r9": 0x0102030405060708}, mem),
            ]),
            ("stosd_back", [
                State({"rcx": 6, "r8": DATA + 64, "r9": 0xCAFEBABE}, mem),
            ]),
        ]
        names = list(code)
        for name, states in mov_tests:
            with self.subTest(name):
                ends = native.run(states, names.index(name))
                self.same(img, lf, name, states, ends)

    def test_s10_locked_rmw_aligned_and_unaligned_match_unicorn(self) -> None:
        img, lf, native = self.build(cases.LOCK_CASES)
        names = list(cases.LOCK_CASES)
        mem = {STACK: bytes(running.SIZE), DATA: struct.pack("<8I", 0, 0xFFFFFFFF, 0x7FFFFFFF, 0x80000000, 1, 0x12345678, 0xABCDEF01, 0x0000FFFF).ljust(PAGE, b"\0")}
        for idx, name in enumerate(names):
            # Test both aligned (DATA + 4*k) and unaligned (DATA + 3, DATA + 5) addresses!
            states = [
                State({"rcx": DATA + off, "rdx": val}, mem)
                for off in (0, 4, 8, 12, 16, 3, 5)
                for val in (1, 0xFFFFFFFF, 0x80000000, 0x12345678)
            ]
            with self.subTest(name):
                ends = native.run(states, idx)
                self.same(img, lf, name, states, ends)

    def test_c06_page_end_narrow_loads_do_not_overread(self) -> None:
        code = {
            "cmpss_end": "cmpltss xmm0, dword ptr [rcx]\nmovd eax, xmm0\nret",
            "cmpsd_end": "cmpeqsd xmm0, qword ptr [rcx]\nmovq rax, xmm0\nret",
            "cvtps2pd_end": "cvtps2pd xmm0, qword ptr [rcx]\nmovq rax, xmm0\nret",
            "cvtdq2pd_end": "cvtdq2pd xmm0, qword ptr [rcx]\nmovq rax, xmm0\nret",
        }
        img, lf, native = self.build(code)
        page = bytearray(PAGE)
        struct.pack_into("<f", page, PAGE - 4, 2.5)
        struct.pack_into("<d", page, PAGE - 8, 3.25)
        mem_f = {STACK: bytes(running.SIZE), DATA: bytes(page)}
        page_i = bytearray(PAGE)
        struct.pack_into("<ii", page_i, PAGE - 8, -42, 1337)
        mem_i = {STACK: bytes(running.SIZE), DATA: bytes(page_i)}
        page_2f = bytearray(PAGE)
        struct.pack_into("<ff", page_2f, PAGE - 8, 1.5, -2.5)
        mem_2f = {STACK: bytes(running.SIZE), DATA: bytes(page_2f)}
        xmm_in = struct.pack("<2d", 3.25, 0.0).ljust(256, b"\0")
        xmm_f = struct.pack("<4f", 1.0, 0.0, 0.0, 0.0).ljust(256, b"\0")
        for idx, (name, addr, mem, xmm, want_u64) in enumerate((
            ("cmpss_end", DATA + PAGE - 4, mem_f, xmm_f, 0xFFFFFFFF),
            ("cmpsd_end", DATA + PAGE - 8, mem_f, xmm_in, 0xFFFFFFFFFFFFFFFF),
            ("cvtps2pd_end", DATA + PAGE - 8, mem_2f, bytes(256), struct.unpack("<Q", struct.pack("<d", 1.5))[0]),
            ("cvtdq2pd_end", DATA + PAGE - 8, mem_i, bytes(256), struct.unpack("<Q", struct.pack("<d", -42.0))[0]),
        )):
            with self.subTest(name):
                states = [State({"rcx": addr}, mem, xmm=xmm)]
                ends = native.run(states, idx)
                self.assertEqual(ends[0].regs["rax"], want_u64)
                # Also compare against Unicorn away from the page boundary (Unicorn's QEMU SSE decoder over-reads 16B on cvt*2pd).
                mid = bytearray(PAGE)
                mid[16:24] = mem[DATA][PAGE - 8:PAGE]
                mid_addr = DATA + 20 if name == "cmpss_end" else DATA + 16
                mid_states = [State({"rcx": mid_addr}, {STACK: bytes(running.SIZE), DATA: bytes(mid)}, xmm=xmm)]
                mid_ends = native.run(mid_states, idx)
                self.same(img, lf, name, mid_states, mid_ends)

    def test_s3_jump_table_execution_in_bounds_and_oob(self) -> None:
        src = (
            "cmp ecx, 5\nja 9f\n"
            "lea r10, [rip+tbl]\n"
            "movsxd rax, ecx\n"
            "movsxd rdx, dword ptr [r10+rax*4]\n"
            "add rdx, r10\njmp rdx\n"
            "1: mov eax, 11\nret\n"
            "2: mov eax, 22\nret\n"
            "3: mov eax, 33\nret\n"
            "4: mov eax, 44\nret\n"
            "5: mov eax, 55\nret\n"
            "6: mov eax, 66\nret\n"
            "9: mov eax, 99\nret\n"
            ".p2align 2\ntbl: .long 1b-tbl, 2b-tbl, 3b-tbl, 4b-tbl, 5b-tbl, 6b-tbl"
        )
        img: Any = Image({"sw": src})
        img.is_ro = lambda _: True
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        text = running.alone(lf, img.at["sw"])
        self.assertIn("switch((uint32_t)_ix)", text)
        native = running.Native(pathlib.Path(self.folder.name), text, img.base, [lf.name(img.at["sw"])])
        mem = {STACK: bytes(running.SIZE), DATA: bytes(PAGE)}
        # Map the image bytes at img.base so the guest memory load in `mov edx, [r10+rax*4+tbl]` works!
        img_page, img_bytes = running.pages(img.base, bytes(img.mem))
        mem[img_page] = img_bytes
        states = [State({"rcx": k}, mem) for k in (0, 1, 2, 3, 4, 5, 6, 0x1_0000_0000, 0xFFFFFFFF)]
        ends = native.run(states, 0)
        self.assertEqual([e.regs["rax"] for e in ends], [11, 22, 33, 44, 55, 66, 99, 11, 99])
        # Unicorn already maps the image page; compare stack/data/registers against Unicorn.
        uc_mem = {STACK: bytes(running.SIZE), DATA: bytes(PAGE)}
        uc_states = [State({"rcx": k}, uc_mem) for k in (0, 1, 2, 3, 4, 5, 6, 0x1_0000_0000, 0xFFFFFFFF)]
        uc_ends = [running.End(e.regs, e.xmm0, e.calls, {k: v for k, v in e.memory.items() if k != img_page}) for e in ends]
        self.same(img, lf, "sw", uc_states, uc_ends)

    def test_c08_x87_tag_word_runtime(self) -> None:
        # Read Y0_FTW(c) via a tiny C wrapper to verify ffree / ffreep / emms leave FCW untouched and update tag word.
        code = {
            "do_ffree": "fld1\nfld1\nffree st(1)\nret",
            "do_ffreep": "fld1\nfld1\nffreep st(0)\nret",
            "do_emms": "fld1\nfld1\nemms\nret",
        }
        img = Image(code)
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        text = '#include "converted.h"\n' + "".join(running.alone(lf, img.at[n]).replace('#include "converted.h"\n', "") for n in code)
        wrap = (
            "static void check_x87(y0_ctx *c, uint64_t which) {"
            f"  if (which == 0) f_{lf.name(img.at['do_ffree'])}(c);"
            f"  else if (which == 1) f_{lf.name(img.at['do_ffreep'])}(c);"
            f"  else f_{lf.name(img.at['do_emms'])}(c);"
            "  c->rax = ((uint64_t)Y0_FTW(c)) | ((uint64_t)Y0_FCW(c) << 16) | ((uint64_t)Y0_FTOP(c) << 32);"
            "}\n"
            + "".join(f"void f_999{k}(y0_ctx *c) {{ check_x87(c, {k}); c->rsp += 8; }}\n" for k in range(3))
        )
        native = running.Native(pathlib.Path(self.folder.name), text + wrap, img.base, ["9990", "9991", "9992"])
        mem = memory([0])
        r0, = native.run([State({}, mem)], 0)
        r1, = native.run([State({}, mem)], 1)
        r2, = native.run([State({}, mem)], 2)
        # Initial FTOP=0; two pushes put values at phys 7 and phys 6 (FTOP=6).
        # do_ffree st(1): phys (6+1)&7 = 7 cleared (empty=11), phys 6 remains valid (00) -> FTW = 0xffff & ~(3<<12) = 0xcfff, FTOP=6, FCW=0x27f
        self.assertEqual((r0.regs["rax"] & 0xFFFF, (r0.regs["rax"] >> 16) & 0xFFFF, r0.regs["rax"] >> 32), (0xCFFF, 0x27F, 6))
        # do_ffreep st(0): phys 6 cleared + pop -> FTOP=7, phys 7 remains valid (00) -> FTW = 0xffff & ~(3<<14) = 0x3fff, FTOP=7, FCW=0x27f
        self.assertEqual((r1.regs["rax"] & 0xFFFF, (r1.regs["rax"] >> 16) & 0xFFFF, r1.regs["rax"] >> 32), (0x3FFF, 0x27F, 7))
        # do_emms: all 8 tags empty -> FTW = 0xffff, FCW=0x27f
        self.assertEqual((r2.regs["rax"] & 0xFFFF, (r2.regs["rax"] >> 16) & 0xFFFF), (0xFFFF, 0x27F))

    def test_s1_inline_direct_table_and_cached_import_slot(self) -> None:
        code = {
            "target_direct": "addss xmm0, xmm1\nmov eax, edx\nadd eax, 10\nret",
            "target_id": "ret",  # identity fn(float x) -> float: never writes xmm0!
            "target_inherits": "mov rax, rbx\nret",  # inherits rbx -> MUST stay NULL in y0_direct_small[]
            "caller_ind": (
                "sub rsp, 0x38\n"
                "movaps [rsp+0x20], xmm6\n"
                "movaps xmm6, xmm2\n"  # caller saves/restores xmm6 properly; fast path keeps xmm6 live without spill to c->xmm[6]
                "call rcx\n"
                "addss xmm0, xmm6\n"
                "movaps xmm6, [rsp+0x20]\n"
                "add rsp, 0x38\nret"
            ),
            "caller_tail": (
                "sub rsp, 0x38\n"
                "movaps [rsp+0x20], xmm6\n"
                "movaps xmm6, xmm2\n"
                "movaps xmm6, [rsp+0x20]\n"
                "add rsp, 0x38\n"
                "jmp rcx"
            ),
            "caller_imp": (
                "sub rsp, 0x28\n"
                "call qword ptr [rip+0x200]\n"
                "mov r8, rax\n"
                "call qword ptr [rip+0x1f7]\n"  # same IAT slot (offset 0x200 from first call's end)
                "add rax, r8\n"
                "add rsp, 0x28\nret"
            ),
        }
        # Assemble caller_imp cleanly with a fixed label for the IAT slot.
        code["caller_imp"] = (
            "sub rsp, 0x28\n"
            "call qword ptr [rip+iat_slot]\n"
            "mov r8, rax\n"
            "call qword ptr [rip+iat_slot]\n"
            "add rax, r8\n"
            "add rsp, 0x28\nret\n"
            ".p2align 3\niat_slot: .quad 0"
        )
        img: Any = Image(code)
        # Register the exact address referenced by the RIP-relative calls inside caller_imp as an import.
        lf = frames.FrameLifter(img)
        imp_code = lf.code_of(img.at["caller_imp"])
        imp_slots = [lf.slot(i) for i in imp_code.insns if i.mnemonic == "call"]
        self.assertEqual(len(set(imp_slots)), 1)
        iat_va = imp_slots[0]
        assert iat_va is not None
        img.imports[iat_va] = ("win.dll", "GetVal")
        facts.gather(lf)
        self.assertTrue(lf.facts[img.at["target_inherits"]].inherits)
        self.assertFalse(lf.facts[img.at["target_direct"]].inherits)
        # Draft all functions with direct_slot enabled (whole-image S-1 mode).
        kept, shapes = [], {}
        for n in code:
            k, s = engine.forms(lf, img.at[n])
            kept += k
            shapes.update(s)
        live = liveness.Engine(shapes, set())
        live.settle()
        live.direct_slot = (0, img.base, "small")
        body_parts = [engine.text_of(live, *k) for k in kept]
        text = engine.shard_text(body_parts, lf)
        self.assertIn("y0_direct_small[", text)
        self.assertIn("hn_slot_tables[0]", text)
        self.assertIn("y0_imp_", text)
        self.assertIn("__atomic_load_n(&_ic.va,__ATOMIC_ACQUIRE)", text)
        self.assertIn("__atomic_store_n(&_ic.va,_ct,__ATOMIC_RELEASE)", text)
        self.assertIn("__atomic_store_n(&_ic.fn,_f,__ATOMIC_RELAXED)", text)
        # Build dense + y0_direct_small[] matching engine.table() invariants!
        rows = sorted(img.at.values())
        first, last = rows[0], rows[-1]
        dense = [0] * (last - first + 1)
        for idx, rva in enumerate(rows):
            dense[rva - first] = idx + 1
        direct_entries = []
        for rva in rows:
            nm = lf.name(rva)
            ok = shapes["f_" + nm].direct and not lf.facts[rva].custom and not lf.facts[rva].inherits
            direct_entries.append(f"g_{nm}" if ok else "(y0_converted*)0")
        self.assertEqual(direct_entries[rows.index(img.at["target_inherits"])], "(y0_converted*)0")
        extra = (
            f"static const uint32_t test_dense[{len(dense)}] = {{{','.join(map(str, dense))}}};\n"
            f"y0_converted *const y0_direct_small[{len(rows)}] = {{{','.join(direct_entries)}}};\n"
            "static uint64_t guest_lookups = 0;\n"
            "static void imp_a(y0_ctx *c) { c->rax = 100 + guest_lookups; c->rsp += 8; }\n"
            "static void imp_b(y0_ctx *c) { c->rax = 500 + guest_lookups; c->rsp += 8; }\n"
            "static void (*my_lookup(uint64_t va))(y0_ctx *) {\n"
            "  guest_lookups++;\n"
            "  if (va == 0x5A0100000010ULL) return imp_a;\n"
            "  if (va == 0x5A0100000020ULL) return imp_b;\n"
            "  return 0;\n"
            "}\n"
        )
        init_call = (
            f"hn_slot_tables[0].dense = test_dense; hn_slot_tables[0].base = 0x{img.base:x}ULL;"
            f"hn_slot_tables[0].first = {first}u; hn_slot_tables[0].len = {len(dense)}u;"
            "custom_guest_fn = my_lookup;"
        )
        names = [lf.name(img.at[n]) for n in code]
        native = running.Native(pathlib.Path(self.folder.name), text, img.base, names, extra=extra, init_call=init_call)
        img_page, img_bytes = running.pages(img.base, bytes(img.mem))
        mem = {STACK: bytes(running.SIZE), DATA: bytes(PAGE), img_page: img_bytes}
        xmm = struct.pack("<4f4f4f", 1.5, 0.0, 0.0, 0.0, 2.25, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0).ljust(256, b"\0")
        # 1) Direct fast path to target_direct: 0 y0_dispatch calls! Result = (1.5 + 2.25) + 4.0 = 7.75, rax = 7 + 10 = 17.
        end_dir, = native.run([State({"rcx": img.base + img.at["target_direct"], "rdx": 7}, mem, xmm=xmm)], list(code).index("caller_ind"))
        self.assertEqual(end_dir.calls, [])
        self.assertEqual(end_dir.regs["rax"], 17)
        self.assertEqual(struct.unpack_from("<f", end_dir.xmm0, 0)[0], 7.75)
        # 2) Direct fast path to identity function target_id (never writes xmm0!): xmm0 must stay 1.5, + xmm6 (4.0) = 5.5!
        end_id, = native.run([State({"rcx": img.base + img.at["target_id"], "rax": 42}, mem, xmm=xmm)], list(code).index("caller_ind"))
        self.assertEqual(end_id.calls, [])
        self.assertEqual(struct.unpack_from("<f", end_id.xmm0, 0)[0], 5.5)
        # 3) Tail-call fast path to target_direct: 0 y0_dispatch calls!
        end_tail, = native.run([State({"rcx": img.base + img.at["target_direct"], "rdx": 9}, mem, xmm=xmm)], list(code).index("caller_tail"))
        self.assertEqual(end_tail.calls, [])
        self.assertEqual(end_tail.regs["rax"], 19)
        self.assertEqual(struct.unpack_from("<f", end_tail.xmm0, 0)[0], 3.75)
        # 4) Slow path fallback for target_inherits (NULL in y0_direct_small[]) -> hits y0_dispatch stand_in!
        end_inh, = native.run([State({"rcx": img.base + img.at["target_inherits"]}, mem, answers=[77], xmm=xmm)], list(code).index("caller_ind"))
        self.assertEqual(len(end_inh.calls), 1)
        self.assertEqual(end_inh.calls[0][0], img.base + img.at["target_inherits"])
        self.assertEqual(end_inh.regs["rax"], 77)
        # 5) Slow path fallback for unknown out-of-range target -> hits y0_dispatch stand_in!
        end_unk, = native.run([State({"rcx": 0x5A01_0000_0090}, mem, answers=[88], xmm=xmm)], list(code).index("caller_ind"))
        self.assertEqual(len(end_unk.calls), 1)
        self.assertEqual(end_unk.calls[0][0], 0x5A01_0000_0090)
        # 6) IAT inline cache: 2 calls to same VA -> only 1 hn_guest_function lookup (101 + 101 = 202);
        #    then change IAT slot to second VA -> 2nd lookup (502 + 502 = 1004);
        #    then change IAT slot to unknown VA -> falls back to y0_dispatch (2 calls)!
        def mem_with_iat(va: int) -> dict[int, bytes]:
            b = bytearray(img_bytes)
            struct.pack_into("<Q", b, iat_va - img_page, va)
            return {STACK: bytes(running.SIZE), DATA: bytes(PAGE), img_page: bytes(b)}

        ends_imp = native.run(
            [
                State({}, mem_with_iat(0x5A01_0000_0010)),
                State({}, mem_with_iat(0x5A01_0000_0020)),
                State({}, mem_with_iat(0x5A01_0000_0030), answers=[30, 40]),
                State({}, mem_with_iat(0), answers=[5, 6]),
            ],
            list(code).index("caller_imp"),
        )
        self.assertEqual((ends_imp[0].regs["rax"], ends_imp[0].calls), (202, []))
        self.assertEqual((ends_imp[1].regs["rax"], ends_imp[1].calls), (1004, []))
        self.assertEqual((ends_imp[2].regs["rax"], len(ends_imp[2].calls)), (70, 2))
        self.assertEqual((ends_imp[3].regs["rax"], len(ends_imp[3].calls)), (11, 2))


if __name__ == "__main__":
    unittest.main()
