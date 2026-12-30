"""The rules for large groups on the real engines:  coop_real.py RULES COLLECTION SCRATCH DLL_NAME ...

For every function a rule changes: both forms are converted, compiled and run on states that reach the place, and compared
with Unicorn on the file's bytes and on the changed bytes. Each rule then has to make the difference named here, and none
where it should not. Also: one wrong byte anywhere in any rule is refused. Prints a line per rule. Nothing of the game is kept.
"""
import dataclasses
import pathlib
import struct
import sys
from typing import Any

sys.path[:0] = [str(pathlib.Path(__file__).resolve().parents[k]) for k in (1, 0)]

import coop
import eh
import frames
import image
import running
from capstone import x86_const as X
from running import DATA, PAGE, STACK, End, State

FAR = 0x5C00_0000_0000  # an object that is too big to have all of it
CODE = 0x5D00_0000_0000  # addresses of functions that are not there


@dataclasses.dataclass
class Try:
    state: State
    here: dict[int, bytes]  # offset in the engine's own data -> what is there
    says: Any  # what to look at in the end
    stock: Any
    large: Any
    past: tuple[int, ...]  # the places of the rules it must come past in the form for small groups


def words(*q: int) -> bytes:
    return struct.pack(f"<{len(q)}Q", *q)


def area(at: int, size: int, *parts: tuple[int, bytes]) -> dict[int, bytes]:
    out = bytearray(size)
    for k, data in parts:
        out[k:k + len(data)] = data
    return {at: bytes(out)}


def called(rva: int) -> Any:
    return lambda end: rva in [c[0] & 0x7FF_FFFF for c in end.calls]


def argument(rva: int, k: int) -> Any:
    return lambda end: next((c[k] & 0xFF for c in end.calls if c[0] & 0x7FF_FFFF == rva), -1)


def answer(end: End) -> int:
    return end.regs["rax"] & 0xFFFF_FFFF


def refusal(flag: int, start: int) -> list[Try]:
    """Halo 3 and ODST. With this flag set, a number at the start of a list is looked at."""
    return [Try(State({"rcx": DATA}, area(DATA, 2 * PAGE, (flag, bytes([1])), (flag + 8, struct.pack("<I", kind)))), {}, answer, None, 0, (start,)) for kind in range(8)]


def reach_answer() -> list[Try]:
    return [Try(State({"rcx": DATA}, area(DATA, 2 * PAGE, (0x4900, bytes([on])), (0x4880, words(DATA)), (0x90, words(CODE)), (0x101, bytes([kind]))), [DATA + 0x100]),
                {}, answer, want if on else 0, 0, (0x397354,)) for on, kind, want in ((1, 2, 0x1F), (1, 5, 0x23), (0, 2, 0))]


def joining(start: int, place: int, state_at: int, list_at: int, clock: int, asks: int, refuses: int, tells: int) -> list[Try]:
    """Reach and Halo 4 have the same function. In states 6 to 9 it asks another whether to refuse, and tells the player."""
    out = []
    low, high = state_at & ~(PAGE - 1), (list_at + 0x40) & ~(PAGE - 1)
    for state in range(4, 10):
        size = high + PAGE - low
        big = area(FAR + low, size, (state_at - low, struct.pack("<I", state)), (list_at - low, words(0x1234)))
        regs = {"rcx": FAR, "rdx": 0, "r8": DATA, "r9": 3}
        stack = area(STACK, running.SIZE, (running.RSP + 0x28 - STACK, words(7, DATA + 0x100, DATA + 0x200)))
        # The one that lets it in says yes, and the one that may refuse gives reason 5.
        s = State(regs, area(FAR, 2 * PAGE) | big | stack | area(DATA, PAGE, (0, words(0x1234))), [0x15, 1, 5, 0, 0, 0, 0, 0])
        now = {clock: bytes([1]), clock + 4 - clock % 4: struct.pack("<I", 0x7000_0000)}
        out.append(Try(s, now, lambda end: [called(asks)(end), called(refuses)(end), called(tells)(end)], [True, state > 5, state > 5], [True, False, False], (place,)))
    return out + [dataclasses.replace(out[0], past=(start,))]


def halo4_answer() -> list[Try]:
    out = []
    for flag in (0, 1):
        out.append(Try(State({"rcx": DATA, "rdx": 3}, area(DATA, PAGE), [1] * 8), {0x31999F0: bytes([flag])}, answer, None, 0, (0x56671C,)))
    return out


def halo4_state() -> list[Try]:
    out = []
    for state in range(9):
        thing = area(DATA, PAGE, (0, words(DATA + 0x200)), (0x2B8, words(CODE)))
        s = State({}, thing, [state, 1, 1, 1, 0, 0, 0, 0])
        out.append(Try(s, {0x107BB08: words(DATA)}, called(0x3A4170), state == 5, True, (0x3F5D7,)))
    return out


