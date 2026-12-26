"""Count different DXBC shaders inside the zlib streams of .sdc files. Reads only. Usage: count_packed_shaders.py DIR..."""

import collections
import hashlib
import re
import struct
import sys
import zlib
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

ZLIB = re.compile(rb"\x78[\x01\x5e\x9c\xda]")
KINDS = ("ps", "vs", "gs", "hs", "ds", "cs")


def kind(blob: bytes, chunks: int) -> str:
    for off in struct.unpack_from(f"<{chunks}I", blob, 32):
        if blob[off : off + 4] in (b"SHDR", b"SHEX"):
            v = struct.unpack_from("<I", blob, off + 8)[0]
            name = KINDS[v >> 16] if v >> 16 < len(KINDS) else "?"
            return f"{name}_{v >> 4 & 15}_{v & 15}"
    return "?"


def scan(path: Path) -> tuple[list[int], dict[bytes, str]]:
    data = path.read_bytes()
    pos = streams = covered = bad = 0
    found: dict[bytes, str] = {}
    while m := ZLIB.search(data, pos):
        z = zlib.decompressobj()
        try:
            out = z.decompress(data[m.start() :])
        except zlib.error:
            pos = m.start() + 1
            continue
        if not z.eof:
            pos = m.start() + 1
            continue
        pos = len(data) - len(z.unused_data)
        streams += 1
        covered += pos - m.start()
        i = out.find(b"DXBC")
        while i >= 0:
            one, size, chunks = struct.unpack_from("<III", out, i + 20) if i + 32 <= len(out) else (0, 0, 0)
            if one == 1 and 32 < size <= len(out) - i and 0 < chunks < 32:
                blob = out[i : i + size]
                found[hashlib.sha1(blob).digest()] = kind(blob, chunks)
            else:
                bad += 1
            i = out.find(b"DXBC", i + 4)
    return [len(data), streams, covered, bad], found


if __name__ == "__main__":
    for root in map(Path, sys.argv[1:]):
        files = [p for p in root.rglob("*.sdc") if p.stat().st_size]
        total, shaders = [0] * 4, {}
        with ProcessPoolExecutor(6) as pool:
            for nums, found in pool.map(scan, files):
                total = [a + b for a, b in zip(total, nums, strict=True)]
                shaders |= found
        print("/".join(root.parts[-3:]), f"files {len(files)}, bytes {total[0]}, streams {total[1]},")
        print(f"  bytes inside streams {total[2]}, unreadable {total[3]}, different shaders {len(shaders)}")
        print(" ", dict(collections.Counter(shaders.values())))
