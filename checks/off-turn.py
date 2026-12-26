"""Shows from the games' own files that the pieces of `hn_mcc::off_turn` may run without the turn.

usage: uv run --offline --no-project --with capstone==5.0.9 --with pefile==2024.8.26 python checks/off-turn.py [ENGINE...]
ENGINE: halo3 halo3odst haloreach halo4 groundhog; without one, all of them side by side. Under a minute. Only reads the files.

Takes PLACE from crates/hn-*/src/{unpack,vorbis}.rs, follows every call from there, and fails unless all of it
  * uses no atomic instruction, no fence, no PAUSE, and nothing of the thread's block but the end of its stack;
  * calls and jumps through no address, except a switch's table: `tables` shows from the instructions that the number
    is compared with the table's last entry first, and then every entry is followed like any other code;
  * writes to no variable of the image by name, and calls only the imports in ALLOWED;
  * reads by name, or takes the address of, only variables that no instruction of the whole image writes by name;
  * where it takes such an address: writes nothing through it, and keeps it only in registers and on the stack. It is
    followed through copies, sums, calls and returns (`follow`), and may not leave the piece.
The compiler's guard of the stack needs no exception. Its failure path ends in `int 0x29`, which ends the program. The
older path beside it, for a Windows that lacks this, writes variables; it is left out only where hn-win32's own source
says that it answers yes (`features`). The guard's value counts as unchanging only if `guard` shows that nothing but the
start of the DLL sets it.
`--self-test` shows on a few hand-made instructions, without any game file, that each of these is caught.
What the pieces are handed by address (the file, the sound and their buffers) cannot be seen here.
"""

import bisect
import concurrent.futures
import itertools
import pathlib
import re
import struct
import sys
from typing import Any, NamedTuple

import capstone
import pefile
from capstone import x86

HERE = pathlib.Path(__file__).resolve().parents[1]
GAMES = pathlib.Path.home() / "Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
CRATES = {
    "halo3": "hn-h3",
    "halo3odst": "hn-odst",
    "haloreach": "hn-reach",
    "halo4": "hn-h4",
    "groundhog": "hn-groundhog",
}
# The first two only touch what they are given. The third answers with a variable of the thread. SwitchToFiber takes the
# turn for itself (hn-win32), and abort ends the program.
ALLOWED = {"memcpy", "memset", "GetCurrentThreadId", "SwitchToFiber", "abort"}
STACK_END = "gs:[0x10]"
# Imports that are handed nothing they write through; of memcpy only the first argument is written.
BLIND = {"GetCurrentThreadId", "SwitchToFiber", "abort"}
# Instructions whose first operand, if in memory, is only read.
ONLY_READ = {"cmp", "test", "push", "call", "jmp", "bt", "nop", "mul", "imul", "div", "idiv", "comiss", "comisd", "ucomiss", "ucomisd", "prefetcht0", "prefetchnta"}
ARGUMENTS = ("rcx", "rdx", "r8", "r9")
VOLATILE = {"rax", "rcx", "rdx", "r8", "r9", "r10", "r11"} | {f"xmm{n}" for n in range(6)}
FENCES = {"pause", "mfence", "sfence", "lfence", "syscall", "cpuid", "rdtsc", "rdtscp", "serialize", "clflush", "clflushopt", "clwb"}
FENCES |= {"xbegin", "xend", "xabort", "xtest", "monitor", "mwait", "umonitor", "umwait", "tpause"}
# These ask or change the processor itself. Capstone does not list every register they write, so `known` forgets all.
FENCES |= {"rdpkru", "wrpkru", "xgetbv", "xsetbv", "rdpmc", "rdpru", "rdmsr", "wrmsr", "sysenter", "sysexit", "sysexitq", "sysret", "sysretq"}
FENCES |= {"vmcall", "vmmcall", "vmfunc", "getsec", "enclu", "encls", "enclv"}
# These only compute, but answer in ecx or xmm0 without naming it. `known` forgets all after them as well.
UNNAMED = {f"{v}pcmp{kind}str{to}" for v in ("", "v") for kind in "ei" for to in "im"}
# These reach the thread's block without naming gs or fs.
THREAD = {"rdfsbase", "rdgsbase", "wrfsbase", "wrgsbase", "swapgs"}
# After these a 32-bit register is written, and the upper half of the full one is zero.
CLEARS = {"mov", "movzx", "lea", "add", "sub", "and", "or", "xor", "shr"}
# Instructions that use no register but the ones they name (and the stack pointer). `ignores` takes no others, because
# capstone does not list every hidden use: it misses those of syscall, sysexit, pcmpestrm, rdpkru and wrpkru.
PLAIN = {"mov", "movzx", "movsxd", "lea", "add", "sub", "and", "or", "xor", "cmp", "test", "push", "pop", "nop", "ret", "jmp"}
FASTFAIL = 23  # PF_FASTFAIL_AVAILABLE


def bare(x: Any) -> str:
    """The instruction's name; a jump, call or return without a prefix like `bnd`, which changes nothing about it."""
    last = x.mnemonic.split()[-1]
    return last if last in ("ret", "call") or last[0] == "j" else x.mnemonic


def goes(x: Any) -> int | None:
    """Where a jump goes, if the instruction says so itself."""
    jumps = x.group(x86.X86_GRP_JUMP) or x.mnemonic.startswith("loop")
    return x.operands[0].imm if jumps and x.operands[0].type == x86.X86_OP_IMM else None


def ends(x: Any) -> bool:
    """Nothing after it runs. `int 0x29` ends the program: on Windows, and in the converted code (`y0_fastfail`)."""
    return bare(x) in ("jmp", "ret", "int3") or (x.mnemonic == "int" and x.operands[0].imm & 0xFF == 0x29)


def features(source: str) -> frozenset[int]:
    """What hn-win32's IsProcessorFeaturePresent says yes to. Nothing, unless it is exactly the function known here."""
    head = "static void h_IsProcessorFeaturePresent(y0_ctx* c) { uint32_t f = (uint32_t)c->rcx; static const uint8_t yes[] = { "
    tail = " }; int r = 0; for (size_t i = 0; i < sizeof yes; i++) if (yes[i] == f) r = 1; RET(c, r); }"
    text = " ".join(source.split())
    found = re.findall(re.escape(head) + r"([0-9, ]+)" + re.escape(tail), text)
    if len(found) != 1 or text.count("h_IsProcessorFeaturePresent") != 1:
        return frozenset()
    return frozenset(int(n) for n in found[0].split(","))


class Flow(NamedTuple):
    """One function, as far as it can run."""

    code: dict[int, Any]
    arms: dict[int, tuple[int, ...]]  # jumps through a table, with every place they can go
    asked: set[int]  # calls that only ask for FASTFAIL
    never: set[int]  # the branches for the answer no


