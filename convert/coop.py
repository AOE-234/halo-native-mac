"""Three or four players in a campaign, and going on together: engine.py --coop crates/hn-coop/rules.txt (its first lines explain the format).

Halo Couch writes a few bytes into the engine's code before such a match. A converted engine cannot be changed while it runs,
so a function that holds one of those places is converted twice here, from the file as it is and from the file with the bytes
changed, and gets a new beginning:

    f_X:  if (hn_coop_large_group()) go to the changed one; else go to the function itself

A rule behind `goes-on` asks hn_coop_goes_on() instead: this match of several players begins at a saved game.

The function itself is the C it always was, so one or two players play what they played before. The question is asked once per
call, so nothing changes halfway through a function. hn-coop has the answer.

Everything is checked: the file's checksum, the bytes, that the changed bytes are really run, that the changed function goes
nowhere the converter does not know, and that callers may count on the same of both. Anything else ends the build.
"""
import copy
import dataclasses
import pathlib
import re
from typing import Any

import facts

ASK = "hn_coop_large_group"
GOES_ON = "hn_coop_goes_on"
QUESTIONS = (ASK, GOES_ON)
# Added to the number of a function, as hooks.ORIGINAL is: the function itself, and the changed one.
STOCK, LARGE = 2 << 40, 3 << 40


class BadRule(SystemExit):
    def __init__(self, why: str) -> None:
        super().__init__(f"coop: {why}")


@dataclasses.dataclass(frozen=True)
class Rule:
    rva: int
    stock: bytes
    large: bytes
    what: str
    ask: str = ASK


def elsewhere(folder: pathlib.Path) -> dict[str, str]:
    """What a game's own crate says of its rules."""
    group, files = (folder / "group.rs").read_text(), (folder / "files.rs").read_text()
    places = re.findall(r"^pub const (\w*PLACE): u32 = 0x([0-9a-f_]+);", group, re.MULTILINE)
    firsts = re.findall(r"^pub const (\w*STARTS_WITH): \[u8; \d+\] = \[([^\]]*)\];", group, re.MULTILINE)
    sha = re.search(r'pub const ENGINE: .*?sha256: "([0-9a-f]{64})"', files, re.DOTALL)
    if not (places and len(places) == len(firsts) and sha):
        raise BadRule(f"{folder} does not say where its rule is")
    return {"sha256": sha[1]} | {f"@{n}": at.replace("_", "") for n, at in places} | {f"@{n}": "".join(re.findall(r"0x([0-9a-f]{2})", b)) for n, b in firsts}


