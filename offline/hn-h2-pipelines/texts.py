"""The files around compile_texts.zsh.

GAME is h1 or h2. Halo CE's shipped shaders come from `hn-h1-pipelines shipped`.

texts.py lay-out BUILD FOLDER GAME   writes the engine's shader sources and the texts to compile, prints one line per job
texts.py collect BUILD FOLDER GAME   compares the shipped variants, then puts every result beside its ask.json
"""

import hashlib
import json
import pathlib
import struct
import sys

# Family, stage and profile. The first and last variant of each are compared. Of 22 tried by hand on 25 December 2026, 19
# came out the same (15 the same file, 4 the same program). The other 3 have DEPTH_DOWNSAMPLE, whose shipped form was
# made from another edition of fill.psh than the one that comes with the game.
KNOWN = {"h2": [("common_pc_sm50_fill", 1, "vs_5_0", "fill.vsh"), ("common_pc_sm50_fill", 2, "ps_5_0", "fill.psh")]}
# Halo CE asks for `glt`, so that one is compared too. Halo 2 asks for it as well, but its comparison leaves it out.
KNOWN["h1"] = [*KNOWN["h2"], ("pc_sm50_glt", 1, "vs_5_0", "glt.vsh"), ("pc_sm50_glt", 2, "ps_5_0", "glt.psh")]
SHIPPED = {"h1": "h1-anniversary", "h2": "h2"}
FLAGS = "0x1002"  # what the engine passes
UNPROVEN = "DEPTH_DOWNSAMPLE"  # see above: made from the text we have, it would not be the shader that Windows gets


def refuse_unproven(key: str, profile: str, entry: str, macros: list[str]) -> None:
    """Stops at a variant of fill.psh that no comparison with the shipped shaders vouches for."""
    names = {m.split("=", 1)[0].split(" ", 1)[0] for m in macros}
    if (entry, profile) == ("fill", "ps_5_0") and UNPROVEN in names:
        raise SystemExit(f"{key}: fill.psh with {UNPROVEN} is not the text its shipped shaders were made from")


def known(build: pathlib.Path, game: str) -> list[tuple[str, str, str, str, list[str], str]]:
    """Name, profile, entry, source file, macros and shader of the shipped variants to compare with."""
    families = json.loads((build / SHIPPED[game] / "permutations.json").read_text())
    out = []
    for family, stage, profile, source in KNOWN[game]:
        f = families[family]
        keys = sorted(k for k in f["choices"] if bytes.fromhex(k)[0] == stage)
        for which, key in (("first", keys[0]), ("last", keys[-1])):
            macros = [f["defines"][n - 1] for n in bytes.fromhex(key)[1:]]
            entry = family.rsplit("_", 1)[1]
            out.append((f"known-{entry}-{profile}-{which}", profile, entry, source, macros, f["choices"][key]))
    return out


def sources(build: pathlib.Path, game: str) -> dict[str, bytes]:
    pack = (build / SHIPPED[game] / "sources.pack").read_bytes()
    out = {}
    for name, (at, size, digest) in json.loads((build / SHIPPED[game] / "sources.json").read_text()).items():
        data = pack[at : at + size]
        if hashlib.sha256(data).hexdigest() != digest:
            raise SystemExit(f"{name} is not what was read from the game")
        folder, _, base = name.rpartition("\\")
        if game == "h1" or folder.endswith("\\shaders"):
            out[base] = data
    return out


def lay_out(build: pathlib.Path, folder: pathlib.Path, game: str) -> None:
    files = sources(build, game)
    for name, data in files.items():
        (folder / name).write_bytes(data)
    for name, profile, entry, source, macros, _ in known(build, game):
        (folder / f"{name}.hlsl").write_bytes(files[source])
        print("\t".join([name, profile, entry, FLAGS, *macros]))
    for ask in sorted((build / "boot-h1-h2/texts" / game).glob("*/ask.json")):
        a, key = json.loads(ask.read_text()), ask.parent.name
        text = (ask.parent / "source.hlsl").read_bytes()
        if text not in files.values():
            raise SystemExit(f"{key}: not one of the engine's own shader files")
        if a["flags1"] != int(FLAGS, 16) or a["flags2"] != 0:
            raise SystemExit(f"{key}: flags {a['flags1']:#x} {a['flags2']:#x}")
        refuse_unproven(key, a["profile"], a["entry"], a["macros"])
        (folder / f"{key}.hlsl").write_bytes(text)
        print("\t".join([key, a["profile"], a["entry"], FLAGS, *a["macros"]]))


def tokens(code: bytes) -> bytes:
    """The shader's program, without the parts that only describe it."""
    count = struct.unpack_from("<I", code, 28)[0]
    for at in struct.unpack_from(f"<{count}I", code, 32):
        if code[at : at + 4] in (b"SHEX", b"SHDR"):
            return code[at + 8 : at + 8 + struct.unpack_from("<I", code, at + 4)[0]]
    raise SystemExit("a shader without a program")


def collect(build: pathlib.Path, folder: pathlib.Path, game: str) -> None:
    pack, at, shipped = (build / SHIPPED[game] / "shaders.pack").read_bytes(), 0, {}
    wanted = {shader: name for name, *_, shader in known(build, game)}
    while at < len(pack):
        size = struct.unpack_from("<I", pack, at)[0]
        code = pack[at + 4 : at + 4 + size]
        if (name := wanted.get(code[4:20].hex())) is not None:
            shipped[name] = code
        at += 4 + size
    for name in wanted.values():
        made = (folder / f"{name}.dxbc").read_bytes()
        same = "the same file" if made == shipped[name] else "the same program" if tokens(made) == tokens(shipped[name]) else None
        if not same:
            raise SystemExit(f"{name}: the compiler's answer is not the shipped shader")
        print(f"{name}: {same} as the shipped shader")
    done = 0
    for ask in sorted((build / "boot-h1-h2/texts" / game).glob("*/ask.json")):
        (ask.parent / "code.dxbc").write_bytes((folder / f"{ask.parent.name}.dxbc").read_bytes())
        done += 1
    print(f"{done} texts compiled")


if __name__ == "__main__":
    {"lay-out": lay_out, "collect": collect}[sys.argv[1]](pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3]), sys.argv[4])