def goes_on(jump: int, lf: Any, start: int, before: list[int], load: int = 0, options: bytes = b"\1", size: int = 2 * PAGE, more: dict[int, bytes] | None = None) -> list[Try]:
    """The map is there, and the question is how many players there are: `before` is what the calls up to that one answer.
    With a saved game the engine loads it, unless this is more than one player and nobody says that they go on."""
    after = sorted((i for i in lf.code_of(start).by.values() if i.address > lf.img.base + jump), key=lambda i: i.address)
    load = load or next(i.operands[0].imm for i in after if i.mnemonic == "call") - lf.img.base
    slot = next(i.address + i.size + i.operands[1].mem.disp for i in after if i.mnemonic == "mov" and i.operands[1].type == X.X86_OP_MEM) - lf.img.base
    thread, nothing = DATA + size - 0x2000, DATA + size - 0x1000
    out = []
    for several, saved in ((0, 0), (1, 0), (0, -1), (1, -1)):
        memory = area(DATA, size, (0, options), (0x40, struct.pack("<i", -1 if start != 0x151188 else 0)), (size - 0x2000 + 0x58, words(thread + 0x100)),
                      (size - 0x2000 + 0x100, words(thread + 0x200)), (size - 0x2000 + 0x200, words(*[nothing] * 0x100)))
        s = State({"rcx": DATA}, memory, [*before, several], gs=thread)
        there = {slot: struct.pack("<i", saved)} | (more or {})
        out.append(Try(s, there, called(load), saved == 0 and not several, saved == 0, (jump,)))
    return out


def data(place: int, size: int, disp: int) -> int:
    """An offset as the instruction makes it: its own, its length, and what it adds."""
    return place + size + disp


def halo1() -> list[Try]:
    """Four pads are asked for; so many of them are there. Error 4 is set when that is more than two."""
    out = []
    pads, player, list_, error, kind, flag = (data(0x67317, 7, 0x2DD4682), data(0x67010, 7, 0x2DD4979), data(0x67364, 7, 0x2DD4A8D),
                                              data(0x674A5, 7, 0x2E3BE3D), data(0x67494, 10, 0x2DD4512), data(0x66EDC, 7, 0x2A7DE1D))
    clock, colours = data(0x67094, 7, 0x2DD56D5), data(0x675C0, 7, 0x2E387A1)
    for count in range(5):
        # Every object is the same: a table of functions that are not there.
        thing = area(DATA, PAGE, (0, words(DATA + 0x400)), (0x28, words(DATA + 0x300)), *((0x400 + 8 * k, words(CODE + 8 * k)) for k in range(0x60)),
                     (0x818, words(DATA + 0xA00)), (0xA00, struct.pack("<I", 5)))
        here = {x: words(DATA) for x in (pads, player, list_, flag, clock, colours)}
        yes = [v for k in range(4) for v in ([1, 0] if k < count else [0])]
        s = State({"rcx": DATA + 0x800, "rdx": DATA + 0x900, "r8": DATA + 0x900, "r9": 4}, thing | area(STACK, running.SIZE), [0x1250, 0, 0, 0, 0, 0, 0, *yes])
        # The fifth call makes a text: *rcx is where it is. Two owners, so nobody frees it.
        inner = running.RSP - 7 * 8 - 0x1250
        s.writes = {4: [(inner + 0x50, DATA + 0xA00)]}
        base = 0x5A00_0000_0000

        def says(end: End, at: tuple[int, int] = (base + error, base + kind)) -> list[int]:
            return [word(end, at[0]) & 1, word(end, at[1])]

        out.append(Try(s, here, says, [int(count > 2), 4 * (count > 2)], [0, 0], (0x67492,) if count > 2 else ()))
    return out


def word(end: End, at: int) -> int:
    where, data = next((a, d) for a, d in end.memory.items() if a <= at < a + len(d))
    return struct.unpack_from("<I", data, at - where)[0]


def halo2_check() -> list[Try]:
    return [Try(State({"rcx": DATA}, area(DATA, PAGE, (0, struct.pack("<I", first)))), {}, lambda end: answer(end) & 0xFF, 0, 1, (0x6A6C80,)) for first in (0, 6, 9)]


def halo2_split() -> list[Try]:
    return [Try(State({}, area(DATA, PAGE), [0, players, 0, 0, 0, 0, 0]),
                {0x1E8CF94: struct.pack("<I", 1), 0x1A6E4F0: words(DATA), 0xE380EC: bytes(4)}, argument(0x2CEFF0, 2), int(players == 2), int(players != 1), (0x5153E,)) for players in range(1, 5)]