class Image:
    def __init__(self, path: pathlib.Path) -> None:
        pe: Any = pefile.PE(str(path), fast_load=True)
        pe.parse_data_directories([1, 3])
        self.bytes = bytes(pe.get_memory_mapped_image())
        base = pe.OPTIONAL_HEADER.ImageBase
        listed = getattr(pe, "DIRECTORY_ENTRY_IMPORT", [])
        self.imports = {i.address - base: (i.name or b"#").decode() for d in listed for i in d.imports}
        self.base, self.entry = base, pe.OPTIONAL_HEADER.AddressOfEntryPoint
        pe.parse_data_directories([10])
        setup = getattr(pe, "DIRECTORY_ENTRY_LOAD_CONFIG", None)
        self.cookie = setup.struct.SecurityCookie - base if setup and setup.struct.SecurityCookie else -1
        self.features = features((HERE / "crates/hn-win32/c/kernel32.c").read_text())
        self.flows: dict[int, Flow] = {}
        self.used: dict[int, frozenset[str] | None] = {}
        self.sections = [(s.VirtualAddress, s.VirtualAddress + max(s.Misc_VirtualSize, s.SizeOfRawData), s.Characteristics) for s in pe.sections]
        table = pe.OPTIONAL_HEADER.DATA_DIRECTORY[3]
        self.functions = sorted(struct.unpack_from("<II", self.bytes, at) for at in range(table.VirtualAddress, table.VirtualAddress + table.Size, 12))
        self.reader: Any = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
        self.reader.detail = True

    def may_change(self, place: int) -> bool:
        return any(a <= place < b and kind & 0x80000000 for a, b, kind in self.sections)

    def read(self, at: int) -> Any:
        x: Any = next(self.reader.disasm(self.bytes[at : at + 16], at), None)
        if x is None:
            raise SystemExit(f"{at:#x} is no instruction")
        return x

    def walk(self, start: int) -> list[Any]:
        return list(self.flow(start).code.values())

    def flow(self, start: int) -> Flow:
        """One function, along its jumps, so that small ones without an entry in the table work as well."""
        if start not in self.flows:
            refused: set[int] = set()  # tables and questions that did not hold up
            arms: dict[int, tuple[int, ...]] = {}
            while True:
                now = self.along(start, arms, refused)
                found, read = self.tables(now, start)
                # More code can only take a proof away. What has lost its proof stays refused, and all starts again.
                lost = {a for a in arms if found.get(a) != arms[a]} | self.overlaps(now, read) | self.entered(now, start)
                if lost - refused:
                    refused |= lost
                    arms = {}
                    continue
                found = {a: t for a, t in found.items() if a not in refused}
                if found == arms:
                    break
                arms = found
            self.flows[start] = now
        return self.flows[start]

    def along(self, start: int, arms: dict[int, tuple[int, ...]], refused: set[int]) -> Flow:
        now = Flow({}, arms, set(), set())
        todo = [start]
        while todo:
            at = todo.pop()
            while at not in now.code:
                x = self.read(at)
                now.code[at] = x
                question = None if at in refused else self.question(x)
                if question:
                    now.asked.add(question[1].address)
                    now.never.add(question[3].address)
                to = goes(x)
                if to is not None and at not in now.never:
                    todo.append(to)
                todo += arms.get(at, ())
                if ends(x):
                    break
                at += x.size
        return now

    def question(self, x: Any) -> list[Any] | None:
        """`mov ecx, 23; call IsProcessorFeaturePresent; test eax, eax; je OLD; mov ecx, N; int 0x29`: these six, if x begins them.

        hn-win32 always says yes, so OLD never runs. The six have to follow each other directly."""
        if FASTFAIL not in self.features or (x.mnemonic, x.op_str) != ("mov", f"ecx, {FASTFAIL:#x}"):
            return None
        run = [x]
        while len(run) < 6:
            after = next(self.reader.disasm(self.bytes[run[-1].address + run[-1].size :][:16], run[-1].address + run[-1].size), None)
            if after is None:
                return None
            run.append(after)
        _, call, test, je, why, end = run
        if bare(call) != "call" or (test.mnemonic, test.op_str) != ("test", "eax, eax") or bare(je) != "je":
            return None
        if why.mnemonic != "mov" or not why.op_str.startswith("ecx, ") or why.operands[1].type != x86.X86_OP_IMM:
            return None
        if end.mnemonic != "int" or not ends(end):
            return None
        door = self.read(call.operands[0].imm) if call.operands[0].type == x86.X86_OP_IMM else call
        if door is not call and bare(door) != "jmp":
            return None
        # The import's own eight bytes, not a place that a segment register moves.
        at = door.operands[0]
        if at.type != x86.X86_OP_MEM or at.size != 8 or at.mem.segment or at.mem.index or door.addr_size != 8:
            return None
        if [self.imports.get(place) for place, _ in self.named(door)] != ["IsProcessorFeaturePresent"]:
            return None
        return run

    def entered(self, now: Flow, start: int) -> set[int]:
        """Questions that a jump or the call of the function enters behind their first byte, or whose bytes also run as
        other instructions."""
        if not now.asked:
            return set()
        to = {start} | {goes(x) for x in now.code.values()} | {t for arms in now.arms.values() for t in arms}
        out = set()
        for at, first in now.code.items():
            question = self.question(first)
            if question is None:
                continue
            end = question[-1].address + question[-1].size
            own = {x.address for x in question}
            jumped = any(t is not None and at < t < end for t in to)
            if jumped or any(a not in own and a < end and at < a + x.size for a, x in now.code.items()):
                out.add(at)
        return out

    def overlaps(self, now: Flow, read: dict[int, tuple[int, int]]) -> set[int]:
        """All jumps through tables, if an instruction lies across another one or in a table."""
        if not now.arms:
            return set()
        spans = sorted({(a, a + x.size) for a, x in now.code.items()} | {read[a] for a in now.arms if a in read})
        return set(now.arms) if any(a[1] > b[0] for a, b in itertools.pairwise(spans)) else set()

    def tables(self, now: Flow, start: int) -> tuple[dict[int, tuple[int, ...]], dict[int, tuple[int, int]]]:
        """Every place that each jump through a table can go, where that is certain, and where its table lies.

        Followed for each register, along all ways through the function; where two ways meet, only what both say stays:
          ("at", P)          the address P of the image
          ("low", N, Z)      the lower 32 bits are at most N (None: anything); Z: the upper 32 are zero
          ("entry", T, N, S) one of the entries 0 to N of the table of 32-bit numbers at T; S: with its sign
          ("arm", T, N, S, P) the same plus the address P
        and in "flags" the comparison of a register with a number that was the instruction just before."""
        found: dict[int, tuple[int, ...]] = {}
        read: dict[int, tuple[int, int]] = {}
        if not any(bare(x) == "jmp" and x.operands[0].type == x86.X86_OP_REG for x in now.code.values()):
            return found, read
        states: dict[int, dict[str, Any]] = {start: {}}
        todo = [start]
        while todo:
            at = todo.pop()
            x = now.code[at]
            before = states[at]
            state = self.known(x, before)
            to = goes(x)
            ways = [(t, state) for t in now.arms.get(at, ())]
            if to is not None and at not in now.never:
                ways.append((to, self.bounded(x, before, state, True)))
            if not ends(x):
                ways.append((at + x.size, self.bounded(x, before, state, False)))
            for place, new in ways:
                if place in states:
                    old = states[place]
                    new = {r: v for r in old.keys() & new.keys() if (v := self.both(old[r], new[r])) is not None}
                    if new == old:
                        continue
                states[place] = new
                todo.append(place)
        for at, state in states.items():
            x = now.code[at]
            if bare(x) == "jmp" and x.operands[0].type == x86.X86_OP_REG and x.operands[0].size == 8:
                value = state.get(whole(x.reg_name(x.operands[0].reg)))
                if value and value[0] == "arm":
                    arms = self.entries(at, *value[1:])
                    if arms:
                        found[at], read[at] = arms, (value[1], value[1] + 4 * value[2] + 4)
        return found, read

    @staticmethod
    def both(a: Any, b: Any) -> Any:
        if a == b:
            return a
        if a[0] == b[0] == "low":
            most = None if None in (a[1], b[1]) else max(a[1], b[1])
            return ("low", most, a[2] and b[2])
        return None

    @staticmethod
    def bounded(x: Any, before: dict[str, Any], state: dict[str, Any], taken: bool) -> dict[str, Any]:
        """What the way a branch goes says about the register compared just before."""
        kind = {("ja", False): 0, ("jbe", True): 0, ("jae", False): 1, ("jb", True): 1}.get((bare(x), taken))
        if kind is None or "flags" not in before:
            return state
        register, size, number = before["flags"]
        most = number - kind
        if not 0 <= most < 1 << 31:
            return state
        old = before.get(register)
        return state | {register: ("low", most, size == 8 or bool(old and old[0] == "low" and old[2]))}

    def known(self, x: Any, before: dict[str, Any]) -> dict[str, Any]:
        """What is known of the registers after one instruction. What is not understood here is forgotten."""
        name, ops = bare(x), x.operands
        if name in ("call", "int") or name in FENCES | UNNAMED:
            return {}
        state = {r: v for r, v in before.items() if r != "flags"}
        reg = lambda o: whole(x.reg_name(o.reg))
        kinds = [o.type for o in ops]
        if name == "cmp" and kinds == [x86.X86_OP_REG, x86.X86_OP_IMM] and ops[0].size in (4, 8):
            return state | {"flags": (reg(ops[0]), ops[0].size, ops[1].imm & ((1 << 8 * ops[0].size) - 1))}
        value: Any = None
        if name == "cdqe":
            source = state.get("rax")
            value = ("low", source[1], True) if source and source[0] == "low" and source[1] is not None else None
        elif len(ops) == 2 and ops[0].type == x86.X86_OP_REG and ops[0].size in (4, 8):
            value = self.result(x, name, state)
            if value is None and ops[0].size == 4 and name in CLEARS:
                value = ("low", None, True)
        written = {whole(x.reg_name(r)) for r in (*x.regs_access()[1], *x.regs_write)}
        if ops and ops[0].type == x86.X86_OP_REG and name not in ("test", "cmp"):
            written.add(reg(ops[0]))
        if name.startswith(("xchg", "xadd", "cmpxchg")):
            written |= {reg(o) for o in ops if o.type == x86.X86_OP_REG}
        for r in written:
            state.pop(r, None)
        if value is not None:
            state["rax" if name == "cdqe" else reg(ops[0])] = value
        return state

    def result(self, x: Any, name: str, state: dict[str, Any]) -> Any:
        """The steps from a number to the address of a table's code."""
        to, source = x.operands
        if source.type == x86.X86_OP_REG:
            value = state.get(whole(x.reg_name(source.reg)))
            if name == "mov" and to.size == source.size == 8:
                return value
            if name in ("mov", "movsxd") and source.size == 4 and value and value[0] == "low" and value[1] is not None:
                return ("low", value[1], True)  # at most 2^31 - 1, so the sign is always 0
            old = state.get(whole(x.reg_name(to.reg)))
            if name == "add" and to.size == 8 and old and value and {old[0], value[0]} == {"entry", "at"}:
                entry, base = (old, value) if old[0] == "entry" else (value, old)
                return ("arm", *entry[1:], base[1])
            return None
        if source.type != x86.X86_OP_MEM or source.mem.segment or x.addr_size != 8:
            return None
        if name == "lea" and to.size == 8 and source.mem.base == x86.X86_REG_RIP and not source.mem.index:
            return ("at", x.address + x.size + source.mem.disp)
        if (name, to.size) in (("mov", 4), ("movsxd", 8)) and source.size == 4 and source.mem.scale == 4 and source.mem.base and source.mem.index:
            base, number = (state.get(whole(x.reg_name(r))) for r in (source.mem.base, source.mem.index))
            if base and base[0] == "at" and number and number[0] == "low" and number[1] is not None and number[2]:
                return ("entry", base[1] + source.mem.disp, number[1], name == "movsxd")
        return None

    def entries(self, jump: int, table: int, last: int, signed: bool, base: int) -> tuple[int, ...]:
        """Where the entries 0 to `last` lead; nothing if the table can change or one leads out of the jump's function."""
        n = bisect.bisect_right(self.functions, (jump, 1 << 32)) - 1
        end = table + 4 * (last + 1)
        fixed = any(a <= table and end <= b and kind & 0x40000000 and not kind & 0x80000000 for a, b, kind in self.sections)
        if n < 0 or not fixed or end > len(self.bytes):
            return ()
        first, behind = self.functions[n]
        code = any(a <= first and behind <= b and kind & 0x20000000 and not kind & 0x80000000 for a, b, kind in self.sections)
        numbers = struct.unpack_from(f"<{last + 1}{'i' if signed else 'I'}", self.bytes, table)
        arms = {(base + number) % (1 << 64) for number in numbers}
        if not code or not first <= jump < behind or not all(first <= a < behind for a in arms):
            return ()
        return tuple(sorted(arms))

    def ignores(self, target: Any, register: str) -> bool:
        """Whether a called function is made of plain instructions, calls nothing, stays in known code, and never uses this register."""
        if target.type != x86.X86_OP_IMM:
            return False
        if target.imm not in self.used:
            self.used[target.imm] = self.uses(target.imm)
        used = self.used[target.imm]
        return used is not None and register not in used

    def uses(self, start: int) -> frozenset[str] | None:
        """Every register such a function uses in any way; None if it is not such a function."""
        flow = self.flow(start)
        used: set[str] = set()
        for x in flow.code.values():
            if bare(x) not in PLAIN and not bare(x).startswith("cmov") and (goes(x) is None or bare(x)[0] != "j"):
                return None
            if bare(x) == "jmp" and goes(x) is None and x.address not in flow.arms:
                return None
            named = [r for o in x.operands for r in ((o.reg,) if o.type == x86.X86_OP_REG else (o.mem.base, o.mem.index) if o.type == x86.X86_OP_MEM else ()) if r]
            used |= {whole(x.reg_name(r)) for r in (*named, *x.regs_access()[0], *x.regs_access()[1], *x.regs_read, *x.regs_write)}
        return frozenset(used)

    def distances(self, low: int, high: int) -> list[tuple[int, int]]:
        """Every four bytes of code that lead from their own end to a place from `low` to before `high`, and the place."""
        out = []
        for a, b, kind in self.sections:
            if kind & 0x20000000:
                for shift in range(4):
                    size = (min(b, len(self.bytes)) - a - shift) // 4 * 4
                    for at, (distance,) in zip(range(a + shift, b, 4), struct.iter_unpack("<i", self.bytes[a + shift : a + shift + size]), strict=False):
                        if low <= at + 4 + distance < high:
                            out.append((at, at + 4 + distance))
        return out

    def guard(self) -> str:
        """Why the stack guard's value might change while the game runs. Nothing if only the start of the DLL sets it."""
        ends_at = dict(self.functions)
        starts = [a for a, _ in self.functions]

        def holds(place: int) -> int | None:
            n = bisect.bisect_right(starts, place) - 1
            return starts[n] if n >= 0 and place < ends_at[starts[n]] else None

        # Everything that writes any of its eight bytes, or takes their address, read from every byte it could begin at.
        # The saves of the whole processor write up to 4096 bytes, and capstone gives them no size.
        setters = set()
        for at, near in self.distances(self.cookie - 4096, self.cookie + 8):
            if near < self.cookie - 512 and self.bytes[at - 3 : at - 1] not in (b"\x0f\xae", b"\x0f\xc7"):
                continue
            f = holds(at)
            for start in range(max(at - 11, 0), at):
                x: Any = next(self.reader.disasm(self.bytes[start : start + 16], start), None)
                for place, o in self.named(x) if x and start + x.size >= at + 4 else ():
                    saves = x.mnemonic.startswith(("fxsave", "xsave", "fnsave", "fnstenv"))
                    size = 1 if x.mnemonic == "lea" else 4096 if saves or not o.size else o.size
                    writes = saves or x.mnemonic == "lea" or o.access & capstone.CS_AC_WRITE
                    if place < self.cookie + 8 and self.cookie < place + size and writes:
                        if x.mnemonic == "lea" or f is None:
                            return f"{x.address:#x} {x.mnemonic} {x.op_str}"
                        setters.add(f)
        if len(setters) != 1:
            return f"{len(setters)} functions write it"
        setter = setters.pop()
        # The DLL's entry: nothing but Windows' loader may know it, and it calls the setter for the first start only.
        call = None
        at, tested = self.entry, False
        prefix = set()  # the instructions from the start up to the call
        while call is None:
            x = self.read(at)
            prefix.add(at)
            if (x.mnemonic, x.op_str) == ("cmp", "edx, 1"):
                skip, then = self.read(at + x.size), self.read(at + x.size + self.read(at + x.size).size)
                prefix |= {skip.address, then.address}
                tested = bare(skip) == "jne" and bare(then) == "call" and goes(skip) == then.address + then.size and then.operands[0].type == x86.X86_OP_IMM and then.operands[0].imm == setter
                call = then
            elif goes(x) is not None or bare(x) in ("call", "jmp", "ret", "int", "int3") or bare(x) in FENCES | UNNAMED or "rdx" in {whole(x.reg_name(r)) for r in (*x.regs_access()[1], *x.regs_write)}:
                break
            at += x.size
        if not tested or call is None:
            return "the start of the DLL does not set it"
        # The start runs from its first byte to the call once for each time it is called, and never as other instructions.
        behind = call.address + call.size
        for x in self.walk(self.entry):
            to = goes(x)
            if to is None and bare(x) == "jmp":
                return f"the start of the DLL jumps through an address: {x.address:#x}"
            if to is not None and self.entry <= to < behind:
                return f"the start of the DLL goes back to the call that sets it: {x.address:#x}"
            if x.address not in prefix and x.address < behind and self.entry < x.address + x.size:
                return f"the start of the DLL also runs as other instructions: {x.address:#x}"
        for low, high in ((setter, ends_at[setter]), (self.entry, behind)):
            what = "the function that sets it" if low == setter else "the start of the DLL"
            for at, place in self.distances(low, high):
                if low <= at < high or at == behind - 4:
                    continue
                # A call, a jump, a jump with a condition or a lea; to its first instruction whatever it is.
                a, b = self.bytes[at - 2], self.bytes[at - 1]
                if place == low or b in (0xE8, 0xE9) or (a == 0x0F and b & 0xF0 == 0x80) or (a == 0x8D and b & 0xC7 == 5):
                    return f"something else leads to {what}: {at:#x}"
            # The jumps of two bytes, which reach 128 bytes: every byte that could begin one counts.
            for at in range(max(low - 130, 0), min(high + 128, len(self.bytes) - 1)):
                b = self.bytes[at]
                if low <= at < high or not (b == 0xEB or 0x70 <= b <= 0x7F or 0xE0 <= b <= 0xE3):
                    continue
                if not any(p <= at < q and kind & 0x20000000 for p, q, kind in self.sections):
                    continue
                if low <= at + 2 + int.from_bytes(self.bytes[at + 1 : at + 2], signed=True) < high:
                    return f"a short jump may lead to {what}: {at:#x}"
        # Their addresses as data: whole, or from the image's start. The list of functions names each once.
        for place in (setter, self.entry):
            listed = place in ends_at
            inner = self.bytes[min(a for a, _, _ in self.sections) :]
            if inner.count(struct.pack("<Q", self.base + place)) or inner.count(struct.pack("<I", place)) > listed:
                return f"the address {place:#x} is kept somewhere"
        return ""

    def named(self, x: Any) -> list[tuple[int, Any]]:
        """The variables an instruction names, with the operand."""
        return [(x.address + x.size + o.mem.disp, o) for o in x.operands if o.type == x86.X86_OP_MEM and o.mem.base == x86.X86_REG_RIP]

    def writers(self, places: set[int]) -> list[str]:
        """Instructions anywhere in the image that write to one of these variables by name."""
        # Every four bytes of code that could be the distance to one of them; then only those functions are read.
        starts = [a for a, _ in self.functions]
        near: set[int] = set()
        low, high = min(places) - 16, max(places) + 16
        for a, b, kind in self.sections:
            if kind & 0x20000000:
                for shift in range(4):
                    size = (b - a - shift - 4) // 4 * 4
                    for n, (distance,) in enumerate(struct.iter_unpack("<i", self.bytes[a + shift : a + shift + size])):
                        if low <= a + shift + 4 * n + 4 + distance <= high:
                            near.add(starts[max(bisect.bisect_right(starts, a + shift + 4 * n) - 1, 0)])
        found = []
        ends = dict(self.functions)
        for f in sorted(near):
            for x in self.reader.disasm(self.bytes[f : ends[f]], f):
                for place, operand in self.named(x):
                    if x.mnemonic != "lea" and operand.access & capstone.CS_AC_WRITE and any(place < p + 16 and p < place + operand.size for p in places):
                        found.append(f"{x.address:#x} {x.mnemonic} {x.op_str}")
        return found


