# /// script
# dependencies = ["pefile", "capstone", "numpy"]
# ///
"""Find every way the seven engines can reach D3DCompile (read-only).

Usage: uv run tools/step0-shaders/d3dcompile_audit.py "GAME LIBRARY" [OUT_DIR]

Two routes are followed for each engine:
1. the import slot: each instruction that touches it, the function it is in,
   that function's callers, and the fixed shader text a caller passes, if any;
2. a lookup by name: each use of a compiler function's name, the
   GetProcAddress call it leads to, and the callers of the function around it.
With OUT_DIR the fixed texts are saved.
"""

import bisect
import hashlib
import os
import re
import struct
import sys

import capstone
import numpy
import pefile

ENGINES = ["halo3", "halo3odst", "haloreach", "halo4", "groundhog", "halo2", "halo1"]
# any function of the compiler DLL, and the DLL itself
NAMES = re.compile(
    rb"(?<![\w.])(D3D(?:Compile|Reflect|Preprocess|Get)\w*|d3dcompiler_\d+\.dll)\0",
    re.IGNORECASE,
)


class Engine:
    def __init__(self, path: str) -> None:
        pe = pefile.PE(path, fast_load=True)
        pe.parse_data_directories([1, 13])
        self.img = bytes(pe.get_memory_mapped_image())
        self.base = int(pe.OPTIONAL_HEADER.ImageBase or 0)
        d = pe.OPTIONAL_HEADER.DATA_DIRECTORY[3]
        first = int(d.VirtualAddress or 0)
        rows = range(first, first + int(d.Size or 0), 12)
        funcs = sorted(struct.unpack_from("<III", self.img, r) for r in rows)
        self.funcs = [f for f in funcs if f[0]]
        self.starts = [f[0] for f in self.funcs]
        self.md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
        # every place in the code where 4 bytes could be a distance to somewhere
        self.sites = []
        for s in pe.sections:
            if not getattr(s, "Characteristics", 0) & 0x20000000:
                continue
            va, size = int(s.VirtualAddress or 0), int(s.Misc_VirtualSize or 0)
            for shift in range(4):
                count = (size - shift) // 4
                rel = numpy.frombuffer(self.img, "<i4", count, va + shift)
                at = numpy.arange(count, dtype=numpy.int64) * 4 + va + shift
                self.sites.append((at, at + 4 + rel))
        self.slots = {}
        self.lookup = set()
        for kind in ("DIRECTORY_ENTRY_IMPORT", "DIRECTORY_ENTRY_DELAY_IMPORT"):
            for dll in getattr(pe, kind, []):
                for i in dll.imports:
                    name = (i.name or b"").decode()
                    if name.startswith("D3DCompile"):
                        self.slots[i.address - self.base] = name
                    if name == "GetProcAddress":
                        self.lookup.add(i.address - self.base)

    def owner(self, rva: int) -> int | None:
        i = bisect.bisect_right(self.starts, rva) - 1
        return i if i >= 0 and rva < self.funcs[i][1] else None

    def whole(self, i: int) -> int:
        """Start of the function that piece i belongs to: compilers split functions."""
        for _ in range(16):
            _, _, info = self.funcs[i]
            if not self.img[info] >> 3 & 4:  # not chained to a parent piece
                break
            codes = self.img[info + 2]
            parent = struct.unpack_from(
                "<I", self.img, info + 4 + 2 * (codes + codes % 2)
            )[0]
            up = self.owner(parent)
            if up is None or up == i:
                break
            i = up
        return self.funcs[i][0]

    def uses(self, target: int) -> list[tuple[int, str, int | None]]:
        """Decoded instructions whose code address or RIP-relative operand is target."""
        hits = []
        places = [at[to == target] for at, to in self.sites]
        for p in sorted(int(x) for x in numpy.concatenate(places)):
            own = self.owner(p)
            if own is None:  # an import stub, which has no .pdata entry
                hits.append((p, "stub", None))
                continue
            a, b, _ = self.funcs[own]
            for ad, sz, mn, op in self.md.disasm_lite(self.img[a:b], a):
                if ad < p < ad + sz and ad + sz == p + 4:
                    hits.append((ad, f"{mn} {op}", own))
        return hits

    def pointers(self, target: int) -> list[int]:
        raw = struct.pack("<Q", self.base + target)
        return [m.start() for m in re.finditer(re.escape(raw), self.img)]

    def next_call(self, at: int, own: int) -> tuple[int, int | None] | None:
        """The first call after `at`, and the slot it goes through, if any."""
        end = self.funcs[own][1]
        for ad, sz, mn, op in self.md.disasm_lite(self.img[at:end], at):
            if mn == "call":
                m = re.search(r"\[rip ([+-]) (0x[0-9a-f]+|\d+)\]", op)
                if not m:
                    return ad, None
                return ad, ad + sz + int(m[2], 0) * (1 if m[1] == "+" else -1)
        return None

    def text_argument(self, call: int, own: int) -> tuple[int, int, str] | None:
        """rcx = text, edx = length, r9 = profile, set just before the call."""
        a, _, _ = self.funcs[own]
        got = {}
        for ad, sz, mn, op in self.md.disasm_lite(self.img[a:call], a):
            m = re.fullmatch(r"(rcx|r9), \[rip ([+-]) (0x[0-9a-f]+|\d+)\]", op)
            if mn == "lea" and m:
                step = int(m[3], 0) * (1 if m[2] == "+" else -1)
                got[m[1]] = ad + sz + step
            m = re.fullmatch(r"edx, (0x[0-9a-f]+|\d+)", op)
            if mn == "mov" and m:
                got["edx"] = int(m[1], 0)
            if mn == "call":
                got = {}
        if got.keys() != {"rcx", "r9", "edx"}:
            return None
        profile = self.img[got["r9"] : got["r9"] + 6].decode("latin1")
        return got["rcx"], got["edx"], profile


