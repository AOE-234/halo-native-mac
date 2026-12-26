"""Builds converted code with the referee's own flags and runs it on this Mac's processor.

What a converter gets and gives is described in README.md.
"""

import hashlib
import json
import os
import shlex
import struct
import subprocess
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

from .reference import Case, Region

HERE = Path(__file__).parent
FLAGS = (
    ["-arch", "arm64", "-mcpu=apple-m5", "-std=gnu11", "-O2", "-w", "-fexceptions", "-fwrapv", "-fno-strict-aliasing", "-ffp-contract=off"]
)
HEAD, REGION, CASE = struct.Struct("<4IQ"), struct.Struct("<3Q1000s"), struct.Struct("<10I")
RESULT = struct.Struct("<2I120s18Q512s")
STATUS = ("returned", "stopped", "fault", "does not finish")


class ToolFailure(Exception):
    """The comparison itself could not be done."""


@dataclass
class Result:
    status: str
    why: str
    regs: list[int]
    flags: int
    mxcsr: int
    vectors: bytes
    memory: dict[int, int]


def convert(command: str, job: dict, out: Path) -> dict:
    """Hands the original code to a converter and returns its build.json."""
    out.mkdir(parents=True, exist_ok=True)
    (out / "job.json").write_text(json.dumps(job))
    done = subprocess.run([*shlex.split(command), str(out / "job.json"), str(out)], check=False, capture_output=True, text=True)
    (out / "converter.log").write_text(done.stdout + done.stderr)
    if done.returncode:
        raise ToolFailure(f"the converter ended with {done.returncode}: {(done.stderr or done.stdout)[-2000:]}")
    build = json.loads((out / "build.json").read_text())
    known = {int(k, 0): v for k, v in build["functions"].items()}
    refused = {int(k, 0): v for k, v in build.get("unconverted", {}).items()}
    wanted = {u["address"] for u in job["units"]}
    if known.keys() & refused.keys() or known.keys() | refused.keys() != wanted:
        raise ToolFailure("build.json must name every unit once, as converted or not")
    build["functions"], build["unconverted"] = known, refused
    return build


def compile_all(build: dict, out: Path) -> Path:
    """One program out of the converted C, the referee's driver and a table of the functions."""
    order = sorted(build["functions"])
    names = [build["functions"][a] for a in order]
    header = f'-DGUEST_HEADER="{build.get("header", "guest.h")}"'
    table = "#include GUEST_HEADER\n" + "".join(f"void {n}(y0_ctx*);\n" for n in names)
    table += f"void (*const hn_units[])(y0_ctx*)={{{','.join(names)}}};\n"
    table += f"const uint64_t hn_addresses[]={{{','.join(f'{a:#x}ull' for a in order)}}};\nconst uint32_t hn_count={len(order)};\n"
    (out / "table.c").write_text(table)
    include = [f"-I{d}" for d in [*build.get("include", []), HERE]]
    extra = [f"-D{d}" for d in build.get("defines", [])]
    sources = [*build["sources"], str(out / "table.c"), str(HERE / "driver.c")]

    def one(item: tuple[int, str]) -> str:
        obj = str(out / f"part{item[0]}.o")
        done = subprocess.run(["clang", *FLAGS, header, *extra, *include, "-c", item[1], "-o", obj], check=False, capture_output=True, text=True)
        if done.returncode:
            raise ToolFailure(f"{item[1]} does not compile:\n{done.stderr[:3000]}")
        return obj

    with ThreadPoolExecutor(8) as pool:
        objects = list(pool.map(one, enumerate(sources)))
    program = out / "converted"
    done = subprocess.run(["clang", "-arch", "arm64", *objects, "-o", str(program)], check=False, capture_output=True, text=True)
    if done.returncode:
        raise ToolFailure(f"linking failed:\n{done.stderr[:3000]}")
    return program


def run(program: Path, regions: list[Region], gs: int, cases: list[Case], where: Path, seconds: int = 2) -> list[Result]:
    """Every case in order. The files are removed when all went well."""
    asked, answers = where.with_suffix(".cases"), where.with_suffix(".results")
    with open(asked, "wb") as f:
        f.write(HEAD.pack(0x31434E48, len(regions), len(cases), seconds, gs))
        for r in regions:
            f.write(REGION.pack(r.address, r.size, 1 if r.file else len(r.variants), r.file.encode()))
            if not r.file:
                f.writelines(r.variants)
        for c in cases:
            f.write(CASE.pack(c.unit, len(c.pokes), *(*c.variants, *[0] * 8)[:8]))
            f.write(c.pack())
            f.writelines(struct.pack("<2Q", *p) for p in c.pokes)
    env = {"PATH": "/usr/bin:/bin", "PLANT": os.environ.get("PLANT", "0")}  # PLANT is only read by plants.c
    # close_fds=False lets Python use posix_spawn. A fork would copy the map of all memory Unicorn has reserved.
    done = subprocess.run([str(program.resolve()), str(asked), str(answers)], check=False, capture_output=True, text=True, env=env, close_fds=False)
    if done.returncode not in (0, 75):
        raise ToolFailure(f"{program} ended with {done.returncode}: {done.stderr[-500:]}")
    data, at, out = answers.read_bytes(), 0, []
    for _ in cases:
        status, n, why, *regs, vectors = RESULT.unpack_from(data, at)
        at += RESULT.size
        words = struct.unpack_from(f"<{2 * n}Q", data, at)
        at += 16 * n
        out.append(Result(STATUS[status], why.rstrip(b"\0").decode(errors="replace"), regs[:16], regs[16], regs[17], vectors, dict(zip(words[::2], words[1::2]))))
    if at != len(data):
        raise ToolFailure("the results do not fit the cases")
    asked.unlink()
    answers.unlink()
    return out


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()
