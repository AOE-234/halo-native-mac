"""Which registers a function really hands to the next one, over a whole engine.

registers.py passes the general registers and xmm0 to xmm3 as arguments. Everything else goes through the register block, and
most of what could be stored there nobody reads. This is ordinary liveness across calls, on the C that body() wrote: a store
stays when any path, here, in a called function or in a caller, can read that place before it is written again.
Anything not understood counts as a read, so a mistake costs speed, not correctness.

Sets are bits: 0 to 5 rcx rdx r8 r9 r10 r11, 6 to 21 xmm0 to xmm15. xmm6 to xmm15 are kept across calls, so inside a function
the C variable and the place in the register block (bits 22 to 31) are two things.

Whoever calls from outside (the app, or code that only has an address) finds xmm6 to xmm15 in the block as they were, so a
function that can be reached that way puts them back there. By Windows' rules a function called through a pointer reads rcx, rdx, r8, r9 and xmm0 to xmm3, and hands back rax and xmm0.

A call keeps what the called function never changes: then nothing goes through the block (changes). Reads are of three kinds.
An instruction that names a register reads it (bits 0 to 11). A function called through a pointer only MIGHT read an argument
(the same bits, moved up by MIGHT), and a caller only might read xmm0 as a result (GIVEN). For those two Windows' rules decide:
after a call that changes an argument register, what was in it before is gone, so nobody can mean to hand it on. Only xmm0 can
then be what the call gave back.

What a function reads itself (entry) is kept apart from what only passes through it untouched on some way (through). The second
matters to a caller only when that caller reads the register afterwards. Without that, one caller that keeps a value over the
stack check at the end of nearly every function would make it wanted everywhere. So every place in a function has three sets
in one number: what is read later by anybody, what of it is read before the function ends (moved up by USED), and which
registers can reach its end as they are (moved up by THROUGH).
"""
import dataclasses
import re

SCRATCH = ("rcx", "rdx", "r8", "r9", "r10", "r11")
LOW = 0xFFF  # rcx to r11 and xmm0 to xmm5: a called function may change them
HIGH = 0x3FF << 12
BLOCK = HIGH << 10
BY_BLOCK = HIGH | 0b11 << 10  # no argument of a converted function has these: xmm4 and up
ARGUMENTS = 0b1111 | 0b1111 << 6
XMM0 = 1 << 6
MIGHT = 32
GIVEN = 1 << 44
RESULT = GIVEN
ALL = LOW | LOW << MIGHT | GIVEN
USED = 64
THROUGH = 128
WINDOWS = "y0_dispatch"  # calls what is not known, by Windows' rules
NAME = re.compile(r"c->(?:(rcx|rdx|r8|r9|r10|r11)\b|xmm\[(\d+)\])")
CHANGED = re.compile(NAME.pattern + r"(?:\.\w+\[[^\]]*\])?\s*(?:=(?!=)|(?:[-+*/%&|^]|<<|>>)=|\+\+|--)")
WHOLE = re.compile(r"c->(?:(rcx|rdx|r8|r9|r10|r11)|xmm\[(\d+)\])=(?!=)")
CLEARED = re.compile(r"c->xmm\[(\d+)\]\.q\[0\]=0;c->xmm\[\1\]\.q\[1\]=0;")
CALL = re.compile(r"\b(f_[0-9a-f]+|y0_hook_\d+|y0_imp_[0-9a-f]+|y0_dispatch|y0_trap|y0_fault|y0_cpuid|y0_fastfail|y0_xsave)\(c[,)][^;]*;(return;)?")
STOP = re.compile(r"\b(?:y0_trap|y0_fault|y0_fastfail)\(c,[^;]*;(?:return;)?")
GOTO = re.compile(r"\bgoto (L_\w+);")
STOPS = ("y0_trap", "y0_fault", "y0_fastfail")  # what they show of the scratch registers is not promised
PLAIN, CALLS, LEAVES, RETURNS = range(4)


def bit(scratch: str | None, vector: str | None) -> int:
    return 1 << (SCRATCH.index(scratch) if scratch else 6 + int(vector or 0))


@dataclasses.dataclass
class Shape:
    """What liveness needs to know of one function."""
    direct: bool  # registers are arguments and variables, not all in the block
    changed: int  # vector registers it changes
    nodes: list[tuple[int, int, int, str, tuple[int, ...]]]  # (reads, replaces, kind, called function, where it may go on)
    into: list[int] = dataclasses.field(default_factory=list)
    own: int = 0  # scratch registers that its own instructions change
    plain: bool = True  # no exception can end a call in the middle of it


def seen(live: int) -> int:
    """The registers alone, whatever kind of read it is."""
    return live & (LOW | HIGH) | live >> MIGHT & LOW | (XMM0 if live & GIVEN else 0)


def names(text: str) -> int:
    out = 0
    for m in NAME.finditer(text):
        out |= bit(m[1], m[2])
    return out