def whole(name: str) -> str:
    """The full register that a part of one belongs to."""
    if name.startswith(("xmm", "ymm", "zmm")):
        return "xmm" + name[3:]
    if name[0] == "r" and name[1:].rstrip("dwb").isdigit():
        return name.rstrip("dwb")
    for full, parts in (("rax", "eax ax al ah"), ("rbx", "ebx bx bl bh"), ("rcx", "ecx cx cl ch"), ("rdx", "edx dx dl dh"),
                        ("rsi", "esi si sil"), ("rdi", "edi di dil"), ("rbp", "ebp bp bpl"), ("rsp", "esp sp spl")):
        if name in parts.split():
            return full
    return name


Tainted = frozenset[Any]  # register names, and stack slots as offsets from the stack pointer at the function's entry


def follow(image: Image, root: int, functions: set[int] | None = None) -> list[str]:
    """What is done with the address of a changeable variable, from where it is taken, that the piece may not do."""
    bad: set[str] = set()
    done: dict[tuple[int, Tainted], Tainted] = {}

    def run(start: int, given: Tainted) -> Tainted:
        """One function with these registers and slots holding such an address. Gives the registers that do at its end."""
        if (start, given) in done:
            return done[start, given]
        done[start, given] = frozenset()  # a function that calls itself gives nothing new
        flow = image.flow(start)
        code = flow.code
        states: dict[int, tuple[Tainted, dict[str, int]]] = {start: (given, {"rsp": 0})}
        todo, out = [start], set()
        while todo:
            at = todo.pop()
            x = code[at]
            tainted, stack = states[at]
            tainted, stack, returned = step(x, set(tainted), dict(stack), at in flow.asked)
            out |= returned
            after = list(flow.arms.get(at, ()))
            to = goes(x)
            if to is not None and at not in flow.never:
                after.append(to)
            if not ends(x):
                after.append(at + x.size)
            for to in after:
                if to not in code:
                    continue
                if to in states:
                    old, offsets = states[to]
                    new = (old | tainted, {r: o for r, o in offsets.items() if stack.get(r) == o})
                    if new == (old, offsets):
                        continue
                else:
                    new = (frozenset(tainted), stack)
                states[to] = new
                todo.append(to)
        done[start, given] = frozenset(out)
        return done[start, given]

    def step(x: Any, tainted: set[Any], stack: dict[str, int], asked: bool) -> tuple[frozenset[Any], dict[str, int], set[str]]:
        say = f"{x.address:#x} {x.mnemonic} {x.op_str}"
        name = bare(x)
        ops = x.operands
        reg = lambda o: whole(x.reg_name(o.reg))
        parts = lambda o: [whole(x.reg_name(r)) for r in (o.mem.base, o.mem.index) if r and r != x86.X86_REG_RIP]

        def slot(o: Any) -> int | None:
            """The stack slot a memory operand names, if it is one at a fixed place."""
            if o.mem.index or not o.mem.base:
                return None
            base = stack.get(reg_base) if (reg_base := whole(x.reg_name(o.mem.base))) else None
            return None if base is None else base + o.mem.disp

        def on_stack(o: Any) -> bool:
            return any(r in stack for r in parts(o))

        if name == "ret":
            return frozenset(tainted), stack, {t for t in tainted if t in ("rax", "xmm0")}
        if asked:
            return frozenset(tainted - VOLATILE), {r: o for r, o in stack.items() if r not in VOLATILE}, set()
        if name == "jmp" and ops[0].type == x86.X86_OP_MEM:
            # An import at the end of a function, or behind a door of its own, gets what a called one gets.
            called = next((image.imports[place] for place, _ in image.named(x) if place in image.imports), None)
            taken = () if called in BLIND else ARGUMENTS[:1] if called in ("memcpy", "memset") else ARGUMENTS
            if any(a in tainted for a in taken):
                bad.add(f"hands the address to {called or 'an unknown function'}: {say}")
        if name == "call":
            target = ops[0]
            # A callee is followed even when the stack pointer is lost; only parked addresses cannot be passed on then.
            top = stack.get("rsp")
            if top is None:
                if any(isinstance(t, int) for t in tainted):
                    bad.add(f"the stack cannot be followed: {say}")
                top = 0
            # What the callee provably never uses is the same after the call: still the address, or still our stack.
            kept = {r for r in VOLATILE if (r in stack or r in tainted) and image.ignores(target, r)}
            # A pointer to our own stack, handed on, would let the callee read an address parked there.
            for a in ARGUMENTS:
                if a in stack and any(isinstance(t, int) and t >= stack[a] for t in tainted) and a not in kept:
                    bad.add(f"hands on the stack where the address lies: {say}")
            returned: Tainted = frozenset()
            if target.type == x86.X86_OP_IMM:
                inside = {t for t in tainted if isinstance(t, str)} | {t - top + 8 for t in tainted if isinstance(t, int) and t >= top}
                returned = run(target.imm, frozenset(inside))
            else:
                called = next((image.imports[place] for place, _ in image.named(x) if place in image.imports), None)
                taken = () if called in BLIND else ARGUMENTS[:1] if called in ("memcpy", "memset") else ARGUMENTS
                if any(a in tainted for a in taken):
                    bad.add(f"hands the address to {called or 'an unknown function'}: {say}")
            lost = VOLATILE - kept
            return frozenset(tainted - lost) | returned, {r: o for r, o in stack.items() if r not in lost}, set()
        if name == "push":
            stack["rsp"] = stack.get("rsp", 0) - 8
            tainted.discard(stack["rsp"])
            if ops[0].type == x86.X86_OP_REG and reg(ops[0]) in tainted:
                tainted.add(stack["rsp"])
            return frozenset(tainted), stack, set()
        if name == "pop":
            to, top = reg(ops[0]), stack.get("rsp", 0)
            tainted.discard(to)
            stack.pop(to, None)
            if top in tainted:
                tainted.add(to)
            stack["rsp"] = top + 8
            return frozenset(tainted), stack, set()

        implicit_read, implicit_write = x.regs_read, x.regs_write
        sources = {whole(x.reg_name(r)) for r in implicit_read}
        fresh = name.startswith(("mov", "lea", "cvt", "set", "vmov"))
        for n, o in enumerate(ops):
            if o.type == x86.X86_OP_REG and (n > 0 or not fresh):
                sources.add(reg(o))
        value = bool(sources & tainted)
        if name in ("xor", "sub", "pxor", "xorps", "xorpd") and len(ops) == 2 and ops[0].type == ops[1].type == x86.X86_OP_REG and ops[0].reg == ops[1].reg:
            value = False
        written_memory = None
        for n, o in enumerate(ops):
            if o.type == x86.X86_OP_IMM:
                continue
            if o.type == x86.X86_OP_REG:
                continue
            if name == "lea":
                if o.mem.base == x86.X86_REG_RIP:
                    value = image.may_change(x.address + x.size + o.mem.disp)
                else:
                    value = any(r in tainted for r in parts(o))
                continue
            writes = bool(o.access & capstone.CS_AC_WRITE) or (n == 0 and name not in ONLY_READ)
            if writes and any(r in tainted for r in parts(o)):
                bad.add(f"writes through the address: {say}")
            if writes:
                written_memory = o
            if n > 0 or name in ONLY_READ or not fresh:
                at = slot(o)
                if at is not None:
                    # Any part of the load that overlaps a parked address counts.
                    value |= any(isinstance(t, int) and t < at + o.size and at < t + 8 for t in tainted)
                elif on_stack(o):
                    value |= any(isinstance(t, int) for t in tainted)
                elif o.size == 8 and any(r in tainted for r in parts(o)):
                    value = True  # eight bytes out of the table could be an address themselves
        if written_memory is not None:
            at = slot(written_memory)
            if at is not None:
                if value:
                    tainted.add(at)
                elif written_memory.size >= 8 and name == "mov":
                    tainted.discard(at)
            elif value:
                bad.add(f"keeps the address in memory: {say}")

        targets = {whole(x.reg_name(r)) for r in implicit_write}
        if ops and ops[0].type == x86.X86_OP_REG and name not in ONLY_READ - {"imul", "mul", "div", "idiv"}:
            targets.add(reg(ops[0]))
        if name == "xchg":
            targets |= {reg(o) for o in ops if o.type == x86.X86_OP_REG}
        targets -= {"rflags", "eflags", "rip"}
        # Where the stack pointer and its copies point.
        moved = None
        if len(ops) == 2 and ops[0].type == x86.X86_OP_REG:
            if name == "mov" and ops[1].type == x86.X86_OP_REG:
                moved = stack.get(reg(ops[1]))
            elif name == "lea" and ops[1].mem.base != x86.X86_REG_RIP:
                moved = slot(ops[1])
            elif name in ("add", "sub") and ops[1].type == x86.X86_OP_IMM and reg(ops[0]) in stack:
                moved = stack[reg(ops[0])] + (ops[1].imm if name == "add" else -ops[1].imm)
        # A frame whose size is in a register (after __chkstk), or an aligned one: counted from far below, so that places
        # named from the new stack pointer still agree with each other and meet none of the old ones.
        if moved is None and "rsp" in stack and name in ("sub", "and") and ops[0].type == x86.X86_OP_REG and reg(ops[0]) == "rsp":
            moved = stack["rsp"] - (1 << 32)
        for to in targets:
            stack.pop(to, None)
            if name.startswith("cmov"):
                if value:
                    tainted.add(to)
            elif value:
                tainted.add(to)
            else:
                tainted.discard(to)
        if moved is not None:
            stack[reg(ops[0])] = moved
        return frozenset(tainted), stack, set()

    if run(root, frozenset()):
        bad.add("gives the address back to whoever called the piece")
    # Every function the piece can reach has to have been followed, or a clean answer says nothing about it.
    skipped = (functions or set()) - {f for f, _ in done}
    if skipped:
        bad.add(f"not followed: {', '.join(f'{f:#x}' for f in sorted(skipped))}")
    return sorted(bad)