def read(file: pathlib.Path) -> dict[str, tuple[str, list[Rule]]]:
    """DLL -> its checksum and its rules."""
    out: dict[str, tuple[str, list[Rule]]] = {}
    rules: list[Rule] | None = None
    given: dict[str, str] = {}
    for n, line in enumerate(file.read_text().splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        try:
            if line.startswith("["):
                name, sha = line.strip("[]").split()
                given = elsewhere(file.parent / sha[1:]) if sha.startswith("@") else {"sha256": sha}
                if name in out or not re.fullmatch(r"[0-9a-f]{64}", given["sha256"]):
                    raise ValueError
                rules = []
                out[name] = given["sha256"], rules
                continue
            ask, words = (GOES_ON, line.removeprefix("goes-on ")) if line.startswith("goes-on ") else (ASK, line)
            rva, stock, large, what = words.split(None, 3)
            rule = Rule(int(given.get(rva, rva), 16), bytes.fromhex(given.get(stock, stock)), bytes.fromhex(large), what.strip(), ask)
            if rules is None or len(rule.stock) != len(rule.large) or rule.stock == rule.large:
                raise ValueError
        except ValueError:
            raise BadRule(f"{file}, line {n} makes no sense: {line}") from None
        rules.append(rule)
    return out


def owner(lf: Any, rva: int) -> int:
    """The function that holds this place. One without unwind data only counts at its first byte."""
    for f in lf.by_start.values():
        if any(b <= rva < e for b, e in ((f["start"], f["end"]), *f["chunks"])):
            return f["start"]
    if rva in lf.known:
        return rva
    raise BadRule(f"{lf.img.name}: no function is known at {rva:#x}")


def changed(lf: Any, rules: list[Rule]) -> Any:
    """A second converter, for the same file with these bytes changed. Data and all other code are the same."""
    img = copy.copy(lf.img)
    img.mem = bytearray(img.mem)
    for r in rules:
        img.mem[r.rva:r.rva + len(r.large)] = r.large
    twin = type(lf)(img)
    twin.known, twin.eh, twin.hooks = lf.known, lf.eh, lf.hooks
    return twin


def rules_for(file: pathlib.Path, img: Any) -> list[Rule]:
    """The rules for this DLL, each compared with what the file has. None for a DLL the file does not name."""
    sha, rules = read(file).get(img.name, ("", []))
    if rules and sha != img.sha256:
        raise BadRule(f"{img.name} has another checksum than the rules are for")
    for r in rules:
        have = bytes(img.file_bytes(r.rva, len(r.stock)))
        if have != r.stock:
            raise BadRule(f"{img.name}: at {r.rva:#x} the file has {have.hex(' ')}, not {r.stock.hex(' ')}")
    return rules


def twins(rules: list[Rule], lf: Any) -> dict[int, Any]:
    """For each function that the rules change, the converter for its second form."""
    img, out = lf.img, {}
    found: dict[int, list[Rule]] = {}
    for r in rules:
        found.setdefault(owner(lf, r.rva), []).append(r)
    for start, here in sorted(found.items()):
        if start in lf.hooks.functions:
            raise BadRule(f"{img.name}: {start:#x} also has a hook or a --rule; it can only have one")
        if len({r.ask for r in here}) != 1:
            raise BadRule(f"{img.name}: {start:#x} has rules for two questions; it can only ask one")
        # One converter for each rule alone shows that every one of them does something; the last one has them all.
        stock = lf.code_of(start)
        for r in here:
            one = changed(lf, [r]).code_of(start)
            touched = [i for i in one.by.values() if i.address < img.base + r.rva + len(r.large) and i.address + i.size > img.base + r.rva]
            if not touched or all(i.address in stock.by and i.bytes == stock.by[i.address].bytes for i in touched):
                raise BadRule(f"{img.name}: {start:#x} never runs what the rule at {r.rva:#x} changes")
        twin = changed(lf, here)
        twin.ask = here[0].ask
        code = twin.code_of(start)
        calls = {i.operands[0].imm for i in code.by.values() if i.mnemonic == "call" and i.op_str.startswith("0x")}
        lost = sorted(t - img.base for t in (code.outside | calls) if t - img.base not in lf.known)
        if lost or code.untraced or code.undecoded:
            raise BadRule(f"{img.name}: {start:#x} changed cannot be followed: {[hex(x) for x in lost]} {code.untraced} {code.undecoded}")
        out[start] = twin
    return out


def agree(lf: Any) -> None:
    """After facts.finish(): whoever calls one of these functions knows the facts of the stock one. Those must hold for both."""
    tightened = False
    for start, twin in lf.twins.items():
        stock = lf.facts[start]
        here = facts.finish({**lf.facts, start: facts.look(twin.code_of(start), twin, escapes=False)}, hooked=lf.hooks.functions)[start]
        area = stock.area is None or here.area is not None and here.area <= stock.area
        if stock.custom or here.custom or not here.inherits <= stock.inherits or here.publishes > stock.publishes or not area:
            raise BadRule(f"{lf.img.name}: {start:#x} changed does not keep to what its callers know: {stock} {here}")
        if stock.keeps_return and not here.keeps_return:
            lf.facts[start] = dataclasses.replace(stock, keeps_return=False)
            tightened = True
    if tightened:
        facts.finish(lf.facts, hooked=lf.hooks.functions)
    for twin in lf.twins.values():
        twin.facts, twin.unknown_area = lf.facts, lf.unknown_area


def beginning(plain: str, stock: str, large: str, ask: str = ASK) -> list[str]:
    """The new beginning, as lines of C that liveness.py and registers.py read like any others."""
    return [f"void f_{plain}(y0_ctx* c){{", f"if({ask}()){{f_{large}(c);return;}}", f"f_{stock}(c);return;", "}"]