def shape(lines: list[str], direct: bool, changed: int, plain: bool = True) -> Shape:
    raw: list[tuple[int, int, int, str, list[str], bool]] = []
    labels: dict[str, int] = {}
    depth = 0
    for line in lines[1:-1]:
        if line.startswith("L_") and line.endswith(":;"):
            labels[line[:-2]] = len(raw)
            continue
        if not line:
            continue
        before = depth
        depth += line.count("{") - line.count("}")
        sure = before == 0 and depth == 0
        line = STOP.sub("@STOP;", line)
        calls = CALL.findall(line)
        if len(calls) > 1:
            raise AssertionError(f"two calls in one line: {line}")
        call = CALL.search(line)
        gotos = GOTO.findall(line)
        maybe = not sure or "if(" in line or "switch(" in line or "while(" in line
        reads, replaces = names(line), 0
        m = None if maybe or call else CLEARED.match(line) or WHOLE.match(line)
        if m:
            one = bit(*((None, m[1]) if m.re is CLEARED else (m[1], m[2])))
            rest = line[m.end():]
            if m.re is CLEARED:
                reads, replaces = names(rest) & ~one, one
            elif rest.count(";") == 1:
                reads, replaces = names(rest), one
        kind, target = PLAIN, ""
        if call:
            target = call[1]
            kind = LEAVES if call[2] else CALLS
        elif "return;" in line:
            kind = RETURNS
        ends = not maybe and (kind in (LEAVES, RETURNS) or line.startswith(("goto ", "@STOP;")))
        raw.append((reads, replaces, kind, target, gotos, not ends))
    raw.append((0, 0, RETURNS, "", [], False))
    # Join runs of plain lines.
    heads = {0, *labels.values()}
    nodes: list[tuple[int, int, int, str, list[str], bool]] = []
    place: dict[int, int] = {}
    for k, node in enumerate(raw):
        last = nodes[-1] if nodes else None
        if last and k not in heads and node[2] == last[2] == PLAIN and not last[4] and last[5]:
            nodes[-1] = (last[0] | node[0] & ~last[1], last[1] | node[1], PLAIN, "", node[4], node[5])
        else:
            place[k] = len(nodes)
            nodes.append(node)
    out = [(r, w, kind, target, (*dict.fromkeys([*(place[labels[g]] for g in gotos if g in labels), *([n + 1] if onward else [])]),))
           for n, (r, w, kind, target, gotos, onward) in enumerate(nodes)]
    own = 0
    for m in CHANGED.finditer("\n".join(lines[1:-1])):
        own |= bit(m[1], m[2]) & LOW
    return Shape(direct, changed, out, [0] * len(out), own, plain)


