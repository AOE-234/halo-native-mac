"""Puts both converters' gaps side by side, by address. usage: audit_summary.py BUILD I08_TOOLS OUT.json [DLL...]"""
import collections
import glob
import json
import multiprocessing
import os
import pathlib
import pickle
import re
import sys
from typing import Any


def study(job: tuple[str, str]) -> dict[str, Any]:
    build, dll = job
    name = "mss64dsp" if dll.endswith(".flt") else dll.rsplit(".", 1)[0]
    dec = json.loads(pathlib.Path(f"{build}/audit/{name}.dec.json").read_text())
    with open(f"{build}/dll/{dll}.cfg.pickle", "rb") as fh:
        prog: Any = pickle.load(fh)
    entries = set(prog.functions)
    reach: set[int] = set()
    kinds: dict[int, str] = {}
    tables = 0
    for fn in prog.functions.values():
        for b in fn.blocks.values():
            reach.update(i.rva for i in b.insns)
            if b.kind == "table":
                kinds[b.insns[-1].rva] = "table"
            elif b.kind == "ijmp":
                i = b.insns[-1]
                op = i.ops[0]
                if op.t == "m":
                    kinds[i.rva] = "pointer" if not op.index else "table-unresolved"
                else:
                    # A register jump: a table when the register was just computed by adding the image base.
                    why = "pointer"
                    for p in reversed(b.insns[-12:-1]):
                        if p.ops and p.ops[0].t == "r" and prog_reg(p.ops[0].reg) == prog_reg(op.reg) and p.mnemonic not in ("cmp", "test"):
                            why = "table-unresolved" if p.mnemonic == "add" else "pointer"
                            break
                    kinds[i.rva] = why
    tables = sum(k == "table" for k in kinds.values())
    unlifted: dict[int, str] = {}
    for path in glob.glob(f"{build}/i08/{name}/f_*.c"):
        for m in re.finditer(r'i08_unimplemented\(c,0x([0-9a-f]+),"([^"]*)"\)', pathlib.Path(path).read_text()):
            unlifted[int(m[1], 16)] = m[2]
    gaps = {int(a): g for a, g in dec["gaps"].items()}
    jumps = {int(a): j[0] for a, j in dec["jumps"].items()}
    # Installation 08 follows the code from each entry, so an address it never reached is
    # data (jump tables between functions) that decanter read as instructions.
    real = {a: g[0] for a, g in gaps.items() if a in reach}
    weak = {a: k for a, k in jumps.items() if a in reach and k in ("table-unresolved", "unknown", "table-guessed-length")}
    i08_weak = {a for a, k in kinds.items() if k == "table-unresolved"}
    dec_ok = {a for a, k in jumps.items() if k == "table"}
    return {"dll": dll, "instructions_reached": len(reach), "decanter_functions": dec["functions"], "i08_functions": len(entries),
            "decanter_exception_functions": dec["exception_functions"], "decanter_failed_functions": len(dec["failed"]),
            "decanter_unconverted_total": len(gaps), "decanter_unconverted_in_data": len(gaps) - len(real),
            "decanter_unconverted_reached": len(real), "decanter_unconverted_kinds": collections.Counter(real.values()).most_common(),
            "decanter_unconverted_at": [hex(a) for a in sorted(real)][:40],
            "i08_unconverted": len(unlifted), "i08_unconverted_kinds": collections.Counter(v.split()[0] for v in unlifted.values()).most_common(),
            "unconverted_by_both": len(set(real) & set(unlifted)),
            "jump_tables": len({a for a, k in kinds.items() if k == "table"} | dec_ok & reach | i08_weak),
            "i08_tables_resolved": tables, "i08_tables_unresolved": len(i08_weak),
            "decanter_tables_exact": len(dec_ok & reach), "decanter_weak": collections.Counter(weak.values()),
            "unresolved_by_both": [hex(a) for a in sorted(i08_weak & (set(jumps) - dec_ok))],
            "i08_unresolved_at": [hex(a) for a in sorted(i08_weak)][:20],
            "code_pointers_not_in_decanter_table": len(dec["data_code_pointers_not_in_table"]),
            "code_pointers_not_in_i08_table": len(prog.data_code_pointers - entries),
            "code_pointers": len(prog.data_code_pointers)}


def prog_reg(name: str | None) -> str:
    n = name or ""
    n = n.rstrip("dwb") if n[:1] == "r" and n[1:2].isdigit() else n
    return n[-2:] if n[:1] in "re" and not n[1:2].isdigit() else n


def main(build: str, tools: str, out: str, *dlls: str) -> None:
    sys.path.insert(0, tools)
    names = dlls or sorted(d for d in os.listdir(f"{build}/dll") if os.path.exists(f"{build}/dll/{d}.cfg.pickle"))
    names = [n for n in names if os.path.exists(f"{build}/audit/{'mss64dsp' if n.endswith('.flt') else n.rsplit('.', 1)[0]}.dec.json")]
    with multiprocessing.get_context("fork").Pool(3) as pool:
        rows = pool.map(study, [(build, n) for n in names], chunksize=1)
    pathlib.Path(out).write_text(json.dumps(rows, indent=1))
    for r in rows:
        print(json.dumps({k: v for k, v in r.items() if k not in ("decanter_unconverted_at", "i08_unresolved_at")}))


if __name__ == "__main__":
    main(*sys.argv[1:])
