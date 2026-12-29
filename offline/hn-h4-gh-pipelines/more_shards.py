"""Splits what a list has and an archive has not into new shards, and writes the archive's manifest.

  more_shards.py split LIST.json ARCHIVE NEW GAME     writes NEW/shard-NN/pipelines.json, prints the folders
  more_shards.py manifest ARCHIVE GAME APP OS         writes ARCHIVE/manifest.json from its shards

Two entries are the same pipeline when they differ only in what hn-shaders' `canonical` drops; `key` does the same.
"""

import hashlib
import json
import pathlib
import sys
from typing import Any

MOST = 10_000  # one archive cannot hold more: docs/tried.md
NOT_THE_PIPELINE = {"rules", "tags", "fixed", "maps"}
STRIP_IS_LIST = {3: 2, 5: 4}
WHOLE = 0xFFFF_FFFF  # every sample, and Direct3D's "right behind the element before"
WIDENED_DEPTH = 45  # hn-shaders' depth.rs: only there it matters who works out the depth
# The size of a vertex element by its DXGI_FORMAT: hn-shaders' formats.rs, `attribute_format`.
BYTES = (
    dict.fromkeys((2, 3, 4), 16)
    | dict.fromkeys((6, 7, 8), 12)
    | dict.fromkeys((10, 11, 12, 13, 14, 16, 17, 18), 8)
    | dict.fromkeys((24, 25, 26, 28, 30, 31, 32, 34, 35, 36, 37, 38, 41, 42, 43, 87), 4)
    | dict.fromkeys((49, 50, 51, 52, 54, 56, 57, 58, 59), 2)
    | dict.fromkeys((61, 62, 63, 64), 1)
)


def layout(elements: list[dict[str, Any]]) -> list[dict[str, Any]]:
    end: dict[int, int] = {}
    out = []
    for e in elements:
        e = e | {"semantic": e["semantic"].upper(), "step_rate": e["step_rate"] if e["per_instance"] else 0}
        size = BYTES.get(e["format"])
        if size is not None and e["slot"] < 32:
            if e["offset"] == WHOLE:
                step = min(size, 4)
                e["offset"] = -(-end.get(e["slot"], 0) // step) * step
            end[e["slot"]] = min(e["offset"] + size, WHOLE)
        out.append(e)
    return out


def target(blend: dict[str, Any], i: int, form: int) -> dict[str, Any] | None:
    n = i if blend["independent"] else 0
    if not form or n >= len(blend["targets"]):
        return None
    t = blend["targets"][n]
    return t if t["enable"] else {"write_mask": t["write_mask"]}


def key(p: dict[str, Any]) -> str:
    if p["kind"] != "render":
        return p["cs"]
    blend = p["blend"]
    formats = list(p["rtv_formats"])
    while formats and not formats[-1]:
        formats.pop()
    samples = (1 << p["sample_count"]) - 1 & WHOLE
    rest = {k: v for k, v in p.items() if k not in NOT_THE_PIPELINE | {"blend"}}
    rest |= {
        "rtv_formats": formats,
        "topology": STRIP_IS_LIST.get(p["topology"], p["topology"]),
        "input_layout": layout(p["input_layout"]),
        "sample_mask": WHOLE if p["sample_mask"] & samples == samples else p["sample_mask"] & samples,
        "depth_output": (p.get("depth_output") or "metal") if p["dsv_format"] == WIDENED_DEPTH else None,
        "hs": p.get("hs"),
        "ds": p.get("ds"),
    }
    drawn = [target(blend, i, f) for i, f in enumerate(formats)]
    return json.dumps([rest, blend["alpha_to_coverage"], drawn], sort_keys=True)


def shaders(p: dict[str, Any]) -> tuple[str, str]:
    """Neighbours in the list share their shaders, so that a shader is kept in few shards."""
    return ("", p["cs"]) if p["kind"] != "render" else (p["ps"] or "", p["vs"])


def built_from(folder: pathlib.Path) -> pathlib.Path:
    """All that was asked for when this shard was made. `shorten.zsh` leaves out of `pipelines.json` what no draw can get."""
    asked = folder / "asked.json"
    return asked if asked.is_file() else folder / "pipelines.json"


def split(source: str, archive: str, new: str, game: str) -> None:
    shards = sorted(pathlib.Path(archive).glob("shard-??"))
    have, names = set(), 0
    for folder in shards:
        for p in json.loads(built_from(folder).read_text())["pipelines"]:
            have.add(key(p["desc"]))
            names = max(names, int(p["name"].rsplit("-", 1)[1]) + 1)
    more: list[dict[str, Any]] = []
    whole = json.loads(pathlib.Path(source).read_text())["pipelines"]
    for p in whole:
        if (k := key(p)) not in have:
            have.add(k)
            desc = {k: v for k, v in p.items() if k not in NOT_THE_PIPELINE}
            more.append({"name": f"{p['rules'][0]}-{names + len(more):05}", "desc": desc})
    more.sort(key=lambda p: shaders(p["desc"]))
    count = -(-len(more) // MOST)
    size = -(-len(more) // max(count, 1))
    for n in range(count):
        folder = pathlib.Path(new) / f"shard-{len(shards) + n:02}"
        folder.mkdir(parents=True)
        text = {"schema": 1, "source": f"{game}: added to {len(shards)} shards", "pipelines": more[n * size : (n + 1) * size]}
        (folder / "pipelines.json").write_text(json.dumps(text, separators=(",", ":")))
        print(folder)
    print(f"{len(whole)} listed, {len(more)} new in {count} shards", file=sys.stderr)


def manifest(archive: str, game: str, app: str, system: str) -> None:
    out = pathlib.Path(archive)
    shards = []
    total = 0
    for folder in sorted(out.glob("shard-??")):
        # The app loads what the manifest lists and nothing else. The list the shard was made from is not for the app: it is
        # large, and only the next `split` reads it. SHA256SUMS has its checksum.
        files = sorted(p for p in folder.rglob("*") if p.is_file() and p.name not in {"SHA256SUMS", "pipelines.json", "asked.json"})
        count = len(json.loads((folder / "pipelines.json").read_text())["pipelines"])
        total += count
        shards.append(
            {
                "dir": folder.name,
                "pipelines": count,
                "package": f"{game}.package",
                "sha256": {str(p.relative_to(folder)): hashlib.sha256(p.read_bytes()).hexdigest() for p in files},
            }
        )
    text = {"schema": 1, "game": game, "pipelines": total, "app": app, "os": system, "shards": shards}
    (out / "manifest.json").write_text(json.dumps(text, indent=1) + "\n")
    print(f"{total} pipelines in {len(shards)} shards")


if __name__ == "__main__":
    {"split": split, "manifest": manifest}[sys.argv[1]](*sys.argv[2:])
