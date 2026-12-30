"""Compiles converted engines, and looks at what they need from the rest of the app.

  compile.py --include FOLDER [--jobs N] [--hooks N] [--rule NAME] [--profile FILE] [--flag=WORD] FOLDER [FOLDER ...]

Every FOLDER is one that engine.py wrote. The only names that may be missing are the ones hn-image, hn-win32 and hn-turn
have, and exactly the first N hooks. Prints times and sizes; exit code 1 when a file does not compile or a name is wrong.
--profile FILE: what tools/pgo/record.zsh recorded in a match, so that clang knows what is called often. It only changes how the
machine code is laid out. FILE has to come from the same C: one that does not fit any more ends the build.
HN_ENGINE_FLAGS in the environment holds more words for the compiler, for scripts that call this one:
  HN_ENGINE_FLAGS=-flto=thin tools/relift-coop-engines.zsh BUILD [ENGINE...]
"""
import argparse
import concurrent.futures
import json
import os
import pathlib
import re
import subprocess
import sys
import time

# The M5 by its name: Apple's clang 21 takes "native" for an M4 on an M5 Pro.
FLAGS = ["-arch", "arm64", "-mcpu=apple-m5", "-O2", "-w", "-fexceptions", "-fno-stack-protector", "-fno-strict-aliasing", "-fwrapv", "-ffp-contract=off", "-fvisibility=hidden"]
# Without the last one, clang takes everything that was seldom called for something to make small.
PROFILE = ["-Wno-everything", "-Werror=profile-instr-out-of-date", "-mllvm", "-pgso=false"]
LANGUAGE = {".c": ["-std=gnu11"], ".cc": ["-xc++", "-std=gnu++20", "-fcxx-exceptions", "-nostdinc++"]}
BEHIND = 1 << 40  # hooks.ORIGINAL; not imported, because this file also runs with an older Python
CRATES = pathlib.Path(__file__).resolve().parents[1] / "crates"
APP = frozenset(["hn_eh_land", "hn_eh_catch", "hn_eh_lost", "hn_guest_function", "hn_slot_tables", "y0_dispatch", "y0_trap", "y0_fault", "y0_fastfail", "y0_cpuid", "y0_rdtsc", "y0_set_mxcsr", "y0_xsave", "solo_wanted", "solo_waiting", "solo_give_way", "solo_wait_again", "hn_coop_large_group", "hn_coop_goes_on"])
SYSTEM = frozenset(["___chkstk_darwin", "___divti3", "___udivti3", "___modti3", "___umodti3", "_memcpy", "_memset", "_bzero", "_fma", "_fmaf", "_sin", "_cos", "_tan", "_atan2", "_log2", "_log1p", "_exp2", "_expm1", "_ldexp", "_frexp", "_scalbn", "_fmod", "_remainder", "_fegetround", "_fesetround", "___sincos_stret",
                    "___gxx_personality_v0", "___cxa_begin_catch", "___cxa_end_catch", "__Unwind_Resume", "___clang_call_terminate", "__ZTVN10__cxxabiv117__class_type_infoE"])


def strangers(profile: pathlib.Path, files: list[pathlib.Path]) -> list[str]:
    """Functions of a profile that the C does not have. clang says nothing about those."""
    shown = subprocess.run(["xcrun", "llvm-profdata", "show", "--all-functions", str(profile)], capture_output=True, text=True, check=True).stdout
    names = set(re.findall(r"^  (?:\S*[;:])?(\w+):$", shown, re.MULTILINE))
    if not names:
        raise SystemExit(f"{profile} names no functions")
    there: set[str] = set()
    for f in files:
        there.update(x.decode() for x in re.findall(rb"\b(?:[fg]_[0-9a-f]+|y0_imp_[0-9a-f]+|y0_import_\d+)(?=\()", f.read_bytes()))
    return sorted(n for n in names - there if behind_a_rule(n) not in there)


def behind_a_rule(name: str) -> str:
    """What a function is called once one of ours stands in for it: the same C under another name (hooks.ORIGINAL)."""
    kind, _, at = name.partition("_")
    return f"{kind}_{int(at, 16) + BEHIND:x}" if kind in ("f", "g") else ""