def reach(image: Image, root: int) -> tuple[set[int], set[str], set[int], list[str]]:
    """All functions, imports and variables that can be reached, and what may not be there."""
    seen: set[int] = set()
    imports: set[str] = set()
    read: set[int] = set()
    bad: list[str] = []
    guarded = False
    todo = [root]
    while todo:
        f = todo.pop()
        if f in seen:
            continue
        seen.add(f)
        flow = image.flow(f)
        for x in flow.code.values():
            if x.address in flow.asked:
                continue
            say = f"{x.address:#x} {x.mnemonic} {x.op_str}"
            to_memory = any(o.type == x86.X86_OP_MEM for o in x.operands)
            if 0xF0 in x.prefix or "lock" in x.mnemonic or x.mnemonic in FENCES or (x.mnemonic == "xchg" and to_memory):
                bad.append(f"atomic: {say}")
            if x.mnemonic in THREAD or (("gs:" in x.op_str or "fs:" in x.op_str) and STACK_END not in x.op_str):
                bad.append(f"the thread's block: {say}")
            for place, operand in image.named(x):
                if place in image.imports:
                    imports.add(image.imports[place])
                elif x.mnemonic == "lea":
                    # Read like a named one: nothing may write it by name. `follow` sees what is done with the address.
                    if image.may_change(place):
                        read.add(place)
                elif operand.access & capstone.CS_AC_WRITE:
                    bad.append(f"writes a variable: {say}")
                elif place == image.cookie and operand.size == 8:
                    guarded = True
                elif image.may_change(place):
                    read.add(place)
            if bare(x) in ("call", "jmp"):
                to = x.operands[0]
                if to.type == x86.X86_OP_IMM:
                    if bare(x) == "call":
                        todo.append(to.imm)
                elif x.address in flow.arms:
                    pass  # every arm is part of flow.code
                elif not any(place in image.imports for place, _ in image.named(x)):
                    bad.append(f"through an address: {say}")
    bad += [f"import {name}" for name in sorted(imports - ALLOWED)]
    changes = image.guard() if guarded else ""
    if changes:
        bad.append(f"the stack guard's value can change: {changes}")
    bad += follow(image, root, seen)
    return seen, imports, read, bad


