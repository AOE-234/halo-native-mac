"""Tests that need no game: the rules about stack frames, wait loops, and the hook list. No Intel code is run.

  python -m unittest discover -s convert/tests -v
"""
import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from typing import Any

HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE)]

import cases
import compile as compiling
import coop
import engine
import facts
import frames
import hooks
import idle
import liveness
import waits
from capstone import x86_const as X

BASE = 0x140000000


def assemble(code: dict[str, str]) -> tuple[bytes, dict[str, int]]:
    text = ".intel_syntax noprefix\n.text\n" + "".join(f".p2align 4, 0xcc\n{n}:\n{body}\n{n}_end:\n" for n, body in code.items())
    with tempfile.TemporaryDirectory() as folder:
        obj = f"{folder}/code.o"
        subprocess.run(["clang", "-target", "x86_64-linux-gnu", "-x", "assembler", "-c", "-", "-o", obj], input=text, text=True, check=True)
        elf = pathlib.Path(obj).read_bytes()
    at, = struct.unpack_from("<Q", elf, 40)
    _, count, names = struct.unpack_from("<HHH", elf, 58)
    sections = [struct.unpack_from("<IIQQQQIIQQ", elf, at + 64 * k) for k in range(count)]

    def word(table: int, k: int) -> str:
        start = sections[table][4] + k
        return elf[start:elf.index(b"\0", start)].decode()

    by_name = {word(names, s[0]): s for s in sections}
    if any(n.startswith(".rela.text") for n in by_name):
        raise AssertionError("the assembler left addresses open")
    text_at, table = by_name[".text"], by_name[".symtab"]
    symbols = {}
    for k in range(table[4], table[4] + table[5], 24):
        name, _, _, _, value, _ = struct.unpack_from("<IBBHQQ", elf, k)
        symbols[word(table[6], name)] = value
    return elf[text_at[4]:text_at[4] + text_at[5]], symbols


class Image:
    """The little of image.Image that converting one function needs."""

    def __init__(self, code: dict[str, str]) -> None:
        self.bytes, symbols = assemble(code)
        self.base, self.name_off, self.imports = BASE, 0, {}
        self.name, self.sha256, self.mem, self.size = "small.dll", "5" * 64, bytearray(self.bytes), len(self.bytes)
        self.text = (".text", 0, len(self.bytes), 0x20000000)
        self.at = {n: symbols[n] for n in code}
        self.starts = [{"start": symbols[n], "end": symbols[n + "_end"], "unwind": {"flags": 0}, "chunks": []} for n in code]

    def code(self, va: int, n: int) -> bytes:
        return bytes(self.mem[va - BASE:va - BASE + n])

    def file_bytes(self, rva: int, n: int) -> bytes:
        return self.bytes[rva:rva + n]

    def is_ro(self, _rva: int) -> bool:
        return False

    def in_text(self, va: int) -> bool:
        return 0 <= va - BASE < len(self.bytes)

    def u32(self, rva: int) -> int:
        return struct.unpack_from("<I", self.bytes, rva)[0]

    def functions(self) -> Any:
        return self.starts, 0, 0


def inside(group: dict[str, str]) -> dict[str, str]:
    return {n: f"{cases.OPEN}\n{b}\n{cases.CLOSE}" for n, b in group.items()}


WAYS_OUT = {f"recheck {n}": b for n, b in inside(cases.RECHECK).items()} | {f"step0 {n}": b for n, b in inside(cases.WAYS_OUT | cases.MORE_WAYS).items()} \
    | {f"gap {n}": b for n, b in cases.GAPS.items()}
CALM = {f"recheck {n}": b for n, b in inside(cases.RECHECK_CALM).items()} | {f"step0 {n}": b for n, b in inside(cases.CALM).items() if n != "calm_slot"}
OTHERS = {**cases.NOT_LOCAL, **cases.FROM_THE_REAL_STACK, **cases.LOCAL, **{n: b for n, (b, _) in cases.LOOPS.items()}}
CODE = {**cases.CALLED, **{n.replace(" ", "."): b for n, b in (WAYS_OUT | CALM).items()}, **OTHERS}
IMAGE = Image(CODE)
LIFTER = frames.FrameLifter(IMAGE)
facts.gather(LIFTER)


def lifter() -> frames.FrameLifter:
    lf = frames.FrameLifter(IMAGE)
    lf.facts = LIFTER.facts
    return lf


