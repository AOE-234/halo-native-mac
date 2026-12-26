"""Tests for frames.py and waits.py: every known way for a stack address to get out must end both proofs. Nothing Intel is run.

usage: STEP0_DECANTER=.../refs/decanter/recomp STEP0_JOB1=.../tools/step0-code/bench python -m unittest test_frames -v   (in this folder)
The review of Job 6b (06br) and Job 1's recheck (01r2) found most of these.
"""
import importlib
import os
import sys
import unittest
from typing import Any

sys.path.append(os.environ["STEP0_JOB1"])  # no default: a missing one must fail
job1: Any = importlib.import_module("test_private_stack")
frames: Any = importlib.import_module("frames")
waits: Any = importlib.import_module("waits")

OUT = "mov [r12], {}"  # r12 stands for memory another thread can read; rcx holds an address in the frame
CALLED = {
    "f_xmm0": "vmovq xmm0, rcx\nret",
    "f_rdx": "mov rdx, rcx\nxor eax, eax\nret",
    "f_kept": "push rbx\nmov rbx, rcx\ncall uses\nmov rax, rbx\npop rbx\nret",
    "f_jump_reg": "jmp r13",
    "f_jump_table": "mov rax, [r13]\njmp rax",
    "f_jump_if": "test edx, edx\nje leaks\nxor eax, eax\nret",
    "f_jump_known": "lea rax, [rip+uses]\njmp rax",
}
OLD_VALUE_SURVIVES = {  # rax holds the address, the instruction may leave it there
    "bsf_of_zero": "bsf rax, r8", "bsr_of_zero": "bsr rax, r8", "bsf_half": "bsf eax, r8d", "lea_16": "lea ax, [r8]", "lahf": "lahf",
    "rep_lodsq_none": "mov rsi, r13\nxor ecx, ecx\nrep lodsq", "lodsb": "mov rsi, r13\nlodsb", "mov_8": "mov al, 3", "mov_ah": "mov ah, 1",
    "mov_16": "mov ax, 3", "sete": "sete al", "cbw": "cbw", "cmov": "cmovs rax, r8", "cmov_half": "cmove eax, r8d", "bts": "bts rax, r8",
}
ALL_WAYS = {name: f"mov rax, rcx\n{body}\n{OUT.format('rax')}" for name, body in OLD_VALUE_SURVIVES.items()} | {
    # stored by an instruction that does not name the register, or through one that is not a general one
    "stosq": "mov rdi, r12\nmov rax, rcx\nstosq", "rep_stosq": "mov rdi, r12\nmov rax, rcx\nmov ecx, 1\nrep stosq",
    "cmpxchg16b": "mov rbx, rcx\ncmpxchg16b [r12]", "cmpxchg_keeps": "mov rax, rcx\ncmpxchg [rax], r8\nmov [r12], rax",
    "movbe": "movbe [r12], rcx", "movnti": "movnti [r12], rcx", "shld_memory": "shld [r12], rcx, 8", "half": "mov [r12], ecx",
    "xchg": "xchg [r12], rcx", "xadd": "xadd [r12], rcx", "push": "push rcx\npop rax\nmov [r12], rax",
    "pinsrb": "pinsrb xmm0, ecx, 2\nmovups [r12], xmm0", "vpinsrw": "vpinsrw xmm0, xmm0, ecx, 0\nmovups [r12], xmm0",
    "cvtsi2sd": "cvtsi2sd xmm0, rcx\nmovsd [r12], xmm0", "ymm_of_xmm": "vmovq xmm3, rcx\nvmovdqu [r12], ymm3",
    "movhps": "movq xmm1, rcx\nmovlhps xmm0, xmm1\nmovhps [r12], xmm0", "xmm_and_back": "vmovq xmm1, rcx\nvpaddq xmm2, xmm1, xmm1\nvmovq rax, xmm2\nmov [r12], rax",
    "mul_implied": "mov rax, rcx\nmul qword ptr [r13]\nmov [r12], rax", "mul_twice": "mov rax, rcx\nmul qword ptr [rax]\nmov [r12], rdx",
    "half_moved": "mov eax, ecx\nmov [r12], rax", "copied_16": "mov [rsp+0x28], rcx\nmovups xmm0, [rsp+0x20]\nmovups [r12], xmm0",
    "slot_part": "mov [rsp+0x28], rcx\nmov dword ptr [rsp+0x28], 5\nmov rax, [rsp+0x28]\nmov [r12], rax",
    # calls and jumps
    "result_xmm0": "call f_xmm0\nvmovq [r12], xmm0", "result_rdx": "call f_rdx\nmov [r12], rdx", "result_kept": "call f_kept\nmov [r12], rax",
    "xmm6_over_call": "movq xmm6, rcx\nxor ecx, ecx\ncall uses\nmovq [r12], xmm6", "rbx_over_call": "mov rbx, rcx\ncall uses\nmov [r12], rbx",
    "rbx_into_unknown": "mov rbx, rcx\nxor ecx, ecx\ncall r13", "slot_into_unknown": "mov [rsp+0x28], rcx\nxor ecx, ecx\ncall r13",
    "called_jumps_reg": "call f_jump_reg", "called_jumps_table": "call f_jump_table", "called_jumps_if": "call f_jump_if",
    "called_jumps_known": "call f_jump_known", "jumps_if": "test edx, edx\nje leaks", "jumps_reg": "jmp r13", "jumps": "jmp leaks",
}
CALM = {  # nothing gets out: the frame must stay private, or the rule is only saying "no" to everything
    "calm_bsf": "bsf rax, r8\nmov [r12], rax", "calm_reload": "mov rax, rcx\nmov rax, [rax+8]\nmov [r12], rax", "calm_user": "call uses\nmov [r12], rax",
    "calm_slot": "mov [rsp+0x28], rcx\nmov rax, [rsp+0x28]\nmov dword ptr [rax], 1", "calm_kept": "mov rbx, rcx\ncall uses\nmov dword ptr [rbx], 4",
    "calm_jump": "xor ecx, ecx\ntest edx, edx\nje uses",
}
LOOPS = {  # body, and whether the loop only waits
    "w_bare": ("1: cmp dword ptr [r12], ebx\nje 1b\nret", True), "w_byte": ("1: mov al, [r12]\ntest al, al\nje 1b\nret", True),
    "w_pause": ("1: mov eax, [r12]\ntest eax, eax\njne 2f\npause\ndec ecx\njg 1b\n2: ret", True),
    "w_two": ("1: mov eax, [r12]\ntest eax, eax\nje 2f\ncmp dword ptr [r13], 3\njne 1b\n2: ret", True),
    "w_count": ("1: mov eax, [r12]\ndec ecx\njg 1b\nret", False), "w_walk": ("1: mov rax, [rax]\ntest rax, rax\njne 1b\nret", False),
    "w_store": ("1: mov [r13], ebx\ncmp dword ptr [r12], ebx\nje 1b\nret", False), "w_call": ("1: call uses\ncmp dword ptr [r12], ebx\nje 1b\nret", False),
    "w_retry": ("mov eax, [r12]\n1: mov ecx, eax\nor ecx, 4\nlock cmpxchg [r12], ecx\njne 1b\nret", False),
    "w_no_loop": ("jmp 2f\n1: mov eax, 5\njmp 3f\n2: cmp dword ptr [r12], 2\njne 1b\n3: ret", False),
    "w_part": ("1: mov al, [r12]\ntest eax, eax\nje 1b\nret", False), "w_around": ("2: mov [r13], ebx\n1: mov eax, [r12]\npause\ntest eax, eax\nje 1b\ndec ecx\njne 2b\nret", True),
}
job1.CODE.update(CALLED)
job1.CODE.update({n: f"{job1.OPEN}\n{b}\n{job1.CLOSE}" for n, b in (ALL_WAYS | CALM).items()})
job1.CODE.update({n: b for n, (b, _) in LOOPS.items()})
job1.IMAGE = job1.Image(*job1.assemble())
job1.FUNCTION = dict(zip(job1.CODE, job1.IMAGE.starts))
Frames: Any = frames.install(job1.lifter, job1.liftfn)
GETS_OUT = [n for n in job1.GETS_OUT if n != "pushed"]  # that one only puts the address into its own frame, which frames.py follows
CERTAIN = {"mov dword ptr [rsp + 0x20], 7", "mov eax, dword ptr [rsp + 0x20]"}


