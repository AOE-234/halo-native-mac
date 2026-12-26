# /// script
# dependencies = ["pefile","capstone"]
# ///
import collections
import struct
import sys

import pefile

root = sys.argv[1]
for rel in [
    "halo1/halo1.dll",
    "halo2/halo2.dll",
    "halo3/halo3.dll",
    "halo3odst/halo3odst.dll",
    "haloreach/haloreach.dll",
    "halo4/halo4.dll",
    "groundhog/groundhog.dll",
]:
    pe = pefile.PE(f"{root}/{rel}")
    print(
        "=====",
        rel,
        "machine",
        hex(pe.FILE_HEADER.Machine),
        "linker",
        pe.OPTIONAL_HEADER.MajorLinkerVersion,
        pe.OPTIONAL_HEADER.MinorLinkerVersion,
        "dllchars",
        hex(pe.OPTIONAL_HEADER.DllCharacteristics),
    )
    for s in pe.sections:
        ch = s.Characteristics
        print(
            "  sec",
            s.Name.rstrip(b"\0").decode("latin1"),
            hex(s.VirtualAddress),
            "vs",
            s.Misc_VirtualSize,
            "raw",
            s.SizeOfRawData,
            ("X" if ch & 0x20000000 else "") + ("W" if ch & 0x80000000 else ""),
            f"ent {s.get_entropy():.2f}",
        )
    exc = pe.OPTIONAL_HEADER.DATA_DIRECTORY[3]
    print("  pdata entries", exc.Size // 12)
    lc = getattr(pe, "DIRECTORY_ENTRY_LOAD_CONFIG", None)
    if lc:
        st = lc.struct
        print(
            "  CFG count",
            getattr(st, "GuardCFFunctionCount", None),
            "flags",
            hex(getattr(st, "GuardFlags", 0) or 0),
            "SEH cookie",
            hex(getattr(st, "SecurityCookie", 0) or 0),
        )
    tot = 0
    for e in pe.DIRECTORY_ENTRY_IMPORT:
        tot += len(e.imports)
        print("  imp", e.dll.decode(), len(e.imports))
    for e in getattr(pe, "DIRECTORY_ENTRY_DELAY_IMPORT", []):
        print("  delay", e.dll.decode(), len(e.imports))
    print("  total imports", tot)
    exp = getattr(pe, "DIRECTORY_ENTRY_EXPORT", None)
    if exp:
        print(
            "  exports",
            [(x.name or b"?").decode() for x in exp.symbols][:12],
            len(exp.symbols),
        )
    print(
        "  relocs",
        sum(len(b.entries) for b in getattr(pe, "DIRECTORY_ENTRY_BASERELOC", [])),
    )
    data = pe.__data__
    d = bytes(data)
    n = 0
    i = 0
    kinds = collections.Counter()
    while True:
        i = d.find(b"DXBC", i)
        if i < 0:
            break
        try:
            size = struct.unpack_from("<I", d, i + 24)[0]
            cnt = struct.unpack_from("<I", d, i + 28)[0]
            if 32 < size < 5_000_000 and 0 < cnt < 20:
                n += 1
                for k in range(cnt):
                    o = struct.unpack_from("<I", d, i + 32 + 4 * k)[0]
                    t = d[i + o : i + o + 4]
                    if t in (b"SHEX", b"SHDR", b"DXIL"):
                        v = struct.unpack_from("<I", d, i + o + 8)[0]
                        kinds[
                            (
                                t.decode(),
                                {
                                    0: "ps",
                                    1: "vs",
                                    2: "gs",
                                    3: "hs",
                                    4: "ds",
                                    5: "cs",
                                }.get(v >> 16, "?"),
                                f"{(v >> 4) & 15}.{v & 15}",
                            )
                        ] += 1
        except (struct.error, IndexError):
            pass
        i += 4
    print("  DXBC in dll", n, dict(kinds))
    for dbg in getattr(pe, "DIRECTORY_ENTRY_DEBUG", []):
        if dbg.entry and hasattr(dbg.entry, "PdbFileName"):
            print("  pdb", dbg.entry.PdbFileName)