def main() -> int:
    p = argparse.ArgumentParser(description="Compiles converted engines.")
    p.add_argument("--include", type=pathlib.Path, action="append", default=[pathlib.Path(__file__).parent / "include", CRATES / "hn-eh/include"])
    p.add_argument("--jobs", type=int, default=8)
    p.add_argument("--hooks", type=int, default=0)
    p.add_argument("--rule", action="append", default=[], help="a function of ours that engine.py --rule put in")
    p.add_argument("--flag", action="append", default=[], help="one more word for the compiler, such as --flag=-flto=thin")
    p.add_argument("--profile", type=pathlib.Path, help="a recording of tools/pgo/record.zsh")
    p.add_argument("--only", default="*", help="only the files with such a name; names are not looked at then")
    p.add_argument("folder", nargs="+", type=pathlib.Path)
    a = p.parse_args()
    a.flag = os.environ.get("HN_ENGINE_FLAGS", "").split() + a.flag
    flags = FLAGS + a.flag
    if a.profile:  # -w would also hide that a profile does not fit, and then clang leaves it out
        flags = [f for f in FLAGS if f != "-w"] + [*PROFILE, f"-fprofile-use={a.profile.resolve(strict=True)}"] + a.flag
    began = time.monotonic()
    files = sorted((f for d in a.folder for f in d.glob(f"{a.only}.c*")), key=lambda f: -f.stat().st_size)
    include = [f"-I{x}" for x in a.include]
    if a.profile and a.only == "*" and (strange := strangers(a.profile, files)):
        print(f"{a.profile} was recorded with other C: {len(strange)} of its functions are not here, such as {strange[:5]}")
        return 1

    def one(f: pathlib.Path) -> tuple[pathlib.Path, str]:
        r = subprocess.run(["clang", *flags, *LANGUAGE[f.suffix], *include, "-c", str(f), "-o", str(f.with_suffix(".o"))], capture_output=True, text=True, check=False)
        return f, r.stderr if r.returncode else ""

    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        bad = [(f, e) for f, e in pool.map(one, files) if e]
    for f, e in bad[:5]:
        print(f"DOES NOT COMPILE {f}\n{e[:1500]}")
    if bad:
        return 1
    ok = True
    hooks: set[str] = set()
    rules = {f"_{r}" for r in a.rule}
    if a.only != "*" or any(f.startswith("-flto") for f in a.flag):  # with -flto they are not machine code yet
        print(f"{len(files)} files compiled in {time.monotonic() - began:.1f} s with {a.jobs} at a time")
        return 0
    for d in a.folder:
        objects = sorted(d.glob("*.o"))
        names = subprocess.run(["nm", *map(str, objects)], capture_output=True, text=True, check=True).stdout.splitlines()
        if "-fprofile-generate" in a.flag:  # every object has clang's own names for the recording, and needs its library
            names = [x for x in names if not x.split()[-1:] or not x.split()[-1].startswith("___llvm_profile")]
        there = [x.split()[-1] for x in names if len(x.split()) == 3 and x.split()[1] in "TSDC" and not x.split()[2].startswith(("__ZTI", "__ZTS", "___clang"))]
        wanted = {x.split()[-1] for x in names if x.split()[:1] == ["U"]}
        missing = wanted - set(there)
        rules -= missing
        used = {x for x in missing if x.startswith("_hn_hook_")}
        hooks |= used
        strange = {x for x in missing - used if x[1:] not in APP and x[1:] not in a.rule and x not in SYSTEM}
        made = d / "manifest.json"
        if made.exists() and bool(json.loads(made.read_text()).get("coop_rules")) != bool({"_hn_coop_large_group", "_hn_coop_goes_on"} & missing):
            ok = False
            print(f"{d.name}: the rules for large groups are in the manifest or in the objects, not in both")
        if strange or len(there) != len(set(there)):
            ok = False
            print(f"{d.name}: names nobody has: {sorted(strange)[:10]}, twice: {len(there) - len(set(there))}")
        text = sum(int(line.split()[0]) for line in subprocess.run(["size", *map(str, objects)], capture_output=True, text=True, check=True).stdout.splitlines()[1:])
        print(json.dumps({"image": d.name, "objects": len(objects), "object_bytes": sum(o.stat().st_size for o in objects), "code_bytes": text}))
    if rules:
        ok = False
        print(f"nothing calls {sorted(rules)}")
    if hooks != {f"_hn_hook_{n}" for n in range(a.hooks)}:
        ok = False
        print(f"hooks in the objects: {sorted(hooks)}, wanted: {a.hooks}")
    print(f"{len(files)} files compiled in {time.monotonic() - began:.1f} s with {a.jobs} at a time")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