def proofs(name: str, lifter: Any = None) -> tuple[set[str], bool]:
    lf = lifter or Frames(job1.IMAGE)
    found = job1.private(lf, name)
    return found, lf.local[job1.FUNCTION[name]["start"]]


class Frame(unittest.TestCase):
    def test_every_way_out_ends_both_proofs(self) -> None:
        for name in (*GETS_OUT, *ALL_WAYS):
            with self.subTest(name):
                self.assertEqual(proofs(name), (set(), False))

    def test_calm_frames_stay_private(self) -> None:
        for name in (*job1.STAYS_IN, *CALM):
            with self.subTest(name):
                self.assertLessEqual(CERTAIN, proofs(name)[0])
        for name in ("local_only", "calm_bsf", "calm_jump"):
            with self.subTest(name):
                self.assertTrue(proofs(name)[1])

    def test_answers_do_not_depend_on_the_order_of_asking(self) -> None:
        names = [*GETS_OUT, *ALL_WAYS, *job1.STAYS_IN, *CALM]
        for order in (names, names[::-1]):
            lf = Frames(job1.IMAGE)
            self.assertEqual([n for n in order if proofs(n, lf) != proofs(n)], [])


class Waiting(unittest.TestCase):
    def test_loops_that_only_wait(self) -> None:
        lf = Frames(job1.IMAGE)
        for name, (_, rests) in LOOPS.items():
            f = job1.FUNCTION[name]
            with self.subTest(name):
                self.assertEqual(len(waits.heads(lf.disasm_range(f["start"], f["end"]), lf.lift.gpr, job1.liftfn.X)), int(rests))


if __name__ == "__main__":
    unittest.main()
