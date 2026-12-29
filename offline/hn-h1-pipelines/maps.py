"""python3 maps.py HALO1 PERMUTATIONS.json TEXTS FOUND.tsv LIST.json...: what the maps of Halo CE have that the list lacks.

It reads the packs itself and knows nothing of the rules in `scene.rs`, so a rule that is wrong cannot hide here:
  meshes     every piece of every map, with the shader family of the material on it. Where a listed pipeline of the
             family reads something, one has to read it at the place where this mesh has it.
  materials  the switches that the engine makes of a `glt` material near by (25a6c0). They have to be in the shader cache
             or in TEXTS, the folder of the texts that are compiled ahead.
FOUND.tsv is for `checks/left-out.py`. Not looked at: materials with a second layer beside the light map, and far ones.
One pack at a time, below 1 GB of memory.
"""

import collections
import json
import pathlib
import re
import struct
import sys
import zlib

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from meshes import MAPS, bits, files

NODES = (0xF0, 0x2E4, 0x3BF)
Place = tuple[str, int, int, int]


def records(data: bytes, p: int, end: int, base: int = 0):
    """(u16 tag, u32 end) records; `base` is where `data` begins in the file that the ends count in."""
    while p + 6 <= end:
        tag, after = struct.unpack_from("<HI", data, p)
        after -= base
        if not p + 6 <= after <= end:
            sys.exit(f"a record {tag:#x} does not fit")
        yield tag, p + 6, after
        p = after


def descriptions(root: pathlib.Path) -> dict[int, str]:
    """The text files of initial_ps by the CRC-32 of their names."""
    ((_, data),) = files(root / "initial_ps.s3dpak")
    _, count, total = struct.unpack_from("<III", data)
    if not 0 < count < 200_000:
        sys.exit(f"{count} text files")
    p, last, entries = 24, 0, []
    while len(entries) < count:
        key, size, name = struct.unpack_from("<III", data, p)
        if key < last:  # Two more numbers belong to the entry before.
            p += 8
            continue
        entries.append((key, size))
        last, p = key, p + 12 + name
    if p != len(data) - total or total != sum(size for _, size in entries):
        sys.exit("the text files are not where the header says")
    found = {}
    for key, size in entries:
        found[key] = data[p : p + size].decode("latin1")
        p += size
    return found


def parse(text: str) -> dict:
    """The engine's own notation: NAME = VALUE, with {} and []."""
    text = re.sub(r"//[^\n]*", "", text.replace("\0", ""))
    words = iter(re.findall(r'"[^"]*"|[{}\[\]=,]|[^\s{}\[\]=,"]+', text))

    def value(word: str):
        if word == "{":
            return inner()
        if word == "[":
            return [value(w) for w in iter(lambda: next(words, "]"), "]") if w != ","]
        return word.strip('"')

    def inner() -> dict:
        found: dict = {}
        name = None
        for word in words:
            if word == "}":
                break
            if word == "=" and name is not None:
                found[name] = value(next(words, ""))
                name = None
            elif word == "{" and name is not None:
                found[name] = inner()
                name = None
            elif word not in (",", "="):
                name = word.strip('"')
        return found

    return inner()


def merged(under: dict, over: dict) -> dict:
    both = dict(under)
    for k, v in over.items():
        old = both.get(k)
        both[k] = merged(old, v) if isinstance(v, dict) and isinstance(old, dict) else v
    return both


