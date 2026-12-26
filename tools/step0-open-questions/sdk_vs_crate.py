"""List Metal SDK types and methods that objc2-metal lacks. Usage: sdk_vs_crate.py SDK_METAL_HEADERS CRATE_SRC"""

import re
import sys
from pathlib import Path

headers, crate = Path(sys.argv[1]), Path(sys.argv[2])
rust = "".join(p.read_text(errors="ignore") for p in crate.rglob("*.rs"))
# objc2 writes a trailing NSError argument as "error:_".
have = {s.removesuffix("_") for s in re.findall(r"unsafe\(method\(([^)]*)\)\)", rust)}
names = set(re.findall(r"\bMTL\w+\b", rust))
print("crate selectors", len(have))
for header in sorted(headers.glob("*.h")):
    text = re.sub(r"(?s)/\*.*?\*/|//[^\n]*", "", header.read_text(errors="ignore"))
    types = set(re.findall(r"@(?:interface|protocol)\s+(MTL\w+)\s*[<:]", text))
    types |= set(re.findall(r"NS_(?:ENUM|OPTIONS)\(\w+,\s*(MTL\w+)\)", text))
    gaps = sorted("TYPE " + t for t in types - names)
    for m in re.finditer(r"(?m)^\s*[-+]\s*\([^;{]*?;", text):
        d = re.sub(r"\b(?:API|NS|MTL)_\w+\s*\((?:[^()]|\([^()]*\))*\)", "", m[0])
        while (n := re.sub(r"\([^()]*\)", "", d)) != d:
            d = n
        parts = re.findall(r"(\w*)\s*:", d)
        words = re.findall(r"\w+", d)
        sel = "".join(p + ":" for p in parts) if parts else (words[0] if words else "")
        if sel and sel not in have:
            gaps.append(sel)
    if gaps:
        print(header.name, gaps)
