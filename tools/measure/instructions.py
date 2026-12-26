# /// script
# dependencies = ["pefile","capstone"]
# ///
"""Linear census of each engine's .text by .pdata function ranges."""

import collections
import struct
import sys

import capstone
import pefile

root = sys.argv[1]
md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
md.detail = False
md.skipdata = True
fam = lambda m: (
    "avx/vex"
    if m.startswith("v") and m not in ("verr", "verw", "vmcall")
    else "x87"
    if m.startswith("f") and not m.startswith("fx")
    else "lock/atomic"
    if m.startswith(("lock ", "xchg"))
    else "approx"
    if m in ("rcpps", "rcpss", "rsqrtps", "rsqrtss")
    else "aes/crypto"
    if m.startswith(("aes", "pclmul", "sha"))
    else "sys"
    if m
    in (
        "cpuid",
        "rdtsc",
        "rdtscp",
        "xgetbv",
        "syscall",
        "int",
        "int3",
        "ud2",
        "mfence",
        "lfence",
        "sfence",
        "pause",
        "stmxcsr",
        "ldmxcsr",
        "rdrand",
        "rdgsbase",
    )
    else None
)
for rel in [
    "halo3/halo3.dll",
    "halo3odst/halo3odst.dll",
    "haloreach/haloreach.dll",
    "halo4/halo4.dll",
    "groundhog/groundhog.dll",
    "halo2/halo2.dll",
    "halo1/halo1.dll",
]:
    pe = pefile.PE(f"{root}/{rel}", fast_load=True)
    img = pe.get_memory_mapped_image()
    base = pe.OPTIONAL_HEADER.ImageBase
    d = pe.OPTIONAL_HEADER.DATA_DIRECTORY[3]
    ents = [
        struct.unpack_from("<III", img, d.VirtualAddress + i)
        for i in range(0, d.Size, 12)
    ]
    ents = [e for e in ents if e[0]]
    prim = 0
    handlers = 0
    cov = 0
    c = collections.Counter()
    m = collections.Counter()
    tot = 0
    ij = 0
    ic = 0
    for a, b, u in ents:
        fl = img[u] >> 3
        if not fl & 4:
            prim += 1
        if fl & 3:
            handlers += 1
        cov += b - a
        for _, _, mn, op in md.disasm_lite(img[a:b], base + a):
            tot += 1
            m[mn] += 1
            f = fam(mn)
            if f:
                c[f] += 1
            if mn == "jmp" and not op.startswith("0x"):
                ij += 1
            if mn == "call" and not op.startswith("0x") and "rip" not in op:
                ic += 1
    print(
        rel,
        "insns",
        tot,
        "primary funcs",
        prim,
        "with SEH/unwind handler",
        handlers,
        "pdata bytes",
        cov,
        "distinct mnemonics",
        len(m),
        "indirect jmps",
        ij,
        "indirect calls",
        ic,
        dict(c),
        "bad",
        m.get(".byte", 0),
        flush=True,
    )
