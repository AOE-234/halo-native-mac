"""Two things for the lobby, put beside the menu's other pictures. `bundle.zsh` runs this for every app it packs.

* The game's own symbols of the modes and the difficulties, from the collection's texture packs, sharp for a 4K television.
* A large soft picture, `wide-KEY`, of every map whose own large one has a plan printed on it: from its clean small one.


  uv run --no-project --with numpy==2.6.0 --with pillow==13.0.0 --with opencv-python-headless==5.1.0.95 \
      python tools/lobby-art/pictures.py COLLECTION Content.json ASSETS

It only reads COLLECTION. The pictures are the game's: they never go into git. It fails when a mode has no symbol.
"""

import json
import struct
import sys
from pathlib import Path

import cv2
import numpy as np
from PIL import Image

ICON = "CG_%sDEFINITIVEICON"
MODES = {
    "slayer": "SLAYER",
    "ctf": "CAPTURETHEFLAG",
    "koth": "KINGOFTHEHILL",
    "oddball": "ODDBALL",
    "assault": "ASSAULT",
    "juggernaut": "JUGGERNAUT",
    "race": "RACE",
    "rocket-race": "RACE",
    "territories": "TERRITORIES",
    "infection": "INFECTION",
    "flood": "FLOOD",
    "escalation": "ESCALATION",
    "grifball": "GRIFBALL",
    "ricochet": "RICOCHET",
    "halo-ball": "RICOCHET",
    "forge": "BASICEDITING",
    "vip": "VIP",
    "extraction": "EXTRACTION",
    "dominion": "DOMINION",
    "regicide": "REGICIDE",
    "invasion": "INVASION",
    "stockpile": "STOCKPILE",
    "headhunter": "HEADHUNTER",
    "firefight": "FIREFIGHT",
    "action-sack": "INSANE",
}
# Name in the menu: the pack and the name there.
SYMBOLS = {f"mode-{k}": ("mainmenu", ICON % v) for k, v in MODES.items()}
SYMBOLS["mode-campaign"] = ("mainmenu", "CAREERCAMPAIGN")
SYMBOLS["mode-spartan-ops"] = ("mainmenuandcampaign", "SPARTANOPS")
for level, word in enumerate(("EASY", "NORMAL", "HEROIC", "LEGENDARY")):
    SYMBOLS[f"difficulty-{level}"] = ("mainmenuandcampaign", "DIFFICULTYLARGE" + word)


def records(folder: Path, pack: str) -> dict[str, tuple[int, int, int, int, int]]:
    """Every picture of a pack by its short name: format, width, height, place and length."""
    found = {}
    data = (folder / f"{pack}texturepack.perm.bin").read_bytes()
    for at in range(0, len(data), 480):
        meta = data[at : at + 480]
        if struct.unpack_from("<II", meta) != (0xCDBFA090, 464):
            raise ValueError(f"{pack}: not a list of pictures")
        name = meta[0x44:0x68].split(b"\0")[0].decode("latin1")
        kind = struct.unpack_from("<I", meta, 0x6C)[0]
        width, height = struct.unpack_from("<HH", meta, 0x74)
        length, _, place = struct.unpack_from("<III", meta, 0x88)
        found[name] = (kind, width, height, place, length)
    return found


