#!/usr/bin/env python3
"""Lets decanter's converter, or a fork that kept its FnLifter, answer the referee.

  decanter.py RECOMP_FOLDER JOB.json OUT_FOLDER

A builder may use this file or write another program with the same way in and out (README.md).
"""

import importlib
import json
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.dont_write_bytecode = True

import code_compare

PARTS = 16


class Flat:
    """The converter's view of a plain memory image, or of a DLL moved to another address."""

    def __init__(self, job: dict) -> None:
        self.mem = bytearray(Path(job["image"]).read_bytes())
        self.base, self.size, self.imports, self.name_off = job["base"], len(self.mem), {}, 0
        self.sections = [tuple(s) for s in job["sections"]]
        code = [s for s in self.sections if s[3] & 0x20000000]
        low = min(s[1] for s in code)
        self.text = (".text", low, max(s[1] + s[2] for s in code) - low, 0x20000000)
        self.list = []
        for u in job["units"]:
            (start, end), *more = [(a - self.base, b - self.base) for a, b in u.get("ranges") or [(u["address"], u["address"] + u["size"])]]
            self.list.append({"start": start, "end": end, "chunks": more, "unwind": {"flags": 0}})

    def functions(self) -> tuple[list[dict], int, int]:
        return self.list, len(self.list), 0

    def in_text(self, va: int) -> bool:
        return self.text[1] <= va - self.base < self.text[1] + self.text[2]

    def is_ro(self, rva: int) -> bool:
        return any(s[1] <= rva < s[1] + s[2] and not s[3] & 0x80000000 for s in self.sections)

    def u32(self, rva: int) -> int:
        return int.from_bytes(self.mem[rva : rva + 4], "little")

    def code(self, va: int, n: int) -> bytes:
        return bytes(self.mem[va - self.base : va - self.base + n])


def main() -> None:
    recomp, job_file, out = Path(sys.argv[1]).resolve(), Path(sys.argv[2]), Path(sys.argv[3])
    sys.path.insert(0, str(recomp))
    liftfn: Any = importlib.import_module("liftfn")
    job = json.loads(job_file.read_text())
    img = Flat(job)
    lifter = liftfn.FnLifter(img)
    lifter.icache = False
    known = {f["start"] for f in img.list}
    parts: list[list[str]] = [[] for _ in range(PARTS)]
    functions, unconverted = {}, {}
    for n, f in enumerate(img.list):
        at = hex(img.base + f["start"])
        try:
            source, gaps, _ = lifter.lift_function(f, known_starts=known)
        except Exception as e:  # noqa: BLE001 - whatever it is, this function was not converted
            source, gaps = "", [f"{type(e).__name__}: {e}"]
        # Inside a whole function a gap is a loud stop at that place, which L2 reports if anything ever gets there.
        if gaps and (job["level"] == "L1" or not source):
            unconverted[at] = str(gaps[0])
        else:
            functions[at] = f"f_{f['start']:x}"
            parts[n % PARTS].append(source)
    head = '#include "y0ctx.h"\n#include "y0rt.h"\n#include "y0eh.h"\n' + "".join(f"void f_{f['start']:x}(y0_ctx*);\n" for f in img.list)
    sources = [str(Path(__file__).with_name("decanter_calls.c")), str(recomp.parent / "host/xsave.c")]
    for n, p in enumerate(parts):
        file = out / f"code{n}.c"
        file.write_text(head + "\n".join(p) + "\n")
        sources.append(str(file))
    (out / "build.json").write_text(
        json.dumps({"header": "y0ctx.h", "include": [str(recomp.parent / "include")], "sources": sources, "functions": functions, "unconverted": unconverted})
    )


if __name__ == "__main__":
    code_compare.ensure_tools()
    main()