class Engine:
    def __init__(self, shapes: dict[str, Shape], inner: set[str]) -> None:
        """inner: functions that are only ever called directly, by the ones here."""
        self.shapes = shapes
        self.entry = dict.fromkeys(shapes, 0)  # what a function may read of its caller's registers
        self.through = dict.fromkeys(shapes, 0)  # scratch registers that can come out as they went in
        self.leave = {n: RESULT | (0 if n in inner else HIGH) for n in shapes}  # what its callers may read afterwards
        self.may = {n: s.own if s.direct and s.plain else LOW for n, s in shapes.items()}  # scratch registers it may change
        self.does = {n: s.own if s.direct and s.plain else 0 for n, s in shapes.items()}  # and surely does on some path
        self.direct_slot: tuple[int, int, str] | None = None  # (slot, img_base, img_c_name) for S-1 inline g_ dispatch
        self.changes()

    def around(self, target: str) -> tuple[int, int]:
        """Scratch registers that a call may change, and those that it does change on some path."""
        if target in self.may:
            return self.may[target], self.does[target]
        return LOW, LOW if target == WINDOWS or target.startswith("y0_imp_") else 0

    def changes(self) -> None:
        callers: dict[str, set[str]] = {}
        for name, s in self.shapes.items():
            for node in s.nodes:
                if node[3] and s.direct and s.plain:
                    callers.setdefault(node[3], set()).add(name)
        work = sorted(callers)
        while work:
            target = work.pop()
            may, does = self.around(target)
            for name in sorted(callers.get(target, ())):
                if may & ~self.may[name] or does & ~self.does[name]:
                    self.may[name] |= may
                    self.does[name] |= does
                    work.append(name)

    def passes(self, target: str) -> int:
        """Scratch registers that may still be the caller's after a call."""
        if target in self.through:
            return self.through[target]
        return LOW if target.startswith("y0_hook") else 0

    def over(self, target: str, live: int) -> int:
        """live: what is read after a call. Gives what of it was there before the call already."""
        may, does = self.around(target)
        same = self.passes(target)
        reads, might = live & LOW, live >> MIGHT & LOW
        out = reads & (~may | same) | (might & (~may | same & ~does)) << MIGHT
        given = live & GIVEN or might & may & does & XMM0
        return out | (GIVEN if given and (~may | same) & XMM0 else 0)

    def asks(self, target: str, live: int) -> int:
        """live: what is read after a call. Gives what of it the called function has to leave in the block. The rest the
        caller still has itself."""
        may, does = self.around(target)
        reads, might = live & LOW, live >> MIGHT & LOW
        given = live & GIVEN and may & XMM0 or might & may & does & XMM0
        return reads & may | (might & may & ~does) << MIGHT | (GIVEN if given else 0)

    def stores(self, target: str, live: int) -> int:
        """The registers that a caller puts into the block before a call. live: what it takes from there afterwards."""
        return seen(self.wants(target)) & (live | BY_BLOCK) | self.passes(target) & live

    def wants(self, target: str) -> int:
        """What may be read by what is called here."""
        if target in self.entry:
            return self.entry[target]
        if target == WINDOWS or target.startswith("y0_imp_"):
            return ARGUMENTS << MIGHT
        return LOW | HIGH if target.startswith(("y0_hook", "y0_xsave")) else ARGUMENTS

    def before(self, s: Shape, wanted: int) -> int:
        """What has to be right here so that all of that is in its place for somebody else."""
        high = wanted & HIGH
        kept = high & s.changed if s.direct else 0
        return wanted & ALL | kept | (high & ~kept) << 10

    def walk(self, name: str, grown: set[str] | None) -> None:
        """One function until nothing changes. Adds to grown whose sets grew: called functions and the function itself."""
        s = self.shapes[name]
        into, nodes = s.into, s.nodes
        leave = self.leave[name]
        changed = True
        while changed:
            changed = False
            for k in range(len(nodes) - 1, -1, -1):
                reads, replaces, kind, target, ways = nodes[k]
                if not s.direct:
                    reads, replaces = reads & LOW | (reads & HIGH) << 10, replaces & LOW | (replaces & HIGH) << 10
                live = 0
                for t in ways:
                    live |= into[t]
                used, through = live >> USED & ALL, live >> THROUGH & LOW
                live &= ALL | HIGH | BLOCK
                if kind == CALLS:
                    if grown is not None and target in self.leave:
                        wide = self.asks(target, live) | (live & BLOCK) >> 10 | (0 if self.shapes[target].direct else live & HIGH)
                        if wide & ~self.leave[target]:
                            self.leave[target] |= wide
                            grown.add(target)
                    wanted = self.wants(target)
                    live = live & HIGH | self.over(target, live) | self.before(s, wanted)
                    used = self.over(target, used) | wanted & ALL
                    through &= self.passes(target)
                elif kind == LEAVES:
                    if grown is not None and target in self.leave and leave & ~self.leave[target]:
                        self.leave[target] |= leave
                        grown.add(target)
                    wanted = self.wants(target)
                    live |= self.over(target, leave) | self.before(s, wanted)
                    used |= wanted & ALL
                    through |= self.passes(target)
                elif kind == RETURNS:
                    live |= self.before(s, leave)
                    through |= LOW
                gone = replaces & LOW
                kinds = gone | gone << MIGHT | (GIVEN if gone & XMM0 else 0)
                live = live & ~replaces & ~kinds | reads
                used = used & ~kinds | reads & LOW
                now = live | used << USED | (through & ~gone) << THROUGH
                if now != into[k]:
                    into[k], changed = now, True
        if grown is not None:
            first = into[0]
            entry = first >> USED & ALL | first & HIGH | (first & BLOCK) >> 10
            if entry & ~self.entry[name] or first >> THROUGH & ~self.through[name]:
                self.entry[name] |= entry
                self.through[name] |= first >> THROUGH
                grown.add("<" + name)

    def settle(self) -> int:
        callers: dict[str, set[str]] = {}
        for name, s in self.shapes.items():
            for node in s.nodes:
                if node[3] in self.shapes:
                    callers.setdefault(node[3], set()).add(name)
        work = dict.fromkeys(sorted(self.shapes))
        steps = 0
        while work:
            name = next(reversed(work))
            del work[name]
            steps += 1
            grown: set[str] = set()
            self.walk(name, grown)
            for g in sorted(grown):
                work.update(dict.fromkeys(sorted(callers.get(g[1:], ())) if g[0] == "<" else [g]))
        return steps

    def after_calls(self, name: str) -> list[int]:
        """For each call and jump out, in the order of the text: what is read afterwards and comes back through the block."""
        s = self.shapes[name]
        out = []
        for _, _, kind, target, ways in s.nodes:
            if target:
                live = 0
                for t in ways if kind == CALLS else ():
                    live |= s.into[t]
                out.append(seen(self.asks(target, live)) | live & HIGH if kind == CALLS else seen(self.leave[name]))
        return out
