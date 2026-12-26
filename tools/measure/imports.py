# /// script
# dependencies = ["pefile"]
# ///
import sys

import pefile

for g in ["halo1", "halo2", "halo3", "halo3odst", "haloreach", "halo4", "groundhog"]:
    pe = pefile.PE(f"{sys.argv[1]}/{g}/{g}.dll")
    out = {}
    for e in list(pe.DIRECTORY_ENTRY_IMPORT) + list(
        getattr(pe, "DIRECTORY_ENTRY_DELAY_IMPORT", [])
    ):
        n = e.dll.decode().lower()
        if n.startswith(("d3d", "dxgi", "xaudio")):
            out[n] = [(i.name or b"#%d" % i.ordinal).decode() for i in e.imports]
        if n.startswith("kernel32"):
            out["exec-mem/fiber/seh"] = [
                i.name.decode()
                for i in e.imports
                if i.name
                and any(
                    k in i.name.decode()
                    for k in (
                        "Protect",
                        "VirtualAlloc",
                        "Fiber",
                        "Exception",
                        "Unwind",
                        "Affinity",
                        "Performance",
                        "ThreadContext",
                    )
                )
            ]
    print(g, out)