def halo2_match() -> list[Try]:
    out = []
    inner = running.RSP - 7 * 8 - 0x1EC0
    for kind, players in ((2, 2), (2, 3), (2, 4), (2, 5), (3, 2), (4, 4), (5, 4)):
        big = area(DATA, 4 * PAGE, (0x30, struct.pack("<I", 1)), (0x5000, words(*[1] * 0x60)), (0x6000, words(DATA)), (0x104C, struct.pack("<I", players)))
        s = State({"rcx": DATA, "rdx": DATA + 0x5800, "r8": DATA + 0x5900, "r9": 0}, big | area(STACK, running.SIZE, (running.RSP + 0x28 - STACK, words(DATA, DATA + 0x7000, 0, 0))),
                  # the stack probe, five questions, the kind, two more, then where the match is
                  [0x1EC0, 0, 0, DATA + 0x5000, 7, kind, DATA + 0x5000, 0, 0, 0, DATA] + [1] * 40)
        s.writes = {7: [(inner + 0x48, DATA + 0x5000), (inner + 0x28, 1)], 8: [(inner + 0x50, DATA + 0x5000), (inner + 0x58, 5)], 9: [(inner + 0x60, DATA + 0x5000)]}
        # 86ecf0 finds the match when the kind is right; 6a69a0 comes after the count is right.
        out.append(Try(s, {}, lambda end: [called(0x86ECF0)(end), called(0x6A69A0)(end)], [kind <= 2, kind <= 2 and players <= 2], [kind <= 4, kind <= 4 and players <= 4],
                       (0x8940C7, *((0x894125,) if kind <= 2 else ()))))
    return out


def tries(name: str, start: int, lf: Any, rules: list[coop.Rule]) -> list[Try]:
    if rules[0].ask == coop.GOES_ON:
        jump = rules[0].rva
        return {
            "halo3.dll": lambda: goes_on(jump, lf, start, [1] * 15),
            "halo3odst.dll": lambda: goes_on(jump, lf, start, [0], options=b"\0", more={0x2D81860 + k * 0xEB0: b"\0" for k in range(4)}),
            "haloreach.dll": lambda: goes_on(jump, lf, start, [1] * 17 + [0], load=0x16888),
            "halo4.dll": lambda: goes_on(jump, lf, start, [], load=0x49470, options=b"\5", size=8 * PAGE),
        }[name]()
    if name in ("halo3.dll", "halo3odst.dll"):
        flag = next(i.operands[0].mem.disp for i in lf.code_of(start).by.values() if i.mnemonic == "test")
        return refusal(flag, start)
    return {
        ("haloreach.dll", 0x397354): reach_answer, ("haloreach.dll", 0x3948E8): lambda: joining(0x3948E8, 0x394A2C, 0x60EF8, 0x61528, 0x4E38CE8, 0x39F8FC, 0x3973BC, 0x39FA0C),
        ("halo4.dll", 0x56671C): halo4_answer, ("halo4.dll", 0x4E2FB4): lambda: joining(0x4E2FB4, 0x4E311B, 0x861A0, 0x86858, 0x4969E58, 0x4EFDE8, 0x4E6118, 0x4EFF18),
        ("halo4.dll", 0x3F56C): halo4_state, ("halo1.dll", 0x66DF0): halo1,
        ("halo2.dll", 0x6A6C80): halo2_check, ("halo2.dll", 0x893ED0): halo2_match, ("halo2.dll", 0x51510): halo2_split,
    }[name, start]()


def with_data(img: Any, codes: list[Any], one: Try) -> State:
    """The state, and the pages of the engine's own data that the function names."""
    pages = {(k & ~(PAGE - 1)) for k in one.here}
    code_pages = {a - img.base & ~(PAGE - 1) for c in codes for a in c.by}
    for code in codes:
        for i in code.by.values():
            for op in i.operands:
                if op.type == X.X86_OP_MEM and op.mem.base == X.X86_REG_RIP and i.mnemonic not in ("lea", "nop"):
                    at = i.address + i.size + op.mem.disp - img.base
                    pages |= {at & ~(PAGE - 1), at + op.size - 1 & ~(PAGE - 1)}
                elif op.type == X.X86_OP_MEM and op.mem.index and op.mem.disp > 0x10_0000 and op.mem.disp < img.size:  # a table, by its offset
                    pages.add(op.mem.disp & ~(PAGE - 1))
    memory = dict(one.state.memory)
    memory.setdefault(STACK, bytes(running.SIZE))
    for p in sorted(pages - code_pages):
        page = bytearray(bytes(img.mem[p:p + PAGE]).ljust(PAGE, b"\0"))
        for k, v in one.here.items():
            if p <= k < p + PAGE:
                page[k - p:k - p + len(v)] = v
        memory[img.base + p] = bytes(page)
    return dataclasses.replace(one.state, memory=memory)


