"""convert/engine.py, plus jump tables that it cannot size by itself. Same arguments.

A compiler leaves the bounds check out of a switch whose other values cannot happen. The converter then has no limit for
the table and stops. Each table named here was read from the engine by hand. Every entry becomes a known target of that
one jump; any other target still stops the game by name, as at every computed jump.
"""

import pathlib
import struct
import sys
from typing import Any

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "convert"))

import engine
import flow

# (SHA-256 of the DLL, offset of the jump) -> (offset of the table, offset of the first byte after it)
TABLES = {
    # haloreach.dll, function 2d6f48: `edx - 0xe442` picks one of 51 entries; the table ends where the function does.
    ("738dd2d24ea3aea12e1ee9aa4a61094bf116027d42004c35a19e5048608b0894", 0x2D700E): (0x2D72C8, 0x2D7394),
    # haloreach.dll, piece 871b33: 14 entries (`cmp eax, 0xd`); the table's base is in r9 across a call.
    ("738dd2d24ea3aea12e1ee9aa4a61094bf116027d42004c35a19e5048608b0894", 0x871B9C): (0x871F28, 0x871F60),
    # haloreach.dll, the function around 6f1f9a: 20 entries, the limit held in eax (`cmp edx, eax`).
    ("738dd2d24ea3aea12e1ee9aa4a61094bf116027d42004c35a19e5048608b0894", 0x6F1F9A): (0x6F2044, 0x6F2094),
}

follow = flow.Flow.follow


def follow_with_tables(self: Any, by: dict[int, Any], *args: Any) -> dict[int, set[int] | None]:
    found = follow(self, by, *args)
    base, sha = self.img.base, self.img.sha256
    for (wanted, jump), (first, end) in TABLES.items():
        if wanted == sha and base + jump in by:
            raw = self.img.unmoved[first:end]
            # Zero fills the numbers in between that cannot happen.
            found[base + jump] = {base + rva for (rva,) in struct.iter_unpack("<I", raw) if rva}
    return found


flow.Flow.follow = follow_with_tables  # ty: ignore[invalid-assignment]

if __name__ == "__main__":
    sys.setrecursionlimit(10000)
    engine.main()
