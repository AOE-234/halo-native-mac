"""Removes register saves around calls that nothing reads, by following every path through a set of functions.

Direct calls (registers.py) save changed vector and scratch registers into the register block before a
call and at every return. Most are never read. This is ordinary liveness, across calls: a save stays if
any path, in this function, its callees or its callers, can read that slot before it is written again.
Anything not understood counts as a read, so a mistake costs speed, not correctness.
Functions entered from outside (their address is known elsewhere) return only rax and xmm0, by Windows' rules.
"""
import re

SCRATCH = "rcx|rdx|r8|r9|r10|r11"
SLOT = rf"c->(?:xmm\[\d+\]|(?:{SCRATCH})\b)"
NAME = re.compile(rf"{SLOT}|\b_[vx]_\d+\b|\b_g_(?:{SCRATCH})\b|\bp_v\d\b")
SAVE = re.compile(rf"^[{{\s]*({SLOT})=(?!=)")
WHOLE = re.compile(rf"^[{{\s]*(?:uint32x4_t |y0_xmm |uint64_t )?({SLOT}|_[vx]_\d+|_g_(?:{SCRATCH}))=(?!=)(.*)$", re.DOTALL)
EVERY_SLOT = frozenset([f"c->xmm[{n}]" for n in range(16)] + [f"c->{g}" for g in SCRATCH.split("|")])
GOTO = re.compile(r"\bgoto (\w+)")
LABEL = re.compile(r"^\s*(\w+):")
CALLEE = re.compile(r"\bg_([0-9a-f]+)\(c,")
UNKNOWN = re.compile(r"(?<![\w>.])c(?=[,)])")  # the whole block handed to something else


class Function:
    def __init__(self, body: str) -> None:
        self.lines = body.split("\n")
        self.start = next(i for i, x in enumerate(self.lines) if "NONE uint64_t g_" in x) + 1
        self.end = next(i for i, x in enumerate(self.lines) if i >= self.start and x.startswith("static void f_"))  # the outside entry follows
        self.at_label: dict[str, frozenset[str]] = {}
        self.at_entry: frozenset[str] = frozenset()
        self.at_exit: frozenset[str] = frozenset({"c->xmm[0]"})
        self.unsure, depth = [False] * self.end, 0
        for i in range(self.start, self.end):
            before = depth
            depth += self.lines[i].count("{") - self.lines[i].count("}")
            last = i == self.end - 1
            self.unsure[i] = not last and (before > 0 or depth > 0 or bool(re.search(r"\b(if|switch|case|default|for|while|do)\b|\?.*c->", self.lines[i])))

    def walk(self, all_functions: "dict[str, Function]", remove: bool) -> bool:
        """One backward pass. Returns whether anything grew."""
        live: frozenset[str] = frozenset()
        grew = False
        for i in range(self.end - 1, self.start - 1, -1):
            line, unsure = self.lines[i], self.unsure[i]
            pieces = line.split(";")
            for k in range(len(pieces) - 1, -1, -1):
                piece = pieces[k]
                saved = SAVE.match(piece)
                if remove and saved and saved[1] not in live:
                    pieces[k] = piece[:piece.index("c->")] + "(void)0"
                    continue
                whole = WHOLE.match(piece)
                callee = CALLEE.search(piece)
                jump = GOTO.search(piece)
                if re.search(r"\breturn\b", piece):
                    live = live | self.at_exit if unsure else self.at_exit
                if jump:
                    there = self.at_label.get(jump[1], frozenset())
                    live = live | there if unsure else there
                if callee:
                    other = all_functions[callee[1]]
                    if not live & EVERY_SLOT <= other.at_exit:
                        grew = True
                        other.at_exit |= live & EVERY_SLOT
                    live |= other.at_entry
                elif UNKNOWN.search(piece.replace("CHECK_RETURN(c,", "(").replace("Y0_RETCHECK(c,", "(")):
                    live |= EVERY_SLOT
                if whole and not callee:
                    if whole[1] in live:
                        if not unsure:
                            live -= {whole[1]}
                        live |= set(NAME.findall(whole[2]))
                    elif "(" in whole[2] and not re.fullmatch(r"(?:y0_vd|y0_xd)\([^()]*\)", whole[2]):
                        live |= set(NAME.findall(whole[2]))  # may do more than compute a value
                else:
                    live |= set(NAME.findall(piece))
            if remove:
                self.lines[i] = ";".join(pieces)
            label = LABEL.match(line)
            if label and not live <= self.at_label.get(label[1], frozenset()):
                self.at_label[label[1]] = self.at_label.get(label[1], frozenset()) | live
                grew = True
        if not live & EVERY_SLOT <= self.at_entry:
            self.at_entry |= live & EVERY_SLOT
            grew = True
        return grew


def clean(bodies: dict[str, str]) -> tuple[dict[str, str], dict[str, int]]:
    """bodies: name in hex -> the text registers.direct_calls made. Every callee must be included."""
    functions = {name: Function(body) for name, body in bodies.items()}
    for _ in range(500):
        grew = [f.walk(functions, False) for f in functions.values()]  # every one, so no early stop
        if not any(grew):
            break
    else:
        raise SystemExit("dead_saves: did not settle")
    for f in functions.values():
        f.walk(functions, True)
    out = {name: "\n".join(f.lines) for name, f in functions.items()}

    def count(texts: dict[str, str]) -> int:
        return sum(len(re.findall(rf"{SLOT}=(?!=)", t)) for t in texts.values())
    return out, {"saves": count(bodies), "saves_left": count(out)}