class Texts:
    def __init__(self, root: pathlib.Path):
        self.all = descriptions(root)
        self.read: dict[str, dict | None] = {}

    def file(self, name: str) -> dict | None:
        if name not in self.read:
            text = self.all.get(zlib.crc32(name.encode()))
            self.read[name] = None if text is None else parse(text)
        return self.read[name]

    def usage(self, picture: str) -> set[str] | None:
        text = self.file(picture + ".td")
        return None if text is None else set(text.get("usage", "").split("+"))

    def material(self, picture: str, name: str) -> dict | None:
        found = (self.file(picture + ".td") or {}).get("materials", {}).get(name)
        if not isinstance(found, dict):
            return None
        return merged(self.file(f"mtl_template_{found.get('preset', 'default')}.td") or {}, found)

    def glt(self, picture: str, material: dict, light: str) -> frozenset[str]:
        """The switches of the pixel shader near by, as 25a6c0 makes them."""
        preset = self.file("glt_sdr_preset_default.sd") or {}
        own = material["shaders"]["glt"]
        if own.get("preset", "default") != "default":
            preset = merged(preset, self.file(f"glt_sdr_preset_{own['preset']}.sd") or {})
        m = merged(preset, own)
        pictures, usage = m.get("tex", {}), self.usage(picture) or set()

        def beside(key: str, end: str) -> set[str]:
            return self.usage(pictures.get(key) or picture + end) or set()

        def number(x) -> float:
            try:
                return float(x)
            except (TypeError, ValueError):
                return 0.0

        def yes(x) -> bool:
            return str(x).lower() in ("true", "1", "yes")

        shine, edge, mirror, blend = m["specular"], m["fresnel"], m["reflection"], m["blendMode"]
        height, cube = beside("heightDetMask", "_hdetm"), self.usage(pictures.get("refCube") or "")
        reflects = number(mirror["intensity"]) > 0 and (mirror.get("source") != "custom" or cube is not None)
        fresnel = number(edge["intensity"]) > 0
        deep = number(m["parallax"]["scale"]) > 0.001 and yes(m["parallax"].get("shadow"))
        fine = pictures.get("detailDiffuse")
        fine = bool(fine) and self.usage(fine) is not None
        switches = {
            "GLT_LM_SOURCE_VERTEX": light == "vert",
            "GLT_LM_SOURCE_TEX": light == "tex",
            "GLT_DIFFUSE_LAMBERT": m["diffuse"]["model"] == "lambert",
            "GLT_DIFFUSE_MINHAERT": m["diffuse"]["model"] == "minnaert",
            "GLT_SPECULAR_PHONG": shine.get("model") == "phong",
            "GLT_SPECULAR_ANISO": shine.get("model") == "aniso",
            "GLT_SPECULAR_GLOSS_MAP": "MSCG" not in usage and "MSP" in beside("spec", "_spec"),
            "GLT_SPECULAR_FADE_ALPHA": yes(shine.get("fadeAlpha")),
            "GLT_SPECULAR_COLOR_IN_DIFFUSE_ALPHA": "MSCG" in usage,
            "GLT_SPECULAR_USE_DIFFUSE_COLOR": yes(shine.get("useDiffuseColor")),
            "GLT_PARALLAX_SHADOW": "MH" in height and deep,
            "GLT_FRESNEL": fresnel,
            "GLT_FRESNEL_INVERTED": fresnel and yes(edge.get("inverted")),
            "GLT_REFLECTION_PIXEL": reflects,
            "GLT_REFLECTION_FADE_ALPHA": reflects and yes(mirror.get("fadeAlpha")),
            "GLT_REFLECTION_HDR": reflects and "HDR" in (cube or ()),
            "GLT_DETAIL_NM": self.usage(pictures.get("det") or picture + "_det") is not None,
            "GLT_MASK_DETAIL": "MDTM" in height,
            "GLT_MASK_HEIGHT": "MH" in height,
            "GLT_MASK_BR_AMB_REF_FRE": self.usage(pictures.get("brightRefMask") or picture + "_br") is not None,
            "GLT_MASK_MP": "MPM" in beside("mpMask", "_mp"),
            "GLT_FINAL_COMBINER_" + m["finalCombiner"].split("_")[1]: True,
            "GLT_BLEND_ADD": blend == "add",
            "GLT_ALPHA_BLEND": blend in ("add", "blend"),
            "COMMON_ALPHA_KILL": "MAK" in usage and blend == "none",
            "GLT_ADD_FAKE_LIGHT": number(m.get("fakeLight", {}).get("intensity")) > 0,
            "GLT_FOG_USE_MASK": blend not in ("add", "blend") or yes(m.get("takeFogFromBackground")),
            "GLT_LAYER0_DIF_DETAIL": fine,
            "GLT_LAYER0_DIF_DETAIL_USE_MASK": fine and yes(m["detailDiffuse"].get("useDetailMask")),
        }
        return frozenset(name for name, on in switches.items() if on)


