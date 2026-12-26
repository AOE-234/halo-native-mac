"""Which registers go through the register block around a call: liveness.py on small functions written as body() writes them.

  python -m unittest discover -s convert/tests -v
"""
import unittest

import liveness
from liveness import LOW, SCRATCH


def bits(*names: str) -> int:
    return sum(1 << (SCRATCH.index(n) if n in SCRATCH else 6 + int(n[3:])) for n in names)


def engine(**bodies: list[str]) -> liveness.Engine:
    """Names are f_1, f_2 and so on. All can be reached from outside."""
    shapes = {n: liveness.shape([f"void {n}(y0_ctx* c){{", *lines, "}"], True, 0) for n, lines in bodies.items()}
    made = liveness.Engine(shapes, set())
    made.settle()
    return made


def call(name: str) -> str:
    return f"{{uint64_t _rs;{name}(c);Y0_RETCHECK(c,_rs,0x1ULL);}}"


SET5 = "c->xmm[5].q[0]=0;c->xmm[5].q[1]=0;"
USE5 = "Y0_ST(uint64_t,c->rbx,c->xmm[5].q[0]);"
POINTER = "{uint64_t _rs;y0_dispatch(c,c->rax);Y0_RETCHECK(c,_rs,0x1ULL);}"


class Calls(unittest.TestCase):
    def test_what_the_called_function_never_changes_stays_with_the_caller(self) -> None:
        e = engine(f_1=[SET5, call("f_2"), USE5, "return;"], f_2=["c->rax=1;", "return;"])
        after, = e.after_calls("f_1")
        self.assertEqual((after & LOW & bits("xmm5"), e.stores("f_2", after) & LOW), (0, 0))
        self.assertFalse(e.leave["f_2"] & bits("xmm5"))

    def test_what_it_changes_on_one_way_goes_through_the_block_both_ways(self) -> None:
        e = engine(f_1=[SET5, call("f_2"), USE5, "return;"], f_2=["if(c->rax){goto L_1;}", SET5, "L_1:;", "return;"])
        after, = e.after_calls("f_1")
        self.assertTrue(after & bits("xmm5"))
        self.assertTrue(e.stores("f_2", after) & bits("xmm5"))
        self.assertTrue(e.leave["f_2"] & bits("xmm5"))

    def test_the_same_deeper_down(self) -> None:
        e = engine(f_1=[SET5, call("f_2"), USE5, "return;"], f_2=[call("f_3"), "return;"], f_3=["if(c->rax){goto L_1;}", SET5, "L_1:;", "return;"])
        self.assertTrue(e.leave["f_3"] & bits("xmm5"))
        self.assertTrue(e.after_calls("f_2")[0] & bits("xmm5"))
        self.assertTrue(e.stores("f_2", e.after_calls("f_1")[0]) & bits("xmm5"))

    def test_one_caller_does_not_make_a_register_wanted_for_all(self) -> None:
        """Nearly every function ends with the same call, the check of the stack. One of them keeps xmm5 over it."""
        check = ["if(c->rcx){goto L_1;}", "return;", "L_1:;", POINTER, "return;"]
        e = engine(f_1=[SET5, call("f_9"), USE5, "return;"], f_2=[call("f_3"), call("f_9"), "return;"], f_3=[SET5, "return;"], f_9=check)
        self.assertTrue(e.after_calls("f_1")[0] & bits("xmm5"))
        self.assertFalse(e.after_calls("f_2")[0] & bits("xmm5"))
        self.assertFalse(e.leave["f_3"] & bits("xmm5"))

    def test_a_jump_out_hands_on_what_its_caller_reads(self) -> None:
        e = engine(f_1=[SET5, call("f_2"), USE5, "return;"], f_2=["f_3(c);return;"], f_3=["if(c->rax){goto L_1;}", SET5, "L_1:;", "return;"])
        self.assertTrue(e.leave["f_3"] & bits("xmm5"))
        self.assertTrue(e.stores("f_3", e.after_calls("f_2")[0]) & bits("xmm5"))

    def test_a_function_with_a_handler_is_not_followed(self) -> None:
        lines = ["void f_2(y0_ctx* c){", "c->rax=1;", "return;", "}"]
        shapes = {"f_1": liveness.shape(["void f_1(y0_ctx* c){", SET5, call("f_2"), USE5, "return;", "}"], True, 0),
                  "f_2": liveness.shape(lines, True, 0, plain=False)}
        e = liveness.Engine(shapes, set())
        e.settle()
        self.assertTrue(e.after_calls("f_1")[0] & bits("xmm5"))


class Pointers(unittest.TestCase):
    def test_an_argument_does_not_come_from_what_an_earlier_call_left_behind(self) -> None:
        e = engine(f_1=[call("f_2"), "c->rcx=1;", POINTER, "return;"], f_2=["c->r8=5;", "c->rdx=5;", "return;"])
        self.assertFalse(e.after_calls("f_1")[0] & bits("rdx", "r8"))

    def test_but_an_instruction_that_reads_it_still_gets_it(self) -> None:
        e = engine(f_1=[call("f_2"), "Y0_ST(uint64_t,c->rbx,c->r8);", "return;"], f_2=["c->r8=5;", "return;"])
        self.assertTrue(e.after_calls("f_1")[0] & bits("r8"))
        self.assertTrue(e.leave["f_2"] & bits("r8"))

    def test_a_result_in_xmm0_can_be_an_argument_and_a_result(self) -> None:
        zero = "c->xmm[0].q[0]=0;c->xmm[0].q[1]=0;"
        for last in ([POINTER, "return;"], ["return;"]):
            e = engine(f_1=[call("f_2"), *last], f_2=[zero, "return;"])
            self.assertTrue(e.after_calls("f_1")[0] & bits("xmm0"))

    def test_an_argument_kept_over_a_call_that_leaves_it_alone(self) -> None:
        e = engine(f_1=["c->rdx=7;", call("f_2"), POINTER, "return;"], f_2=["c->rax=1;", "return;"])
        self.assertFalse(e.after_calls("f_1")[0] & bits("rdx"))
        live = e.shapes["f_1"].into[1]
        self.assertTrue(live >> liveness.MIGHT & bits("rdx"))  # still wanted before the call

    def test_cached_import_slot_counts_as_windows_call(self) -> None:
        imp = "{uint64_t _rs;y0_imp_1234(c);Y0_RETCHECK(c,_rs,0x1ULL);}"
        e = engine(f_1=[call("f_2"), "c->rcx=1;", imp, "return;"], f_2=["c->r8=5;", "c->rdx=5;", "return;"])
        self.assertFalse(e.after_calls("f_1")[0] & bits("rdx", "r8"))
        self.assertEqual(e.around("y0_imp_1234"), (LOW, LOW))
        self.assertEqual(e.wants("y0_imp_1234"), liveness.ARGUMENTS << liveness.MIGHT)


if __name__ == "__main__":
    unittest.main()