def show_import(e: Engine, out: str | None) -> None:
    for slot, name in e.slots.items():
        print(f"   import slot {e.base + slot:#x} {name}")
        for ad, what, own in e.uses(slot):
            if own is None:
                print(f"   {e.base + ad:#x} import stub")
                continue
            start = e.whole(own)
            print(f"   {e.base + ad:#x} {what}  in function {e.base + start:#x}")
            for p in e.pointers(start):
                print(f"      pointer to that function at {e.base + p:#x}")
            for cad, cwhat, cown in e.uses(start):
                if cown is None or not cwhat.startswith(("call", "jmp")):
                    continue
                caller = e.base + e.whole(cown)
                line = f"      called at {e.base + cad:#x} in function {caller:#x}"
                arg = e.text_argument(cad, cown)
                if arg is None:
                    print(line, "text not fixed at the call")
                    continue
                at, size, profile = arg
                text = e.img[at : at + size]
                digest = hashlib.sha256(text).hexdigest()[:12]
                print(
                    line,
                    f"text {e.base + at:#x} {size} bytes {profile} sha256 {digest}",
                )
                if out:
                    os.makedirs(out, exist_ok=True)
                    with open(f"{out}/{profile}-{digest}.hlsl", "wb") as fh:
                        fh.write(text)


def show_by_name(e: Engine) -> None:
    around = {}
    for m in NAMES.finditer(e.img):
        name, at = m[1].decode(), m.start(1)
        for ad, _, own in e.uses(at):
            if own is None:
                continue
            start = e.whole(own)
            call = e.next_call(ad, own)
            if call and call[1] in e.lookup:
                where = e.base + call[0]
                print(
                    f"   LOOKED UP BY NAME: {name} at {where:#x} in function {e.base + start:#x}"
                )
                around.setdefault(start, set()).add(name)
            else:
                print(
                    f"   name {name} used at {e.base + ad:#x} in function {e.base + start:#x}"
                )
        for p in e.pointers(at):
            print(f"   pointer to the name {name} at {e.base + p:#x}")
    if not around:
        print("   nothing of the compiler is looked up by name")
    for start, names in sorted(around.items()):
        calls = [u for u in e.uses(start) if u[1].startswith(("call", "jmp"))]
        print(
            f"      function {e.base + start:#x} ({', '.join(sorted(names))}) has {len(calls)} callers"
        )
        for ad, what, own in calls:
            inside = "a stub" if own is None else f"function {e.base + e.whole(own):#x}"
            print(f"         {what.split()[0]} at {e.base + ad:#x} in {inside}")
        for p in e.pointers(start):
            print(f"         pointer to it at {e.base + p:#x}")


def main() -> None:
    root = sys.argv[1]
    out = sys.argv[2] if len(sys.argv) > 2 else None
    for name in ENGINES:
        e = Engine(f"{root}/{name}/{name}.dll")
        print(f"== {name}")
        show_import(e, out)
        show_by_name(e)


if __name__ == "__main__":
    main()