def proofs(name: str, lf: Any = None) -> tuple[bool, Any]:
    """Whether no other thread can reach the frame, and how it goes into C variables, if it does."""
    lf = lf or lifter()
    code = lf.code_of(IMAGE.at[name.replace(" ", ".")])
    return bool(lf.private_insns(code, False)), lf.plan(code, False)


class Escapes(unittest.TestCase):
    def test_the_lists_are_whole(self) -> None:
        self.assertEqual((len(cases.RECHECK), len(cases.RECHECK_CALM), len(cases.WAYS_OUT), len(cases.MORE_WAYS)), (107, 5, 18, 51))

    def test_every_way_out_is_seen(self) -> None:
        for name in WAYS_OUT:
            with self.subTest(name):
                private, plan = proofs(name)
                self.assertFalse(private)
                if name.startswith("gap callee_publishes"):  # only in the callee's own arguments: those stay on the real stack
                    self.assertTrue(plan is None or plan.real)
                elif not name.startswith("gap fx") and name != "gap xsave":
                    self.assertIsNone(plan)

    def test_calm_frames_are_private(self) -> None:
        for name in CALM:
            with self.subTest(name):
                self.assertTrue(proofs(name)[0])

    def test_answers_do_not_depend_on_the_order_of_asking(self) -> None:
        names = [*WAYS_OUT, *CALM]
        alone = {n: proofs(n)[0] for n in names}
        for order in (names, names[::-1]):
            lf = lifter()
            self.assertEqual([n for n in order if proofs(n, lf)[0] != alone[n]], [])


class Frames(unittest.TestCase):
    def test_frames_that_cannot_be_variables(self) -> None:
        for name in cases.NOT_LOCAL:
            with self.subTest(name):
                self.assertIsNone(proofs(name)[1])

    def test_loads_that_need_the_real_stack(self) -> None:
        for name in cases.FROM_THE_REAL_STACK:
            with self.subTest(name):
                plan = proofs(name)[1]
                self.assertTrue(plan is not None and plan.through and max(plan.memory) in plan.real, plan)

    def test_frames_that_are_variables(self) -> None:
        for name in cases.LOCAL:
            with self.subTest(name):
                plan = proofs(name)[1]
                self.assertTrue(plan is not None and not plan.real, plan)
                text = "\n".join(engine.draft_one(lifter(), IMAGE.at[name])[1])
                self.assertRegex(text, r"Y0_LDF\(")

    def test_a_function_with_a_handler_keeps_its_frame(self) -> None:
        lf = lifter()
        self.assertIsNone(lf.plan(lf.code_of(IMAGE.at["one_slot"]), True))


class Waiting(unittest.TestCase):
    def test_loops_that_only_wait(self) -> None:
        lf = lifter()
        for name, (_, rests) in cases.LOOPS.items():
            with self.subTest(name):
                self.assertEqual(len(waits.waiting(lf.code_of(IMAGE.at[name]), lf.lift.gpr, X)), int(rests is True))

    def test_work_behind_a_table_of_jumps(self) -> None:
        img: Any = Image({"switch": cases.SWITCH})
        img.is_ro = lambda _: True
        lf = frames.FrameLifter(img)
        code = lf.code_of(img.at["switch"])
        self.assertEqual([len(x) for x in code.cases.values()], [2])
        self.assertEqual(waits.waiting(code, lf.lift.gpr, X), set())

    def test_the_turn_is_looked_at(self) -> None:
        for name, wanted in (
            ("w_bare", (1, 1, 1)),
            ("w_count", (1, 1, 0)),
            ("w_pause", (1, 1, 1)),
            ("w_around", (1, 2, 1)),
            ("one_slot", (0, 0, 0)),
            ("over_a_call", (1, 0, 0)),
            ("gives_back_tail", (1, 0, 0)),
        ):
            with self.subTest(name):
                text = engine.text_of_one(lifter(), IMAGE.at[name])
                self.assertEqual(tuple(text.count(x) for x in ("FUNCTION_HEAD;", "LOOP_HEAD;", "WAIT_AGAIN;")), wanted)

    def test_a_drawing_loop_with_nothing_to_draw(self) -> None:
        """As halo3.dll b19bc: what it reads says "not now", and it goes round again without having done anything."""
        img = Image({"draws": "1: cmp byte ptr [r12], 0\njne 2f\nmov [r13], ebx\n2: cmp dword ptr [r14], 1\njne 1b\nret"})
        way_round = next(i for i in frames.FrameLifter(img).code_of(0).insns if i.mnemonic == "jne")
        at, code = way_round.address - BASE, bytes(way_round.bytes).hex()

        def text() -> str:
            return engine.text_of_one(frames.FrameLifter(img), 0)

        self.assertNotIn("WAIT_AGAIN;", text())  # waits.py sees that the loop also draws
        with unittest.mock.patch.dict(idle.JUMPS, {img.name: {at: code}}):
            self.assertEqual(text().count("WAIT_AGAIN;"), 1)
            self.assertIn(f"{{WAIT_AGAIN;goto L_{way_round.operands[0].imm:x};}}", text())
        with unittest.mock.patch.dict(idle.JUMPS, {img.name: {at: "7599"}}), self.assertRaises(SystemExit):
            text()

    def test_plain_leaf_omits_function_head_and_plain_with_call_keeps_it(self) -> None:
        img = Image({
            "plain_leaf": "mov rax, rcx\nadd rax, 1\nret",
            "plain_call": "sub rsp, 0x28\ncall plain_leaf\nadd rsp, 0x28\nret",
        })
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        for name, want_head in (("plain_leaf", 0), ("plain_call", 1)):
            with self.subTest(name):
                n, lines, _plan, heads, _shape, _gaps = engine.draft_one(lf, img.at[name], block=True)
                text = engine.registers.plain(n, lines, heads)
                self.assertEqual(text.count("FUNCTION_HEAD;"), want_head)