def pieces(data: bytes):
    """Every node with a mesh: the places of its streams, and for each part the layers as (picture, words)."""
    names: list[str] = []
    nodes: list[dict] = []

    def walk(p: int, end: int, node: dict) -> None:
        for tag, a, z in records(data, p, end):
            if tag == 0x155:
                named = re.findall(rb"\x56\x01.{4}([^\0]+)\0", data[a:z], re.DOTALL)
                names.extend(n.decode("latin1") for n in named)
            elif tag in NODES:
                inner = node
                if tag == 0xF0:
                    inner = {}
                    nodes.append(inner)
                walk(a, z, inner)
            elif tag == 0x3B9:
                text = data.index(b"\0", a) + 1
                (node["number"],) = struct.unpack_from("<H", data, text)
            elif tag == 0x12E:
                node["flags"] = bits(data[a + 2 : z])
            elif tag == 0x130:
                (width,) = struct.unpack_from("<H", data, a + 4)
                node["mask"] = bits(data[a + 6 : a + 6 + (width + 7) // 8])
            elif tag == 0x129:
                (node["shares"],) = struct.unpack_from("<H", data, a)
            elif tag == 0x107:
                node["parts"] = [(b, y) for t, b, y in records(data, a, z) if t == 0x104]

    walk(0, len(data), {})
    owners: dict[int, dict] = {}
    for node in nodes:
        if "number" in node:
            owners.setdefault(node["number"], node)
    for node in nodes:
        # Nearly all level geometry shares the streams of another node.
        streams = node if "mask" in node or "shares" not in node else owners.get(node["shares"])
        for a, z in node.get("parts", []):
            if streams is None:
                sys.exit("a mesh shares the streams of a node that is not there")
            if "mask" not in streams:
                continue  # Only positions: for shadows and collisions.
            flags = streams.get("flags", set()) | node.get("flags", set())
            yield places(streams["mask"], flags), [list(part(data, names, *p)) for p in drawn(data, a, z)]


def drawn(data: bytes, a: int, z: int):
    return [(u, v) for tag, u, v in records(data, a + 4, z) if tag == 0x10B]


def part(data: bytes, names: list[str], a: int, z: int):
    picture, words = None, ""
    for tag, u, v in records(data, a + 4, z):
        if tag == 0x10E:
            if picture is not None:
                yield picture, words
            (i,) = struct.unpack_from("<i", data, u)
            picture, words = names[i] if 0 <= i < len(names) else str(i), ""
        elif tag == 0x1BA:
            words += data[u:v].decode("latin1")
    if picture is not None:
        yield picture, words


def places(mask: set[int], flags: set[int]) -> tuple[Place, ...]:
    """What the engine makes of a mesh (22fb30): name, format, slot, offset."""
    loose, packed = 10 in mask, 30 in mask
    plain = not loose and not packed
    all_places = [("POSITION0", 6 if loose else 14, 0, 0)]
    slot = 1
    for name, form, there in (("BLENDWEIGHT0", 28, 13 in flags), ("BLENDINDICES0", 30, flags & {12, 13})):
        if there:
            all_places.append((name, form, slot, 0))
            slot += 1
    at = 4 if loose else 0
    sizes = {2: 16, 16: 8}
    for name, first, end, form in (
        ("TANGENT", 12, 17, 2 if plain else 28),
        ("COLOR", 22, 25, 28),
        ("TEXCOORD", 25, 30, 16 if plain else 37),
    ):
        for i in range(sum(b in mask for b in range(first, end))):
            all_places.append((f"{name}{i}", form, slot, at))
            at += sizes.get(form, 4)
    return tuple(all_places)


def listed(paths: list[str], families: dict[str, set[str]]) -> dict[tuple, set[Place]]:
    """By family and kind of mesh (position, weights, bones): where the listed pipelines read what."""
    found: dict[tuple, set[Place]] = collections.defaultdict(set)
    for path in paths:
        for one in json.loads(pathlib.Path(path).read_bytes())["pipelines"]:
            d = one["desc"]
            if "vs" not in d or d["vs"] not in families:
                continue
            layout = {(f"{e['semantic'].upper()}{e['index']}", e["format"], e["slot"], e["offset"]) for e in d["input_layout"]}
            for family in families[d["vs"]]:
                found[(family, *kind(layout))] |= layout
    return found


def kind(layout) -> tuple:
    names = {p[0]: p[1] for p in layout}
    return names.get("POSITION0"), "BLENDWEIGHT0" in names, "BLENDINDICES0" in names


def main() -> None:
    root, permutations, texts, out = map(pathlib.Path, sys.argv[1:5])
    root /= "prebuild/paks"
    families: dict[str, set[str]] = collections.defaultdict(set)
    compiled: set[frozenset[str]] = set()
    fixed = {"_AP_PC", "_API_DX11", "_Z_SAMPLING_FLOAT", "_DXN_COMPRESSION", "APPLY_HDR"}
    for name, family in json.loads(permutations.read_bytes()).items():
        short = name.removeprefix("common_").removeprefix("pc_sm50_")
        for key, shader in family["choices"].items():
            stage, *on = bytes.fromhex(key)
            if stage == 1:
                families[shader].add(short)
            elif stage == 2 and short == "glt":
                compiled.add(frozenset(family["defines"][i - 1] for i in on) - fixed)
    for path in texts.glob("*/ask.json"):
        ask = json.loads(path.read_bytes())
        if ask["entry"] == "glt" and ask["profile"] == "ps_5_0" and (path.parent / "code.dxbc").exists():
            compiled.add(frozenset(ask["macros"]) - fixed)
    lists = listed(sys.argv[5:], families)
    known = Texts(root)
    meshes: collections.Counter = collections.Counter()
    materials: set[tuple[str, str, str]] = set()
    for name in MAPS:
        for sort, data in files(root / f"{name}.s3dpak"):
            if sort not in (12, 16):
                continue
            for form, parts in pieces(data):
                for layers in filter(None, parts):
                    (picture, words), *more = layers
                    chosen = re.search(r'mtlName\s*=\s*"([^"]*)"', words)
                    material = (chosen and chosen[1]) or "default"
                    meshes[picture, material, form] += 1
                    if not any('"lm"' in w for _, w in layers):
                        light = "" if not more else "vert" if '"vert"' in more[0][1] else "tex"
                        materials.add((picture, material, light))
    left_out: collections.Counter = collections.Counter()
    where: dict[str, str] = {}
    for (picture, material, form), n in meshes.items():
        described = known.material(picture, material)
        if described is None:
            left_out["mesh parts whose material has no description"] += n
            continue
        for family in described.get("shaders", {}):
            here = lists.get((family, *kind(form)), set())
            read = {p[0] for p in here}
            gaps = [p for p in form if p[0] in read and p not in here]
            if not here:
                left_out[f"{family}: mesh parts of a kind that no pipeline of the family reads"] += n
            for place, format_, slot, at in gaps:
                why = f"{family}: {place}:{format_}@{slot}+{at} in mesh parts, read by no listed pipeline"
                left_out[why] += n
                where.setdefault(why, picture)
    for picture, name, light in materials:
        material = known.material(picture, name)
        if material is None or not isinstance(material.get("shaders", {}).get("glt"), dict):
            continue
        on = known.glt(picture, material, light)
        if on not in compiled and on | {"GLT_USE_VERTEX_COLOR"} not in compiled:
            why = f"glt: {picture} {name} {light or 'no light map'}: its shader is neither in the cache nor among the texts"
            left_out[why] += 1
            where[why] = " ".join(sorted(on))
    print(f"{sum(meshes.values())} mesh parts, {len(meshes)} different; {len(materials)} materials with a simple list of layers")
    for why, n in sorted(left_out.items()):
        print(f"  {n:6} {why}" + (f" ({where[why]})" if why in where else ""))
    left_out["glt: materials with more layers, not looked at"] = sum(
        1 for _ in {(p, m) for (p, m, _) in meshes} - {(p, m) for (p, m, _) in materials}
    )
    out.write_text("".join(f"{n}\t{why}\n" for why, n in sorted(left_out.items()) if n))


if __name__ == "__main__":
    main()