def alpha(kind: int, width: int, height: int, raw: bytes) -> np.ndarray:
    """How solid each dot is, 0 to 1. The colour is the menu's own."""
    if kind not in (2, 3) or len(raw) != width * height:
        raise ValueError(f"a picture of kind {kind} without its own alpha")
    blocks = np.frombuffer(raw, np.uint8).reshape(-1, 16)[:, :8].astype(np.uint64)
    bits = np.zeros(len(blocks), np.uint64)
    if kind == 2:
        for n in range(8):
            bits |= blocks[:, n] << np.uint64(8 * n)
        steps = np.arange(16, dtype=np.uint64) * np.uint64(4)
        dots = ((bits[:, None] >> steps) & np.uint64(15)).astype(np.float32) / 15
    else:
        for n in range(6):
            bits |= blocks[:, n + 2] << np.uint64(8 * n)
        steps = np.arange(16, dtype=np.uint64) * np.uint64(3)
        which = ((bits[:, None] >> steps) & np.uint64(7)).astype(np.intp)
        low, high = blocks[:, 0].astype(np.float32), blocks[:, 1].astype(np.float32)
        seven = np.stack(
            [low, high] + [(low * (7 - i) + high * i) / 7 for i in range(1, 7)], 1
        )
        five = np.stack(
            [low, high]
            + [(low * (5 - i) + high * i) / 5 for i in range(1, 5)]
            + [0 * low, 0 * low + 255],
            1,
        )
        table = np.where((low > high)[:, None], seven, five)
        dots = np.take_along_axis(table, which, 1) / 255
    grid = dots.reshape(height // 4, width // 4, 4, 4)
    return grid.transpose(0, 2, 1, 3).reshape(height, width).astype(np.float32)


def sharp(a: np.ndarray, size: int = 640) -> Image.Image:
    """Large, with clean lines: a thin line stays solid, and what is faint between the lines stays faint."""
    ys, xs = np.where(a > 0.08)
    a = np.pad(a[ys.min() : ys.max() + 1, xs.min() : xs.max() + 1], 4)
    k = max(2, round(size / max(a.shape)))
    up = cv2.resize(a, (a.shape[1] * k, a.shape[0] * k), interpolation=cv2.INTER_CUBIC)
    up = cv2.GaussianBlur(up, (0, 0), k * 0.42)
    lines = np.clip((up - 0.52) * k * 0.55 + 0.5, 0, 1)
    ground = np.clip((up - 0.10) * k * 0.9 + 0.5, 0, 1)
    ground *= np.clip((up - 0.05) / 0.03, 0, 1)
    dots = np.full((*up.shape, 4), 255, np.uint8)
    dots[..., 3] = (np.clip(np.maximum(lines, ground * 0.2), 0, 1) * 255).astype(
        np.uint8
    )
    return Image.fromarray(dots)


def soft(small: Image.Image) -> Image.Image:
    """The middle of a wide strip as large as a screen. Soft instead of with the steps of its few dots."""
    dots = np.asarray(small.convert("RGB"))
    high, wide = dots.shape[:2]
    # The frame and the cut corner of the strip are outside.
    dots = dots[3 : high - 3]
    keep = round((high - 6) * 16 / 9)
    left = (wide - keep) // 2
    dots = cv2.bilateralFilter(dots[:, left : left + keep].copy(), 5, 14, 1.6)
    large = cv2.resize(dots, (1920, 1080), interpolation=cv2.INTER_CUBIC)
    return Image.fromarray(cv2.GaussianBlur(large, (0, 0), 1.9))


def main() -> None:
    collection, content, assets = map(Path, sys.argv[1:4])
    games = json.loads(content.read_bytes())["games"]
    wanted = {f"mode-{mode['id']}" for game in games for mode in game["modes"]}
    if missing := wanted - SYMBOLS.keys():
        raise SystemExit(f"modes without a symbol: {sorted(missing)}")
    folder = collection / "Data/UI/texturepacks"
    packs = {pack: records(folder, pack) for pack in {p for p, _ in SYMBOLS.values()}}
    index = assets / "art.json"
    names = {key: file for key, file in json.loads(index.read_bytes()).items() if not key.startswith("diagram-")}
    for key, (pack, name) in SYMBOLS.items():
        kind, width, height, place, length = packs[pack][name]
        with (folder / f"{pack}texturepack.temp.bin").open("rb") as pixels:
            pixels.seek(place)
            raw = pixels.read(length)
        sharp(alpha(kind, width, height, raw)).save(assets / f"{key}.png")
        names[key] = f"{key}.png"
    maps = 0
    for key, file in list(names.items()):
        if not key.startswith("map-"):
            continue
        with Image.open(assets / file) as small:
            if small.width <= 2 * small.height:
                continue
            soft(small).save(assets / f"wide-{key}.jpg", quality=88)
        names[f"wide-{key}"] = f"wide-{key}.jpg"
        maps += 1
    # A new file in its place: the old one may be shared with the folder it was copied from.
    part = index.with_suffix(".part")
    part.write_text(json.dumps(names))
    part.replace(index)
    print(f"{len(SYMBOLS)} symbols, {maps} maps")


main()
