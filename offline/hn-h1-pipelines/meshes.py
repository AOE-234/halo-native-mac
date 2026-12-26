"""python3 meshes.py HALO1: which meshes the Anniversary maps have, and the shader families of the textures on them.

It reads the packs only. `scene.rs` has the result as PACKED, LOOSE, ONE_TANGENT, BILLBOARD and PLAIN.
A pack is zlib blocks, then a directory. Geometry is a tree of (u16 tag, u32 end) records:
  155/156 texture names, f0 node, 12e node flags, f1 positions, 130 second stream (mask and stride), 104/10e texture used.
initial_ps has every texture's description, by CRC-32 of its name with .td behind it.
"""

import collections
import concurrent.futures
import itertools
import pathlib
import re
import struct
import sys
import zlib

MAPS = ["a10", "a30", "a50", "b30", "b40", "c10", "c20", "c40", "d20", "d40", "ui", "initial_tpls"]
FAMILIES = {"glt", "sfx", "tree", "item_highlight", "base", "water", "hologram", "terrain", "rain", "distort"}
NODES = (0xF0, 0x2E4, 0x3BF, 0x3C0, 0x107)


def files(path: pathlib.Path) -> list[tuple[int, bytes]]:
    data = path.read_bytes()
    (count,) = struct.unpack_from("<I", data)
    starts = [*struct.unpack_from(f"<{count}I", data, 4), len(data)]
    body = b"".join(zlib.decompress(data[a + 4 : b]) for a, b in itertools.pairwise(starts))
    found, p = [], 4
    for _ in range(struct.unpack_from("<I", body)[0]):
        at, size, name = struct.unpack_from("<III", body, p)
        p += 12 + name
        found.append((struct.unpack_from("<I", body, p)[0], body[at : at + size]))
        p += 12
    return found


def textures(root: pathlib.Path) -> dict[int, tuple[str, ...]]:
    """The families that each texture's description names."""
    ((_, data),) = files(root / "initial_ps.s3dpak")
    _, count, total = struct.unpack_from("<III", data)
    p, last, entries = 24, 0, []
    while len(entries) < count:
        key, size, name = struct.unpack_from("<III", data, p)
        if key < last:  # Two more numbers belong to the entry before.
            p += 8
            continue
        entries.append((key, size))
        last, p = key, p + 12 + name
    if p != len(data) - total or total != sum(size for _, size in entries):
        sys.exit("the texture descriptions are not where the header says")
    found = {}
    for key, size in entries:
        text = data[p : p + size].decode("latin1")
        names = set(re.findall(r"shaders\s+=\s+\{\s+(\w+)\s", text))
        names |= set(re.findall(r"\n\t\t\t(\w+)    =    \{", text)) & FAMILIES
        found[key] = tuple(sorted(names))
        p += size
    return found


def bits(data: bytes) -> set[int]:
    return {i for i in range(len(data) * 8) if data[i // 8] >> (i % 8) & 1}


def walk(data: bytes, p: int, end: int, names: list[bytes], node: dict, found: list) -> None:
    while p + 6 <= end:
        tag, after = struct.unpack_from("<HI", data, p)
        if not p + 6 <= after <= end:
            return
        p, part = after, data[p + 6 : after]
        if tag == 0x155:
            names += re.findall(rb"\x56\x01.{4}([^\0]+)\0", part, re.DOTALL)
        elif tag in NODES:
            inner = {} if tag == 0xF0 else node
            walk(data, after - len(part), after, names, inner, found)
        elif tag == 0x12E:
            node["flags"] = bits(part[2:])
        elif tag == 0xF1:
            node["positions"] = True
        elif tag == 0x115:
            node["billboard"] = b"billboard" in part.lower()
        elif tag == 0x130:
            count, width = struct.unpack_from("<IH", part)
            size = (width + 7) // 8
            node["mask"], stride = bits(part[6 : 6 + size]), part[6 + size]
            if len(part) != 7 + size + count * stride:
                sys.exit("a stream is not as long as its stride says")
        elif tag == 0x104:
            used = re.findall(rb"\x0e\x01.{4}(.{4})", part, re.DOTALL)
            node["used"] = {struct.unpack("<i", n)[0] for n in used}
    if "positions" in node and "mask" in node and "used" in node:
        found.append((node, names))


def one(root: pathlib.Path, name: str) -> collections.Counter:
    known, all_forms = textures(root), collections.Counter()
    for kind, data in files(root / f"{name}.s3dpak"):
        found: list = []
        if kind in (12, 16):
            walk(data, 0, len(data), [], {}, found)
        for node, names in found:
            mask, flags = node["mask"], node.get("flags", set())
            load = tuple(sum(i in mask for i in range(a, b)) for a, b in ((12, 17), (22, 25), (25, 30)))
            bones = "weights" if 13 in flags else "bones" if 12 in flags else "-"
            kind = "loose" if 10 in mask else "packed" if 30 in mask else "plain"
            form = (kind, load, bones, node.get("billboard", False))
            for i in node["used"]:
                if 0 <= i < len(names):
                    all_forms[known.get(zlib.crc32(names[i] + b".td"), ("?",)), form] += 1
    return all_forms


def main() -> None:
    root = pathlib.Path(sys.argv[1]) / "prebuild/paks"
    total: collections.Counter = collections.Counter()
    with concurrent.futures.ProcessPoolExecutor(5) as pool:
        for forms in pool.map(one, [root] * len(MAPS), MAPS):
            total.update(forms)
    for (families, form), count in sorted(total.items(), key=lambda e: (e[0][0], -e[1])):
        print(count, "+".join(families) or "none", *form)


if __name__ == "__main__":
    main()
