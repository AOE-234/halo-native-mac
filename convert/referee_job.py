"""Answers the referee's comparison (referee/code_compare/README.md):  referee_job.py [--whole [--inner]] JOB.json FOLDER

Snippets (L1) are converted on the register block with every flag kept, because the referee looks at all of it. With --whole
the units become what the engine really gets: registers as arguments, frames in variables, only what is read is kept.
--inner treats those that others call as never called from outside, so what comes back in xmm6 to xmm15 does not count.
"""
import json
import pathlib
import sys
from typing import Any

import engine
import facts
import frames
import liveness

PARTS = 12


class Flat:
    """The converter's view of a plain memory image."""

    name = "a plain memory image"  # no DLL's name, so nothing kept by hand for one (idle.py) is looked for here

    def __init__(self, job: dict[str, Any]) -> None:
        self.mem = pathlib.Path(job["image"]).read_bytes()
        self.base, self.size, self.imports, self.name_off = job["base"], len(self.mem), {}, 0
        self.sections = [tuple(s) for s in job["sections"]]
        code = [s for s in self.sections if s[3] & 0x20000000]
        low = min(s[1] for s in code)
        self.text = (".text", low, max(s[1] + s[2] for s in code) - low, 0x20000000)
        self.list = []
        for u in job["units"]:
            (start, end), *more = [(a - self.base, b - self.base) for a, b in u.get("ranges") or [(u["address"], u["address"] + u["size"])]]
            self.list.append({"start": start, "end": end, "chunks": more, "unwind": {"flags": 0}})

    def functions(self) -> tuple[list[dict[str, Any]], int, int]:
        return self.list, len(self.list), 0

    def in_text(self, va: int) -> bool:
        return self.text[1] <= va - self.base < self.text[1] + self.text[2]

    def is_ro(self, rva: int) -> bool:
        return any(s[1] <= rva < s[1] + s[2] and not s[3] & 0x80000000 for s in self.sections)

    def u32(self, rva: int) -> int:
        return int.from_bytes(self.mem[rva:rva + 4], "little")

    def code(self, va: int, n: int) -> bytes:
        return self.mem[va - self.base:va - self.base + n]


def main() -> None:
    whole, (job_file, folder) = "--whole" in sys.argv, sys.argv[-2:]
    out, here = pathlib.Path(folder), pathlib.Path(__file__).resolve().parent
    job = json.loads(pathlib.Path(job_file).read_text())
    img = Flat(job)
    lf = frames.FrameLifter(img)
    lf.keep_flags = not whole
    rvas = sorted(lf.known)
    codes = {r: lf.code_of(r) for r in rvas}
    broken = {r: f"cannot follow or read {(*c.untraced, *c.undecoded)[0]:#x}" for r, c in codes.items() if c.untraced or c.undecoded}
    lf.facts = facts.finish({r: facts.look(codes[r], lf, escapes=False) for r in rvas if r not in broken})
    lf.unknown_area = max((f.area for f in lf.facts.values() if f.area is not None), default=facts.HOME)
    drafts, shapes, count = {}, {}, {"direct": 0, "local": 0}
    for r in rvas:
        if r in broken:
            continue
        name, lines, plan, heads, shape, gaps = engine.draft_one(lf, r, block=not whole)
        if gaps:
            broken[r] = str(gaps[0])
            continue
        count["direct"] += shape.direct
        count["local"] += plan is not None
        drafts[r], shapes["f_" + name] = (name, lines, plan, heads), shape
    called = {node[3] for s in shapes.values() for node in s.nodes if node[3]}
    live = liveness.Engine(shapes, called if "--inner" in sys.argv else set())
    live.settle()
    parts: list[list[str]] = [[] for _ in range(PARTS)]
    for n, d in enumerate(drafts.values()):
        parts[n % PARTS].append(engine.text_of(live, *d))
    sources = [here / "tests/referee_calls.c", here.parent / "refs/decanter/host/xsave.c"]
    for n, p in enumerate(parts):
        sources.append(out / f"code{n}.c")
        sources[-1].write_text(engine.shard_text(p, lf))
    (out / "build.json").write_text(json.dumps({
        "header": "converted.h", "include": [str(here / "include"), str(here.parent / "crates/hn-abi/include")], "sources": [str(s) for s in sources],
        "functions": {hex(img.base + r): f"f_{d[0]}" for r, d in drafts.items()}, "unconverted": {hex(img.base + r): why for r, why in broken.items()}}))
    print(f"{len(rvas)} units, {count['direct']} with registers as arguments, {count['local']} with the frame in variables")


if __name__ == "__main__":
    main()
