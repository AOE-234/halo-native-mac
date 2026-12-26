"""Runs decanter's converter over one DLL and records every gap by address.

usage: audit_decanter.py DECANTER_RECOMP DLL OUT.json [WORKERS]
"""
import importlib
import json
import multiprocessing
import pathlib
import sys
from typing import Any

import loud_fences


def main(recomp: str, dll: str, out: str, workers: str = "3") -> None:
    sys.path.insert(0, recomp)
    loud_fences.install(importlib.import_module("lift"))
    y0pe: Any = importlib.import_module("y0pe")
    emit: Any = importlib.import_module("emit")
    liftfn: Any = importlib.import_module("liftfn")
    img = y0pe.Image(dll)
    base = img.base
    plan = emit.plan_module(img)
    text_lo, text_hi = img.text[1], img.text[1] + img.text[2]

    # What decanter decided about each indirect jump, noted just before it writes the C.
    original = liftfn.FnLifter._emit

    def noted(self: Any, name: str, insns: Any, addrs: Any, *a: Any, **k: Any) -> Any:
        rows = []
        for i in insns:
            if i.mnemonic == "jmp" and i.operands and i.operands[0].type != liftfn.X.X86_OP_IMM:
                if i.address in self._jt and self._jt[i.address] <= addrs:
                    kind = "table"
                elif self._jt_scan.get(i.address):
                    kind = "table-guessed-length"
                elif i.address in self._jt_cand:
                    kind = "table-unresolved"
                elif self.ptr_jump(insns, i):
                    kind = "pointer"
                else:
                    kind = "unknown"
                rows.append([i.address - base, kind, i.op_str])
        self.noted_jumps = rows
        return original(self, name, insns, addrs, *a, **k)

    liftfn.FnLifter._emit = noted
    emit._PLANS = [plan]
    global one  # ty: ignore[unresolved-global]

    def one(rva: int) -> tuple[int, Any]:
        fl = plan["fl"]
        fl.noted_jumps = []
        got = emit._lift_one((0, rva))
        if got is None:
            return rva, None
        src, unsupported, count, failed = got
        gaps = [] if unsupported is True else [[a - base, m, str(w)] for a, m, w in unsupported]
        return rva, [count, failed, gaps, fl.noted_jumps, "y0_eh_enter" in src, src[-160:] if failed else ""]

    with multiprocessing.get_context("fork").Pool(int(workers)) as pool:
        rows = pool.map(_call, plan["emitted"], chunksize=64)
    emitted = set(plan["emitted"])
    pointers = emit.reloc_code_targets(img, text_lo, text_hi)
    gaps: dict[int, list[str]] = {}
    jumps: dict[int, list[str]] = {}
    failed = {}
    total = eh = 0
    for rva, r in rows:
        if r is None:
            failed[rva] = "no code decoded"
            continue
        total += r[0]
        eh += r[4]
        if r[1]:
            failed[rva] = r[5]
        for a, m, w in r[2]:
            gaps[a] = [m, w]  # mfence included, see loud_fences.py
        for a, kind, text in r[3]:
            jumps[a] = [kind, text]
    pathlib.Path(out).write_text(json.dumps({"dll": dll, "pdata_functions": len(plan["pdata"]), "functions": len(emitted), "instructions": total,
               "exception_functions": eh, "gaps": gaps, "jumps": jumps, "failed": failed,
               "undecodable_seeds": sorted(plan["synth_fail"]),
               "data_code_pointers": len(pointers),
               "data_code_pointers_not_in_table": sorted(pointers - emitted),
               "text": [text_lo, text_hi]}))
    print(f"{dll}: {len(emitted)} functions, {len(gaps)} gaps, {len(jumps)} indirect jumps, {len(failed)} failed")


def _call(rva: int) -> Any:
    return globals()["one"](rva)


if __name__ == "__main__":
    main(*sys.argv[1:])