def main() -> None:
    rules_file, collection, scratch = map(pathlib.Path, sys.argv[1:4])
    for name in sys.argv[4:]:
        img = image.Image(collection / name.removesuffix(".dll") / name)
        lf = frames.FrameLifter(img)
        lf.eh = eh.survey(lf)
        rules = coop.rules_for(rules_file, img)
        refused = 0
        for r in rules:
            for k in range(len(r.stock)):
                # As if the file had another byte there.
                kept, img.unmoved = img.unmoved, img.unmoved[:r.rva + k] + bytes([r.stock[k] ^ 1]) + img.unmoved[r.rva + k + 1:]
                try:
                    coop.rules_for(rules_file, img)
                except coop.BadRule:
                    refused += 1
                img.unmoved = kept
        if refused != sum(len(r.stock) for r in rules):
            raise SystemExit(f"{name}: a wrong byte was taken")
        # Some functions have no unwind data; the whole conversion finds them by following calls. Here: from the ones at hand.
        for r in rules:
            try:
                start = coop.owner(lf, r.rva)
            except coop.BadRule:
                lf.known.add(start := r.rva)
            code = lf.code_of(start)
            lf.known |= {a - img.base for a in code.outside}
            lf.known |= {i.operands[0].imm - img.base for i in code.by.values() if i.mnemonic == "call" and i.operands[0].type == X.X86_OP_IMM}
        lf.twins = coop.twins(rules, lf)
        for start, twin in lf.twins.items():
            here = [r for r in rules if coop.owner(lf, r.rva) == start]
            gaps: list[Any] = []

            def note(_by: Any, _plan: Any, _heads: Any, _shape: Any, _lines: Any, missing: list[Any], gaps: list[Any] = gaps) -> None:
                gaps.extend(missing)

            running.engine.forms(lf, start, note)
            if gaps:
                raise SystemExit(f"{name}: {start:#x}: not converted: {gaps}")
            folder = scratch / f"{name}-{start:x}"
            folder.mkdir(parents=True)
            native = running.Native(folder, running.alone(lf, start), img.base, [lf.name(start)])
            codes = [lf.code_of(start), twin.code_of(start)]
            todo = tries(name, start, lf, here)
            states = [with_data(img, codes, t) for t in todo]
            reached: set[int] = set()
            changed = 0
            real: list[list[End]] = [[], []]
            for large, (code, by) in enumerate(zip(codes, (lf, twin), strict=True)):  # Unicorn first: it shows that a state is sound
                intel = running.Intel(bytes(by.img.mem), img.base, code.start, set(code.by))
                for n, state in enumerate(states):
                    end = intel.run(state)
                    if end is None:
                        raise SystemExit(f"{name}: {start:#x}, state {n}: the Intel code did not end: {intel.why}, last at {max(intel.been) - img.base:#x}")
                    real[large].append(end)
            both = [native.run(states, large=large) for large in (0, 1)]
            for large in (0, 1):
                for n, (t, end, mine) in enumerate(zip(todo, real[large], both[large], strict=True)):
                    where = f"{name}: {start:#x}, group {'large' if large else 'small'}, state {n}"
                    if end.differences(mine):
                        raise SystemExit(f"{where}: {end.differences(mine)[:4]}")
                    want = t.large if large else t.stock
                    if mine.asked != 1 or want is not None and t.says(mine) != want:
                        raise SystemExit(f"{where}: {t.says(mine)} instead of {want}; it asked {mine.asked} times; {[hex(c[0]) for c in mine.calls]}")
                    been = {a - img.base for a in end.been}
                    if not large:
                        if not set(t.past) <= been:
                            raise SystemExit(f"{where}: did not come past {[hex(x) for x in t.past]}")
                        reached |= been
            for t, small, big in zip(todo, *both, strict=True):
                changed += t.says(small) != t.says(big)
            if not changed or any(not any(r.rva - 3 <= x <= r.rva for x in reached) for r in here):
                raise SystemExit(f"{name}: {start:#x}: a rule was not shown to do anything")
            print(f"{name} {start:#x}: rules at {', '.join(hex(r.rva) for r in here)}: {len(todo)} states, both forms equal Unicorn, {changed} end differently for {'several who go on' if here[0].ask == coop.GOES_ON else 'a large group'}", flush=True)
        print(f"{name}: {len(rules)} rules, {refused} of {refused} wrong bytes refused", flush=True)


if __name__ == "__main__":
    main()
