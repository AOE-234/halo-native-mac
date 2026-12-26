"""Count distinct uncompressed DXBC shaders per game folder (read-only)."""

import collections
import mmap
import os
import struct
import sys

root = sys.argv[1]
S = {0: "ps", 1: "vs", 2: "gs", 3: "hs", 4: "ds", 5: "cs"}
allseen = set()
for g in ["halo1", "halo2", "halo3", "halo3odst", "haloreach", "halo4", "groundhog"]:
    seen = {}
    hits = 0
    files = 0
    withs = collections.Counter()
    nbytes = 0
    comp = 0
    for dp, _, fs in os.walk(f"{root}/{g}"):
        for f in fs:
            p = os.path.join(dp, f)
            sz = os.path.getsize(p)
            if sz < 64 or f.endswith((".bik", ".bk2", ".fsb", ".pck", ".wem")):
                continue
            files += 1
            nbytes += sz
            with (
                open(p, "rb") as fh,
                mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ) as m,
            ):
                i = m.find(b"DXBC")
                while i >= 0:
                    if i + 32 <= sz:
                        one, size, cnt = struct.unpack_from("<III", m, i + 20)
                        if (
                            one == 1
                            and 32 < size < 4_000_000
                            and 0 < cnt < 20
                            and i + size <= sz
                        ):
                            hits += 1
                            withs[os.path.splitext(f)[1]] += 1
                            h = m[i + 4 : i + 20]
                            if h not in seen:
                                k = "?"
                                for c in range(cnt):
                                    o = struct.unpack_from("<I", m, i + 32 + 4 * c)[0]
                                    if m[i + o : i + o + 4] in (b"SHEX", b"SHDR"):
                                        v = struct.unpack_from("<I", m, i + o + 8)[0]
                                        k = f"{S.get(v >> 16, '?')}_{(v >> 4) & 15}_{v & 15}"
                                seen[h] = k
                    i = m.find(b"DXBC", i + 4)
    allseen |= set(seen)
    print(
        g,
        "files",
        files,
        "GB %.1f" % (nbytes / 1e9),
        "DXBC hits",
        hits,
        "distinct",
        len(seen),
        dict(collections.Counter(seen.values())),
        "in",
        dict(withs),
        flush=True,
    )
print("all distinct", len(allseen))
