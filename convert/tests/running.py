"""Runs converted functions on this Mac, and the Intel code they come from in Unicorn, from the same state.

Whatever the function calls is a stand-in on both sides: it writes down who was called with which rcx, rdx, r8, r9 and gives
back the next number of a list, and may first write numbers to memory as the real one would. A state where the Intel code touches memory that is not there is not run natively. Should the
native code do so, or not come back, it ends with an exit code, not with a crash.
"""
import dataclasses
import pathlib
import re
import struct
import subprocess
from typing import Any

import engine
import liveness
import unicorn
from unicorn import x86_const as U

CONVERT = pathlib.Path(__file__).resolve().parents[1]
STACK, DATA, SIZE = 0x5B00_0000_0000, 0x5B10_0000_0000, 0x1_0000
RSP = STACK + SIZE - 0x4008  # as at a call: 8 below a multiple of 16
BACK = 0x5B20_0000_0000
REGISTERS = ("rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15")
KEPT = ("rbx", "rsp", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15")
MOST = 64  # calls in one run
PAGE = 0x4000

HEADERS = "".join(f"#include <{x}.h>\n" for x in ("signal", "stdio", "stdlib", "sys/mman", "unistd"))
MAIN = r"""
uint32_t solo_wanted, solo_waiting;
void solo_give_way(void) { _exit(4); }
uint64_t yields, watched, released;  // how often the turn was given up, a number in memory then, and one that another thread clears then
uint32_t seen;
// Keeps every register but x16, x17 and x30, as hn-turn's does.
__attribute__((naked)) void solo_wait_again(void) {
    __asm__("adrp x16,_yields@PAGE\n ldr x17,[x16,_yields@PAGEOFF]\n add x17,x17,#1\n str x17,[x16,_yields@PAGEOFF]\n"
            "adrp x16,_watched@PAGE\n ldr x16,[x16,_watched@PAGEOFF]\n cbz x16,1f\n ldr w16,[x16]\n adrp x17,_seen@PAGE\n str w16,[x17,_seen@PAGEOFF]\n"
            "adrp x16,_released@PAGE\n ldr x16,[x16,_released@PAGEOFF]\n str wzr,[x16]\n1: ret");
}
static uint32_t large, asked;
uint8_t hn_coop_large_group(void) { asked++; return (uint8_t)large; }
uint8_t hn_coop_goes_on(void) { asked++; return (uint8_t)large; }
static uint64_t answers[MOST], writes[MOST][4], trace[MOST][5], calls;
static void stand_in(y0_ctx *c, uint64_t who) {
    if (calls == MOST) _exit(5);
    uint64_t *t = trace[calls];
    t[0] = who; t[1] = c->rcx; t[2] = c->rdx; t[3] = c->r8; t[4] = c->r9;
    for (int k = 0; k < 4; k += 2) if (writes[calls][k]) *(uint64_t *)writes[calls][k] = writes[calls][k + 1];
    c->rax = answers[calls++];
    c->rsp += 8;
}
void y0_dispatch(y0_ctx *c, uint64_t to) { stand_in(c, to); }
hn_slot_table hn_slot_tables[32];
static void (*(*custom_guest_fn)(uint64_t))(y0_ctx *);
void (*hn_guest_function(uint64_t target))(y0_ctx *) { return custom_guest_fn ? custom_guest_fn(target) : 0; }
void y0_trap(y0_ctx *c, uint64_t at, const char *why) { (void)c; fprintf(stderr, "%s at %llx\n", why, at); _exit(70); }
void y0_fault(y0_ctx *c, uint64_t at, uint32_t code) { (void)code; y0_trap(c, at, "fault"); }
void y0_fastfail(y0_ctx *c, uint64_t at) { y0_trap(c, at, "fast fail"); }
void y0_cpuid(y0_ctx *c) { y0_trap(c, 0, "cpuid"); }
uint64_t y0_rdtsc(y0_ctx *c) { y0_trap(c, 0, "rdtsc"); return 0; }
void y0_set_mxcsr(y0_ctx *c) { (void)c; }
static void ended(int s) { (void)s; static const char text[] = "touched memory that is not there, or did not come back\n"; write(2, text, sizeof text - 1); _exit(3); }
static void take(void *to, size_t n) { if (n && fread(to, 1, n, stdin) != n) _exit(6); }
static void give(const void *from, size_t n) { if (n && fwrite(from, 1, n, stdout) != n) _exit(6); }
int main(void) {
    signal(SIGSEGV, ended); signal(SIGBUS, ended); signal(SIGILL, ended); signal(SIGTRAP, ended); signal(SIGALRM, ended);
    uint64_t areas, runs, area[40][2], head[6];
    static y0_ctx c;
    take(&areas, 8);
    if (areas > 40) _exit(6);
    for (uint64_t k = 0; k < areas; k++) {
        take(area[k], 16);
        void *want = (void *)area[k][0];
        if (mmap(want, area[k][1], PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0) != want) _exit(7);
    }
    take(&runs, 8);
    while (runs--) {
        alarm(2);
        take(head, sizeof head);  // which function, large, waiting, watched, released, gs
        for (uint64_t k = 0; k < areas; k++) take((void *)area[k][0], area[k][1]);
        memset(&c, 0, sizeof c); memset(trace, 0, sizeof trace);
        take(&c.rax, 128); take(c.xmm, 256); take(answers, sizeof answers); take(writes, sizeof writes);
        c.gs_base = head[5];
        c.mxcsr = 0x1f80; calls = 0; yields = 0; seen = 0; asked = 0;
        large = (uint32_t)head[1]; solo_waiting = (uint32_t)head[2]; watched = head[3]; released = head[4];
        functions[head[0]](&c);
        uint64_t more[4] = {calls, yields, seen, asked};
        give(&c.rax, 128); give(c.xmm, 16); give(more, sizeof more); give(trace, sizeof trace);
        for (uint64_t k = 0; k < areas; k++) give((void *)area[k][0], area[k][1]);
    }
    return 0;
}
"""


# Nothing is thrown here, so nothing lands.
LANDINGS = """
void hn_eh_land(hn_eh_frame *, hn_guest_ctx *, hn_eh_flight *) { _exit(8); }
void hn_eh_catch(hn_eh_frame *, hn_guest_ctx *) { _exit(8); }
void hn_eh_lost(const hn_eh_frame *) { _exit(8); }
"""


@dataclasses.dataclass
class State:
    regs: dict[str, int]
    memory: dict[int, bytes]  # address -> whole pages
    answers: list[int] = dataclasses.field(default_factory=list)
    writes: dict[int, list[tuple[int, int]]] = dataclasses.field(default_factory=dict)  # call, counted from 0 -> at most two (address, 8 bytes)
    xmm: bytes = bytes(256)
    gs: int = 0  # where Windows keeps what belongs to the thread


@dataclasses.dataclass
class End:
    regs: dict[str, int]
    xmm0: bytes
    calls: list[tuple[int, ...]]
    memory: dict[int, bytes]
    yields: int = 0
    seen: int = 0
    asked: int = 0
    been: frozenset[int] = frozenset()

    def differences(self, other: "End") -> list[str]:
        """Only what Windows' rules promise: rax, the kept registers, the calls, and memory above the return address."""
        out = [f"{r}: {self.regs[r]:x} and {other.regs[r]:x}" for r in ("rax", *KEPT) if self.regs[r] != other.regs[r]]
        if self.calls != other.calls:
            out.append(f"calls: {[[hex(x) for x in c] for c in self.calls]} and {[[hex(x) for x in c] for c in other.calls]}")
        for at, mine in self.memory.items():
            low = RSP + 0x28 - at if at == STACK else 0
            if mine[low:] != other.memory[at][low:]:
                k = next(k for k in range(low, len(mine)) if mine[k] != other.memory[at][k])
                out.append(f"memory at {at + k:x}: {mine[k:k + 8].hex()} and {other.memory[at][k:k + 8].hex()}")
        return out


def pages(at: int, data: bytes) -> tuple[int, bytes]:
    """The same bytes with zeros around them, up to whole pages."""
    before = at % PAGE
    return at - before, bytes(before) + data + bytes(-(before + len(data)) % PAGE)


class Intel:
    """One function in Unicorn. image: the whole DLL. inside: the function's own instructions; going anywhere else is a call."""

    def __init__(self, image: bytes, base: int, start: int, inside: set[int]) -> None:
        self.uc = uc = unicorn.Uc(unicorn.UC_ARCH_X86, unicorn.UC_MODE_64)
        self.start, self.inside, self.areas = start, inside, set[tuple[int, int]]()
        low, high = min(inside) & ~(PAGE - 1), (max(inside) + 16 + PAGE - 1) & ~(PAGE - 1)
        uc.mem_map(low, high - low, unicorn.UC_PROT_ALL)
        uc.mem_write(low, image[low - base:high - base].ljust(high - low, b"\0"))
        self.been: set[int] = set()
        self.why = ""
        uc.hook_add(unicorn.UC_HOOK_CODE, lambda _u, at, _n, _d: self.been.add(at) if at in inside else uc.emu_stop())

    def reg(self, name: str) -> int:
        return self.uc.reg_read(getattr(U, f"UC_X86_REG_{name.upper()}"))

    def run(self, state: State, limit: int = 200_000) -> End | None:
        """None: it touched memory that is not there, called too often or did not end."""
        uc, calls = self.uc, list[tuple[int, ...]]()
        self.been.clear()
        for at, data in state.memory.items():
            if (at, len(data)) not in self.areas:
                self.areas.add((at, len(data)))
                uc.mem_map(at, len(data), unicorn.UC_PROT_READ | unicorn.UC_PROT_WRITE)
            uc.mem_write(at, data)
        for name in REGISTERS:
            uc.reg_write(getattr(U, f"UC_X86_REG_{name.upper()}"), RSP if name == "rsp" else state.regs.get(name, 0))
        uc.reg_write(U.UC_X86_REG_EFLAGS, 2)
        uc.reg_write(U.UC_X86_REG_GS_BASE, state.gs)
        for n in range(16):
            uc.reg_write(U.UC_X86_REG_XMM0 + n, int.from_bytes(state.xmm[16 * n:16 * n + 16], "little"))
        uc.mem_write(RSP, struct.pack("<Q", BACK))
        at = self.start
        while at != BACK:
            try:
                uc.emu_start(at, BACK, count=limit)
            except unicorn.UcError as e:
                if e.errno != unicorn.UC_ERR_FETCH_UNMAPPED:
                    self.why = f"{e} at {self.reg('rip'):#x} after calls of {[hex(c[0]) for c in calls]}"
                    return None
            at = self.reg("rip")
            if at == BACK:
                break
            if at in self.inside or len(calls) == MOST:
                return None
            calls.append((at, *(self.reg(r) for r in ("rcx", "rdx", "r8", "r9"))))
            uc.reg_write(U.UC_X86_REG_RAX, state.answers[len(calls) - 1] if len(calls) <= len(state.answers) else 0)
            for where, number in state.writes.get(len(calls) - 1, ()):
                uc.mem_write(where, struct.pack("<Q", number))
            rsp = self.reg("rsp")
            at = struct.unpack("<Q", uc.mem_read(rsp, 8))[0]
            uc.reg_write(U.UC_X86_REG_RSP, rsp + 8)
        return End({r: self.reg(r) for r in REGISTERS}, self.reg("xmm0").to_bytes(16, "little"), calls,
                   {a: bytes(uc.mem_read(a, len(d))) for a, d in state.memory.items()}, been=frozenset(self.been))


class Native:
    """Converted functions as a program. texts: C, in the form engine.py writes. names: the functions to start, in order."""

    def __init__(self, folder: pathlib.Path, text: str, base: int, names: list[str], extra: str = "", init_call: str = "") -> None:
        there = set(re.findall(r"^(?:void|NONE uint64_t) ([fg]_[0-9a-f]+)\([^;]*\{", text, re.MULTILINE))
        others = sorted(set(re.findall(r"\bf_[0-9a-f]+\b", text)) - there)
        stubs = "".join(f"void {n}(y0_ctx* c){{stand_in(c,0x{base + int(n.removeprefix('f_'), 16):x}ULL);}}\n" for n in others)
        table = "static void (*const functions[])(y0_ctx*) = {" + ",".join(f"f_{n}" for n in names) + "};\n"
        cxx = text.startswith('#include "converted_eh.h"')
        file, self.program = folder / ("code.cc" if cxx else "code.c"), folder / "code"
        main = table + MAIN.replace("static void ended", stubs + extra + (LANDINGS if cxx else "") + "static void ended", 1).replace("MOST", str(MOST))
        if init_call:
            main = main.replace("take(&areas, 8);", init_call + "\n    take(&areas, 8);", 1)
        file.write_text(HEADERS + text + (f'extern "C" {{\n{main}}}\n' if cxx else main))
        language = ["-xc++", "-std=gnu++20", "-fexceptions", "-fcxx-exceptions", "-nostdinc++"] if cxx else ["-std=gnu11"]
        r = subprocess.run(["clang++" if cxx else "clang", *language, "-arch", "arm64", "-mcpu=apple-m5", "-O2", "-w", "-fno-strict-aliasing", "-fwrapv", "-ffp-contract=off",
                            f"-I{CONVERT / 'include'}", f"-I{CONVERT.parent / 'crates/hn-abi/include'}", f"-I{CONVERT.parent / 'crates/hn-eh/include'}", str(file), "-o", str(self.program)],
                           capture_output=True, text=True, check=False)
        if r.returncode:
            raise SystemExit(f"does not compile:\n{r.stderr[:3000]}")

    def run(self, states: list[State], which: int | list[int] = 0, large: int = 0, waiting: int = 0, watched: int = 0, released: int = 0) -> list[End]:
        """All states must have the same areas of memory. which: the function, by its place in names; or one for each state.
        Many states in one run are much faster: starting a program copies all that Unicorn holds."""
        chosen = [which] * len(states) if isinstance(which, int) else which
        areas = [(a, len(d)) for a, d in sorted(states[0].memory.items())]
        parts = [struct.pack("<Q", len(areas)), *(struct.pack("<QQ", *a) for a in areas), struct.pack("<Q", len(states))]
        for one, s in zip(chosen, states, strict=True):
            parts.append(struct.pack("<6Q", one, large, waiting, watched, released, s.gs))
            for at, size in areas:
                data = s.memory[at]
                if at == STACK:
                    data = data[:RSP - at] + struct.pack("<Q", BACK) + data[RSP - at + 8:]
                if len(data) != size:
                    raise ValueError("the areas differ")
                parts.append(data)
            parts += [struct.pack("<16Q", *(RSP if r == "rsp" else s.regs.get(r, 0) for r in REGISTERS)), s.xmm, struct.pack(f"<{MOST}Q", *s.answers[:MOST], *[0] * (MOST - len(s.answers)))]
            parts += [struct.pack("<4Q", *([x for w in s.writes.get(k, ()) for x in w] + [0] * 4)[:4]) for k in range(MOST)]
        r = subprocess.run([str(self.program)], input=b"".join(parts), capture_output=True, check=False)
        if r.returncode:
            raise AssertionError(f"exit {r.returncode}: {r.stderr.decode()}")
        out, at = [], 0

        def take(n: int) -> bytes:
            nonlocal at
            at += n
            return r.stdout[at - n:at]

        for _ in states:
            regs, xmm0, more, trace = struct.unpack("<16Q", take(128)), take(16), struct.unpack("<4Q", take(32)), struct.unpack(f"<{5 * MOST}Q", take(40 * MOST))
            calls = [trace[5 * k:5 * k + 5] for k in range(more[0])]
            out.append(End(dict(zip(REGISTERS, regs, strict=True)), xmm0, calls, {a: take(n) for a, n in areas}, *more[1:]))
        return out


def alone(lf: Any, rva: int) -> str:
    """The C of one function, both forms of it when it has two, as engine.py writes it."""
    kept, shapes = engine.forms(lf, rva)
    live = liveness.Engine(dict(shapes), set())
    live.settle()
    return engine.shard_text([engine.text_of(live, *k) for k in kept], lf, rva in lf.eh.functions)