class Profile(unittest.TestCase):
    def test_a_function_behind_one_of_ours_is_still_known(self) -> None:
        self.assertEqual(compiling.BEHIND, hooks.ORIGINAL)
        shown = subprocess.CompletedProcess([], 0, "  g_10:\n  f_20:\n  c.c;y0_imp_30:\n")
        with tempfile.TemporaryDirectory() as folder, unittest.mock.patch.object(compiling.subprocess, "run", return_value=shown):
            c = pathlib.Path(folder, "a.c")
            c.write_text(f"void g_{hooks.ORIGINAL + 0x10:x}(int a){{}} void f_20(int a){{}} void y0_imp_30(int a){{}}")
            self.assertEqual(compiling.strangers(c, [c]), [])
            c.write_text("void f_20(int a){} void y0_imp_30(int a){}")
            self.assertEqual(compiling.strangers(c, [c]), ["g_10"])


class Round2Codegen(unittest.TestCase):
    def test_s3_jump_table_detection_and_switch_emission(self) -> None:
        src = (
            "cmp ecx, 5\nja 9f\n"
            "lea r10, [rip+tbl]\n"
            "movsxd rax, ecx\n"
            "movsxd rdx, dword ptr [r10+rax*4]\n"
            "add rdx, r10\njmp rdx\n"
            "1: mov eax, 10\nret\n"
            "2: mov eax, 20\nret\n"
            "3: mov eax, 30\nret\n"
            "4: mov eax, 40\nret\n"
            "5: mov eax, 50\nret\n"
            "6: mov eax, 60\nret\n"
            "9: mov eax, 99\nret\n"
            ".p2align 2\ntbl: .long 1b-tbl, 2b-tbl, 3b-tbl, 4b-tbl, 5b-tbl, 6b-tbl"
        )
        img: Any = Image({"sw": src})
        img.is_ro = lambda _: True
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        code = lf.code_of(img.at["sw"])
        self.assertEqual(len(code.tables), 1)
        idx_reg, idx_w, entries = next(iter(code.tables.values()))
        self.assertEqual((idx_reg, idx_w, len(entries)), ("rax", 8, 6))
        text = engine.text_of_one(lf, img.at["sw"])
        self.assertIn("switch((uint32_t)_ix)", text)
        self.assertIn("_ix<6ULL", text)
        self.assertIn("y0_dispatch(c,_t)", text)

    def test_s6_check_return_pruned_on_proven_and_kept_on_unproven(self) -> None:
        img = Image({
            "safe_leaf": "mov eax, ecx\nadd eax, 1\nret",
            "writes_ret": "mov qword ptr [rsp], rcx\nret",
            "lea_ret": "lea rax, [rsp]\nmov qword ptr [rax], rcx\nret",
            "push_over_ret": "add rsp, 8\npush rcx\nret",
            "tail_unknown": "jmp r13",
            "caller_safe": "sub rsp, 0x28\ncall safe_leaf\nadd rsp, 0x28\nret",
            "caller_writes": "sub rsp, 0x28\ncall writes_ret\nadd rsp, 0x28\nret",
            "caller_lea": "sub rsp, 0x28\ncall lea_ret\nadd rsp, 0x28\nret",
            "caller_push": "sub rsp, 0x28\ncall push_over_ret\nadd rsp, 0x28\nret",
            "caller_tail": "sub rsp, 0x28\ncall tail_unknown\nadd rsp, 0x28\nret",
            "caller_ind": "sub rsp, 0x28\ncall r13\nadd rsp, 0x28\nret",
            "caller_hooked": "sub rsp, 0x28\ncall safe_leaf\nadd rsp, 0x28\nret",
        })
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        self.assertTrue(lf.facts[img.at["safe_leaf"]].keeps_return)
        for bad in ("writes_ret", "lea_ret", "push_over_ret", "tail_unknown"):
            with self.subTest(bad):
                self.assertFalse(lf.facts[img.at[bad]].keeps_return)
        # Body without local frame plan (non-local callers still get S-6 pruning).
        safe_body = "\n".join(lf.body("caller_safe", lf.code_of(img.at["caller_safe"]))[0])
        self.assertIn("Y0_ST(uint64_t,c->rsp,", safe_body)
        self.assertNotIn("Y0_RETCHECK", safe_body)
        for kept in ("caller_writes", "caller_lea", "caller_push", "caller_tail", "caller_ind"):
            with self.subTest(kept):
                body = "\n".join(lf.body(kept, lf.code_of(img.at[kept]))[0])
                self.assertIn("Y0_RETCHECK", body)
        # Hooked direct callee must keep Y0_RETCHECK.
        lf.hooks = hooks.Hooks(functions={img.at["safe_leaf"]: 0})
        hooked_body = "\n".join(lf.body("caller_hooked", lf.code_of(img.at["caller_hooked"]))[0])
        self.assertIn("Y0_RETCHECK", hooked_body)

    def test_c06_narrow_loads_stay_local_in_frame(self) -> None:
        img = Image({
            "narrow_frame": (
                "sub rsp, 0x38\n"
                "mov dword ptr [rsp+0x20], 0x3f800000\n"
                "movabs rax, 0x3ff0000000000000\n"
                "mov qword ptr [rsp+0x28], rax\n"
                "cmpltss xmm0, dword ptr [rsp+0x20]\n"
                "cmpeqsd xmm1, qword ptr [rsp+0x28]\n"
                "cvtps2pd xmm2, qword ptr [rsp+0x28]\n"
                "cvtdq2pd xmm3, qword ptr [rsp+0x28]\n"
                "add rsp, 0x38\nret"
            ),
        })
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        _, lines, plan, _, _, _ = engine.draft_one(lf, img.at["narrow_frame"])
        self.assertIsNotNone(plan)
        joined = "\n".join(lines)
        self.assertIn("Y0_LDF(uint32_t,", joined)
        self.assertIn("Y0_LDF(uint64_t,", joined)
        self.assertNotIn("Y0_LD(y0_xmm,", joined)

    def test_c08_ffree_and_emms_update_tag_word_not_fcw(self) -> None:
        img = Image({
            "x87_free": "fld1\nffree st(0)\nffreep st(0)\nret",
            "mmx_emms": "emms\nret",
        })
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        t_free = engine.text_of_one(lf, img.at["x87_free"])
        t_emms = engine.text_of_one(lf, img.at["mmx_emms"])
        self.assertIn("Y0_FTW_(c)&=", t_free)
        self.assertIn("y0_fpop(c);", t_free)
        self.assertIn("Y0_FTW_(c)=0;", t_emms)
        self.assertNotIn("Y0_FCW_", t_free)
        self.assertNotIn("Y0_FCW_", t_emms)

    def test_s10_locked_rmw_emits_atomic_fetch(self) -> None:
        img = Image(cases.LOCK_CASES)
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        for name, want in (
            ("lock_add32", "__atomic_fetch_add"),
            ("lock_sub64", "__atomic_fetch_sub"),
            ("lock_inc32_cf1", "__atomic_fetch_add"),
            ("lock_dec16_cf1", "__atomic_fetch_sub"),
            ("lock_or32", "__atomic_fetch_or"),
            ("lock_and64", "__atomic_fetch_and"),
            ("lock_xor16", "__atomic_fetch_xor"),
        ):
            with self.subTest(name):
                text = engine.text_of_one(lf, img.at[name])
                self.assertIn(want, text)
                self.assertNotIn("__atomic_compare_exchange_n", text)

    def test_p2_1_keeps_return_repropagates_for_hooked_and_coop_twins(self) -> None:
        img = Image({
            "hooked_leaf": "mov eax, ecx\nret",
            "tail_to_hooked": "jmp hooked_leaf",
            "caller_hooked_tail": "sub rsp, 0x28\ncall tail_to_hooked\nadd rsp, 0x28\nret",
            "twin_leaf": "nop\nnop\nnop\nnop\nret",
            "tail_to_twin": "jmp twin_leaf",
            "caller_twin_tail": "sub rsp, 0x28\ncall tail_to_twin\nadd rsp, 0x28\nret",
        })
        lf = frames.FrameLifter(img)
        lf.hooks = hooks.Hooks(functions={img.at["hooked_leaf"]: 0})
        facts.gather(lf)
        self.assertFalse(lf.facts[img.at["hooked_leaf"]].keeps_return)
        self.assertFalse(lf.facts[img.at["tail_to_hooked"]].keeps_return)
        body_h = "\n".join(lf.body("caller_hooked_tail", lf.code_of(img.at["caller_hooked_tail"]))[0])
        self.assertIn("Y0_RETCHECK", body_h)
        # Patch twin_leaf's 4 NOPs into `mov qword ptr [rsp], rax` (48 89 04 24), which writes [entry_rsp] while staying non-custom.
        self.assertTrue(lf.facts[img.at["tail_to_twin"]].keeps_return)
        rule = coop.Rule(img.at["twin_leaf"], b"\x90\x90\x90\x90", b"\x48\x89\x04\x24", "test")
        lf.twins = coop.twins([rule], lf)
        coop.agree(lf)
        self.assertFalse(lf.facts[img.at["twin_leaf"]].keeps_return)
        self.assertFalse(lf.facts[img.at["tail_to_twin"]].keeps_return)
        body_t = "\n".join(lf.body("caller_twin_tail", lf.code_of(img.at["caller_twin_tail"]))[0])
        self.assertIn("Y0_RETCHECK", body_t)

    def test_p2_2_table_excludes_xmm4_xmm5_and_tail_fast_keep_flushes_untouched(self) -> None:
        img: Any = Image({
            "reads_xmm4": "addss xmm0, xmm4\nret",
            "reads_xmm5": "addss xmm0, xmm5\nret",
            "plain_ok": "addss xmm0, xmm1\nret",
            "tail_pass": "jmp r13",
            "reads_after": "sub rsp, 0x28\ncall tail_pass\nmov rax, rcx\naddss xmm0, xmm1\nadd rsp, 0x28\nret",
        })
        img.preferred = BASE
        img.pe = type("PE", (), {"OPTIONAL_HEADER": type("OH", (), {"AddressOfEntryPoint": 0})()})()
        lf = frames.FrameLifter(img)
        facts.gather(lf)
        kept, shapes = [], {}
        for name in ("reads_xmm4", "reads_xmm5", "plain_ok", "tail_pass", "reads_after"):
            k, s = engine.forms(lf, img.at[name])
            kept += k
            shapes.update(s)
        live = liveness.Engine(shapes, set())
        live.settle()
        live.direct_slot = (0, img.base, "small")
        tbl = engine.table(lf, {rva: 1 for rva in img.at.values()}, live)
        direct_block = tbl[tbl.index("y0_direct_small["):tbl.index("};", tbl.index("y0_direct_small["))]
        self.assertIn(f"g_{lf.name(img.at['plain_ok'])},", direct_block)
        self.assertNotIn(f"g_{lf.name(img.at['reads_xmm4'])},", direct_block)
        self.assertNotIn(f"g_{lf.name(img.at['reads_xmm5'])},", direct_block)
        # tail_pass never modifies rcx or xmm1, yet reads_after reads both after calling tail_pass: fast_keep must flush both!
        tp = next(k for k in kept if k[0] == lf.name(img.at["tail_pass"]))
        tail_c = engine.text_of(live, *tp)
        self.assertIn("c->rcx=_g_rcx;", tail_c)
        self.assertIn("c->xmm[1]=y0_xd(p_v1);", tail_c)

    def test_p2_6_rep_string_length_wrap_guard(self) -> None:
        img = Image({
            "copy_d": "rep movsd\nret",
            "fill_d": "rep stosd\nret",
        })
        lf = frames.FrameLifter(img)
        for name in ("copy_d", "fill_d"):
            with self.subTest(name):
                body = "\n".join(lf.body(name, lf.code_of(img.at[name]))[0])
                self.assertIn("_n<=(~0ULL/4ULL)", body)
                self.assertIn("c->rdi+=4;", body)

    def test_p2_7_jump_table_walk_stops_at_call(self) -> None:
        src = (
            "cmp ecx, 5\nja 9f\n"
            "lea r10, [rip+tbl]\n"
            "movsxd rax, ecx\n"
            "movsxd rdx, dword ptr [r10+rax*4]\n"
            "add rdx, r10\n"
            "call helper\n"
            "jmp rdx\n"
            "1: mov eax, 10\nret\n"
            "2: mov eax, 20\nret\n"
            "3: mov eax, 30\nret\n"
            "4: mov eax, 40\nret\n"
            "5: mov eax, 50\nret\n"
            "6: mov eax, 60\nret\n"
            "9: mov eax, 99\nret\n"
            ".p2align 2\ntbl: .long 1b-tbl, 2b-tbl, 3b-tbl, 4b-tbl, 5b-tbl, 6b-tbl"
        )
        img: Any = Image({"helper": "ret", "sw_call": src})
        img.is_ro = lambda _: True
        lf = frames.FrameLifter(img)
        code = lf.code_of(img.at["sw_call"])
        self.assertEqual(code.tables, {})


