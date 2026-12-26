"""The places where the referee may listen in an engine (docs/plan.md, 3; crates/hn-abi/src/hooks.rs).

One TOML file per engine, normally in referee/hooks/:

    image = "engine.dll"       # file name in lower case
    sha256 = "..."             # of the whole file

    [[hook]]                   # entry N, counted from 0, goes through hn_hook_N
    what = "in plain words"
    kind = "replace_call"      # or replace_function, replace_import, call_function, call_import
    rva = 0x1234               # the call instruction, the start of the function, or the import slot
    bytes = "e8 00 00 00 00"   # what the file holds there: all of the call, 8 bytes or more of a function, the 8 of a slot
    target = 0x5678            # replace_call only: the function that is called there
    name = "_time64"           # replace_import and call_import only

Every word is checked against the DLL. Anything that does not fit ends the build.
"""
import dataclasses
import hashlib
import pathlib
import tomllib
from typing import Any

KINDS = {"replace_call": {"target"}, "replace_function": set(), "replace_import": {"name"}, "call_function": set(), "call_import": {"name"}}
MOST = 9  # hn-abi declares hn_hook_0 to hn_hook_8
ORIGINAL = 1 << 40  # added to the number of a hooked function: f_<this> is the function itself, f_<plain> goes through the hook


class BadHook(SystemExit):
    def __init__(self, why: str) -> None:
        super().__init__(f"hooks: {why}")


@dataclasses.dataclass
class Hooks:
    calls: dict[int, int] = dataclasses.field(default_factory=dict)  # offset of the call -> N
    functions: dict[int, int] = dataclasses.field(default_factory=dict)  # offset of the function -> N
    imports: dict[int | None, int] = dataclasses.field(default_factory=dict)  # address of the slot -> N
    rules: dict[int, str] = dataclasses.field(default_factory=dict)  # N, from MOST on -> name of our function, see rule()

    def count(self) -> int:
        return len(self.calls) + len(self.functions) + len(self.imports)


def rule(text: str, img: Any, starts: set[int], out: Hooks) -> None:
    """One function of the engine that one of ours stands in for, in every build: NAME=RVA:BYTES. The crate that has the
    function also has those numbers. NAME(ctx, original) is called as a hook is."""
    try:
        name, place = text.split("=")
        rva, want = int(place.split(":")[0], 16), bytes.fromhex(place.split(":")[1])
    except (ValueError, IndexError):
        raise BadHook(f"{text} is not NAME=RVA:BYTES") from None
    have = bytes(img.file_bytes(rva, len(want)))
    if not name.isidentifier() or len(want) < 4 or have != want or rva not in starts or rva in out.functions:
        raise BadHook(f"{text}: no function starts there with these bytes, or it is taken; the file has {have.hex()}")
    n = MOST + len(out.rules)
    out.rules[n], out.functions[rva] = name, n


def wanted(file: pathlib.Path) -> str:
    """The image a list is for."""
    return str(tomllib.loads(file.read_text()).get("image"))


def read(file: pathlib.Path, img: Any, starts: set[int]) -> Hooks:
    """starts: offsets of all functions of the image."""
    data = tomllib.loads(file.read_text())
    if data.keys() != {"image", "sha256", "hook"}:
        raise BadHook(f"{file} needs image, sha256 and hook, and has {sorted(data)}")
    whole = pathlib.Path(img.path).read_bytes()
    if data["image"] != pathlib.Path(img.path).name.lower() or data["sha256"] != hashlib.sha256(whole).hexdigest():
        raise BadHook(f"{file} was written for another file than {img.path}")
    if len(data["hook"]) > MOST:
        raise BadHook(f"{len(data['hook'])} places, but hn-abi has {MOST}")
    out = Hooks()
    for n, h in enumerate(data["hook"]):
        where = f"entry {n} ({h.get('what', 'without a name')})"
        kind = h.get("kind")
        if kind not in KINDS or h.keys() != {"what", "kind", "rva", "bytes"} | KINDS[kind]:
            raise BadHook(f"{where}: unknown kind, or a word missing or too many")
        rva, want = h["rva"], bytes.fromhex(h["bytes"])
        have = bytes(img.file_bytes(rva, len(want)))
        if have != want:
            raise BadHook(f"{where}: at {rva:#x} the file has {have.hex(' ')}, not {want.hex(' ')}")
        if kind == "replace_call":
            if len(want) != 5 or want[0] != 0xE8 or rva + 5 + int.from_bytes(want[1:], "little", signed=True) != h["target"]:
                raise BadHook(f"{where}: this is not a call to {h['target']:#x}")
            into = out.calls
        elif kind.endswith("function"):
            if rva not in starts or len(want) < 8:
                raise BadHook(f"{where}: no function starts at {rva:#x}, or fewer than 8 bytes to know it by")
            into = out.functions
        else:
            if img.imports.get(img.base + rva, ("", ""))[1] != h["name"] or len(want) != 8:
                raise BadHook(f"{where}: {rva:#x} is not the import slot of {h['name']}")
            into, rva = out.imports, img.base + rva
        if rva in into:
            raise BadHook(f"{where}: the same place twice")
        into[rva] = n
    return out