def check(engine: str) -> tuple[bool, str]:
    image = Image(GAMES / engine / f"{engine}.dll")
    lines, good, pieces = [], True, 0
    for piece in ("unpack", "vorbis"):
        source = HERE / "crates" / CRATES[engine] / "src" / f"{piece}.rs"
        if not source.exists():
            continue
        found = re.search(r"^pub const PLACE: u32 = (0x[0-9a-f_]+);", source.read_text(), re.MULTILINE)
        if not found:
            raise SystemExit(f"{source}: no PLACE")
        pieces += 1
        root = int(found[1].replace("_", ""), 16)
        seen, imports, read, bad = reach(image, root)
        bad += [f"written elsewhere: {w}" for w in (image.writers(read) if read else [])]
        good = good and not bad
        written = sum(b.startswith(("writes a variable:", "written elsewhere:")) for b in bad)
        lines.append(f"{'FAIL' if bad else 'PASS'} {engine} {piece} at {root:#x}: {len(seen)} functions, imports {sorted(imports)}, {len(read)} variables read that could change, {written} written")
        lines += [f"     {b}" for b in bad[:20]]
    return good and pieces > 0, "\n".join(lines)


def by_hand(parts: dict[int, str]) -> Image:
    """An image of these bytes: code up to 0x200, then what is only read, and from 0x1000 what can change."""
    image = Image.__new__(Image)
    data = bytearray(b"\xcc" * 0x2000)
    for at, code in parts.items():
        data[at : at + len(code) // 2] = bytes.fromhex(code)
    image.bytes = bytes(data)
    image.imports, image.sections = {}, [(0, 0x200, 0x60000020), (0x200, 0x400, 0x40000040), (0x1000, 0x2000, 0xC0000040)]
    image.functions, image.flows, image.used, image.features = [(0, 0x100)], {}, {}, frozenset()
    image.base, image.entry, image.cookie = 0x180000000, -1, -1
    image.reader = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    image.reader.detail = True
    return image


def switch(arm: str, check: str = "83fa017711", index: str = "4863c2", before: str = "", table: int = 0x200, entries: tuple[int, ...] = ()) -> Image:
    """A switch of two as the compiler makes it: the first arm returns, the second is `arm`."""
    # lea rbx, [the image]; cmp edx, 1; ja END; movsxd rax, edx; mov r8d, [rbx + rax * 4 + table]; add r8, rbx; jmp r8; END: ret
    code = "488d1df9ffffff" + before + check + index + "448b8483" + struct.pack("<I", table).hex() + "4c03c3" "41ffe0" "c3"
    second = len(code) // 2
    if arm == "write":  # mov [0x1000], eax; ret
        arm = "8905" + struct.pack("<i", 0x1000 - second - 6).hex() + "c3"
    return by_hand({0: code + arm, table: struct.pack("<2I", *(entries or (second - 1, second))).hex()})


def guarded(change: dict[int, str] | None = None, yes: frozenset[int] = frozenset({FASTFAIL}), door: str = "IsProcessorFeaturePresent") -> Image:
    """The compiler's check of the stack guard at 0, what sets the guard's value at 0x80, and the DLL's start at 0xa0."""
    parts = {
        # cmp rcx, [0x1800]; jne FAIL; ret; FAIL: mov ecx, 23; call 0x40; test eax, eax; je OLD; mov ecx, 2; int 0x29
        0: "483b0df9170000" "7501" "c3" "b917000000" "e82c000000" "85c0" "7407" "b902000000" "cd29",
        0x1F: "8905db0f0000" "c3",  # OLD: mov [0x1000], eax; ret
        0x40: "ff25ba020000",  # jmp [0x300]
        0x80: "48890579170000" "c3",  # mov [0x1800], rax; ret
        0xA0: "83fa01" "7505" "e8d6ffffff" "c3",  # cmp edx, 1; jne over; call 0x80; over: ret
    }
    image = by_hand(parts)
    data = bytearray(image.bytes)
    for at, code in (change or {}).items():
        data[at : at + len(code) // 2] = bytes.fromhex(code)
    image.bytes = bytes(data)
    image.functions = [(0, 0x40), (0x80, 0x88), (0xA0, 0xAB), (0xC0, 0xC8)]
    image.imports, image.features, image.entry, image.cookie = {0x300: door}, yes, 0xA0, 0x1800
    return image


def self_test() -> int:
    """Hand-made functions at 0, a changeable variable at 0x1000. Each one that does something forbidden must be caught."""
    # lea rcx, [rip + 0xff9]
    take = "488d0df90f0000"
    cases = {
        "reads through it": (take + "8b01" "31c9" "c3", ""),
        "keeps it on the stack and reads": (take + "48894c2408" "488b442408" "8b00" "c3", ""),
        "writes through it": (take + "8901" "c3", "writes through"),
        "writes through a copy of it": (take + "4889ca" "4883c208" "8902" "c3", "writes through"),
        "keeps it in memory": (take + "48890a" "c3", "keeps the address"),
        "gives it back": (take + "4889c8" "c3", "gives the address back"),
        "a callee writes through it": (take + "e801000000" "c3" "c60100" "c3", "writes through"),
        # sub rsp, rax first, as after __chkstk: the call below must still be followed.
        "a callee writes through it, after a frame of unknown size": (take + "4829c4" "e801000000" "c3" "c60100" "c3", "writes through"),
        "a callee writes through it, from the stack": (take + "4883ec38" "48894c2420" "e805000000" "4883c438" "c3" "488b442428" "c60000" "c3", "writes through"),
    }
    park = take + "4883ec38" "48894c2420" "488d542420" "31c9" "e805000000" "4883c438" "c3"
    cases |= {
        "a callee gets the stack where it lies, and never uses that": (park + "31c0c3", ""),
        "a callee gets the stack where it lies, and writes through it": (park + "488b02c60000c3", "hands on the stack"),
        "a callee gets the stack where it lies, and hands it on": (park + "e801000000c3" "488b02c60000c3", "hands on the stack"),
        # The same, but after the call: mov rax, [rdx]; mov byte ptr [rax], 0. Then with the address itself in rdx.
        "a callee leaves a pointer to the stack alone, and the caller writes through it": (take + "4883ec38" "48894c2420" "488d542420" "31c9" "e80b000000" "488b02" "c60000" "4883c438" "c3" "31c0c3", "writes through"),
        "a callee leaves the address alone, and the caller writes through it": (("488d15f90f0000" "e804000000" "c60200" "c3" "31c0c3"), "writes through"),
    }
    hidden = {"mul": "f7e3", "div": "f7f3", "cdq": "99", "rdtsc": "0f31", "cpuid": "0fa2", "rep movsb": "f3a4", "syscall": "0f05", "pcmpestrm": "660f3a600600"}
    for name, code in hidden.items():
        cases[f"a callee gets the stack where it lies, and may use it unnamed ({name})"] = (park + code + "c3", "hands on the stack")
    results = [(what, expected, follow(by_hand({0: code}), 0)) for what, (code, expected) in cases.items()]
    clean = "31c0c3"  # xor eax, eax; ret
    table = {
        "a switch whose arms only compute": (switch(clean), ""),
        "a switch, compared the other way round (jbe)": (switch(clean, check="83fa017601c3"), ""),
        "an arm of a switch writes a variable": (switch("write"), "writes a variable"),
        "an arm of a switch is atomic": (switch("f0ff01c3"), "atomic"),
        "an arm of a switch calls through an address": (switch("ffd0c3"), "through an address"),
        "an arm of a switch writes through the address of a variable": (switch("890e" "c3", before="488d35f20f0000"), "writes through"),
        "a switch without a comparison": (switch(clean, check="0f1f440000"), "through an address"),
        "a switch with a comparison that minds the sign (jg)": (switch(clean, check="83fa017f11"), "through an address"),
        "a switch that compares another number": (switch(clean, check="83f9017711"), "through an address"),
        "a switch that uses another number than it compared": (switch(clean, index="8bc190"), "through an address"),
        "a switch whose number rdpkru changes after the comparison": (switch(clean, check="83fa017714", index="4863c2" "0f01ee"), "through an address"),
        # cmp ecx, 1; ja END; pcmpistri xmm0, xmm0, 0; movsxd rax, ecx
        "a switch whose number pcmpistri changes after the comparison": (switch(clean, check="83f9017717", index="660f3a63c000" "4863c1"), "through an address"),
        "a switch that compares with one entry too many": (switch(clean, check="83fa027711"), "through an address"),
        "a switch whose comparison is jumped over": (switch(clean, before="85c97505"), "through an address"),
        "a switch whose table can change": (switch(clean, table=0x1200), "through an address"),
        "a switch with an entry outside its function": (switch(clean, entries=(0x1D, 0x150)), "through an address"),
        "a switch with an entry inside an instruction": (switch(clean, entries=(0x1D, 0x10)), "through an address"),
    }
    old = "writes a variable"
    change = "the stack guard's value can change"
    guard = {
        "the guard of the stack": (guarded(), ""),
        "the guard, on a Windows that may say no": (guarded(yes=frozenset()), old),
        "the guard, asking for something else": (guarded({0xB: "18"}), old),
        "the guard, asking someone else": (guarded(door="IsDebuggerPresent"), old),
        "the guard, with the answer turned round": (guarded({0x16: "75"}), old),
        "a false end: goes on instead of ending, and writes": (guarded({0x1D: "9090"}), old),
        "a false end: another interrupt, which can come back": (guarded({0x1D: "cd2d"}), old),
        "a false end: writes a variable and returns": (guarded({0xA: "8905f00f0000c3"}), old),
        "a false end: writes a variable, then ends": (guarded({0xA: "8905f00f0000cd29"}), old),
        "a false end: returns, and its caller writes": (guarded({0xA: "e8f1000000" "8905eb0f0000" "c3", 0x100: "c3"}), old),
        "the guard, with a jump behind the question": (guarded({0x7: "750b90"}), old),
        "the guard, with a jump into the question's first instruction": (guarded({0x7: "750490"}), old),
        # The byte 0xb8 before it makes `mov eax, 0x17b9`, and what follows meets the question again at its test.
        "the guard, with other instructions across the question": (guarded({0x9: "b8"}), old),
        "the guard, asking through a segment register": (guarded({0x40: "65ff25b9020000"}), old),
        # jmp 0x60; lea rbx, [0x1000]; call into the question; ret. OLD: mov [rbx], eax; jmp to the question's beginning.
        "a call into the question, at its test": (guarded({0: "eb5e", 0x1F: "8903ebe7", 0x60: "488d1d990f0000" "e8a8ffffff" "c3"}), "writes through"),
        "a call into the question's first instruction": (guarded({0: "eb5e", 0x1F: "8903ebe7", 0x60: "488d1d990f0000" "e8a1ffffff" "c3"}), "writes through"),
        "the guard's value is written elsewhere": (guarded({0xC0: "48890539170000c3"}), change),
        "the address of the guard's value is taken elsewhere": (guarded({0xC0: "488d0539170000c3"}), change),
        "the guard's value is set again by another caller": (guarded({0xC0: "e8bbffffffc3"}), change),
        "the guard's value is set at any start": (guarded({0xA0: "0f1f00"}), change),
        "the start of the DLL changes edx before it looks (rdpmc)": (guarded({0xA0: "0f33" "83fa01" "7505" "e8d4ffffff" "c3"}), change),
        "the start of the DLL changes edx before it looks (rdpkru)": (guarded({0xA0: "0f01ee" "83fa01" "7505" "e8d3ffffff" "c3"}), change),
        # nop; AGAIN: cmp edx, 1; jne over; call 0x80; over: test ecx, ecx; jne AGAIN; ret
        "the start of the DLL goes back and sets the guard's value again": (guarded({0xA0: "90" "83fa01" "7505" "e8d5ffffff" "85c9" "75f2" "c3"}), change),
        "a short jump leads to the function that sets the guard's value": (guarded({0xC0: "ebbe"}), change),
        "a short jump leads to the start of the DLL": (guarded({0xC0: "ebde"}), change),
        "the guard's value lies in what fxsave writes": (guarded({0xC0: "0fae0539160000c3"}), change),
        "the function that sets the guard's value is kept as data": (guarded({0x1100: "8000008001000000"}), change),
    }
    for what, (image, expected) in (table | guard).items():
        results.append((what, expected, reach(image, 0)[3]))
    source = (HERE / "crates/hn-win32/c/kernel32.c").read_text()
    for what, text, says in (
        ("hn-win32 says yes to FASTFAIL", source, True),
        ("hn-win32 without 23 in its list", source.replace(" 20, 23, 28,", " 20, 28,"), False),
        ("hn-win32 with another function", source.replace("if (yes[i] == f) r = 1;", "if (yes[i] != f) r = 1;"), False),
    ):
        results.append((what, "", [] if (FASTFAIL in features(text)) == says else ["read wrongly"]))
    failed = 0
    for what, expected, found in results:
        good = any(expected in f for f in found) if expected else not found
        failed += not good
        print(f"{'PASS' if good else 'FAIL'} {what}: {found}")
    print(f"{len(results) - failed} of {len(results)} as they should be")
    return 1 if failed else 0


def main() -> int:
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    engines = sys.argv[1:] or list(CRATES)
    if set(engines) - set(CRATES):
        print(__doc__)
        return 2
    with concurrent.futures.ProcessPoolExecutor(len(engines)) as pool:
        results = list(pool.map(check, engines))
    print("\n".join(text for _, text in results))
    return 0 if all(good for good, _ in results) else 1


if __name__ == "__main__":
    sys.exit(main())