class Loud(unittest.TestCase):
    def test_a_full_barrier_is_not_dropped(self) -> None:
        img = Image({"barrier": "mov [r12], rax\nmfence\nmov rax, [r13]\nret"})
        lf = frames.FrameLifter(img)
        lines, gaps = lf.body("barrier", lf.code_of(img.at["barrier"]))
        self.assertEqual([g[1] for g in gaps], ["mfence"])
        self.assertIn("y0_trap(", "\n".join(lines))

    def test_a_jump_nobody_can_follow_is_named(self) -> None:
        img = Image({"lost": "sub rsp, 0x28\nimul rcx, rdx\nadd rcx, r8\njmp rcx"})
        code = frames.FrameLifter(img).code_of(img.at["lost"])
        self.assertEqual(len(code.untraced), 1)


class HookList(unittest.TestCase):
    def setUp(self) -> None:
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.dll = pathlib.Path(self.folder.name) / "Small.dll"
        self.dll.write_bytes(b"not really a program")
        self.data = b"\xe8\x0b\x00\x00\x00" + b"\x90" * 11 + bytes(range(16))
        self.img: Any = type("Img", (), {"path": self.dll, "base": BASE, "imports": {BASE + 0x18: ("a.dll", "clock")}, "file_bytes": lambda _, a, n: self.data[a:a + n]})()

    def read(self, **change: Any) -> hooks.Hooks:
        import hashlib
        entries = [{"what": "a", "kind": "replace_call", "rva": 0, "bytes": "e8 0b 00 00 00", "target": 0x10},
                   {"what": "b", "kind": "replace_function", "rva": 0x10, "bytes": "00 01 02 03 04 05 06 07"},
                   {"what": "c", "kind": "replace_import", "rva": 0x18, "bytes": "08 09 0a 0b 0c 0d 0e 0f", "name": "clock"}]
        entries[change.pop("entry", 0)].update(change)
        text = f'image = "small.dll"\nsha256 = "{hashlib.sha256(self.dll.read_bytes()).hexdigest()}"\n'
        for e in entries:
            text += "\n[[hook]]\n" + "".join(f"{k} = {v!r}\n" for k, v in e.items() if v is not None)
        file = pathlib.Path(self.folder.name) / "small.toml"
        file.write_text(text)
        return hooks.read(file, self.img, {0x10})

    def test_a_right_list(self) -> None:
        got = self.read()
        self.assertEqual((got.calls, got.functions, got.imports), ({0: 0}, {0x10: 1}, {BASE + 0x18: 2}))

    def test_anything_wrong_ends_the_build(self) -> None:
        for change in ({"bytes": "e8 0c 00 00 00"}, {"target": 0x11}, {"kind": "guess"}, {"rva": 1}, {"extra": 1}, {"target": None}, {"entry": 1, "bytes": "00 01"},
                       {"entry": 1, "rva": 0x11, "bytes": "01 02 03 04 05 06 07 08"}, {"entry": 2, "name": "other"}, {"entry": 2, "bytes": "08 09 0a 0b 0c 0d 0e 00"}):
            with self.subTest(change), self.assertRaises(hooks.BadHook):
                self.read(**change)


if __name__ == "__main__":
    unittest.main()
