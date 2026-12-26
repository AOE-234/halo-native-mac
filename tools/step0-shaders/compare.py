# /// script
# requires-python = "==3.13.*"
# dependencies = ["flip-evaluator==1.7", "numpy==2.3.5", "pillow==12.0.0"]
# ///
"""Score our repeated draws against Job 3's captured ones.

  uv run compare.py CAPTURES_DIR REPLAY_DIR OUT_DIR [--only-pictures DRAW,DRAW]

Reads the reference straight from the captures, not from anything our renderer
wrote about them. For every target of every draw: how many pixels differ, by how
much, and FLIP (NVIDIA's own build) of the visible part. "Touched" pixels are
those the original or our draw changed; a small draw in a big target would
otherwise look perfect whatever it did. "Nothing" is FLIP of the target as it
was before the draw: the score of a renderer that draws nothing at all.

FLIP needs pictures, so depth is stretched from the reference's lowest to its
highest value, stencil is shown as grey, and float colour is divided by the
reference's largest value and gamma encoded.
"""

import json
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
from flip_evaluator import evaluate
from PIL import Image, ImageDraw

DEPTH32, DEPTH24 = 20, 45
SIZES = {10: 8, 24: 4, 28: 4, 29: 4, 34: 4, DEPTH32: 8, DEPTH24: 4}
D24 = 0xFFFFFF


def captured(folder: Path, res: dict, dxgi: int, name: str) -> np.ndarray:
    """One captured target as rows of pixels, unused bytes left out."""
    part = res["parts"][0]
    raw = np.frombuffer((folder / f"blobs/{part['blob']}.bin").read_bytes(), np.uint8)
    w, h = res["width"], res["height"]
    raw = raw.reshape(h, part["row_pitch"])[:, : w * SIZES[dxgi]]
    if dxgi == DEPTH32:
        px = raw.reshape(h, w, 8)
        return px[..., 4].copy() if name == "stencil" else px[..., :4].copy().view("<f4")[..., 0]
    if dxgi == DEPTH24:
        px = raw.copy().view("<u4")
        return (px >> 24).astype(np.uint8) if name == "stencil" else px & D24
    return unpack(raw.tobytes(), w, h, dxgi)


def unpack(raw: bytes, w: int, h: int, dxgi: int) -> np.ndarray:
    if dxgi in (28, 29):
        return np.frombuffer(raw, np.uint8).reshape(h, w, 4)
    if dxgi == 24:
        v = np.frombuffer(raw, "<u4").reshape(h, w)
        return np.stack([v & 1023, v >> 10 & 1023, v >> 20 & 1023, v >> 30], -1)
    if dxgi in (10, 34):
        return np.frombuffer(raw, "<f2").reshape(h, w, -1)
    raise ValueError(f"no reader for format {dxgi}")


def ours(path: Path, t: dict) -> np.ndarray:
    raw, w, h = path.read_bytes(), t["width"], t["height"]
    if t["name"] == "stencil":
        return np.frombuffer(raw, np.uint8).reshape(h, w)
    if t["name"] == "depth":
        d = np.frombuffer(raw, "<f4").reshape(h, w)
        if t["format"] == DEPTH24:
            # today's app cuts the fraction off when it reads 24 bits back (DXMT, cs_copy_to_buffer_d24s8)
            return (D24 * np.clip(d, 0, 1).astype("f8")).astype("<u4")
        return d
    return unpack(raw, w, h, t["format"])


def picture(a: np.ndarray, ref: np.ndarray, t: dict) -> np.ndarray:
    """What FLIP and people look at: h x w x 3 between 0 and 1, sRGB."""
    if t["name"] == "stencil":
        grey = a.astype("f4") / 255
    elif t["name"] == "depth":
        lo, hi = float(ref.min()), float(ref.max())
        grey = np.clip((a.astype("f8") - lo) / ((hi - lo) or 1), 0, 1).astype("f4")
    elif t["format"] in (10, 34):
        rgb = np.zeros((*a.shape[:2], 3), "f4")
        used = min(3, a.shape[2])
        top = max(1.0, float(np.nan_to_num(ref[..., :used].astype("f4")).max()))
        rgb[..., :used] = np.clip(np.nan_to_num(a[..., :used].astype("f4")) / top, 0, 1)
        return rgb ** (1 / 2.2)
    else:
        return a[..., :3].astype("f4") / (1023 if t["format"] == 24 else 255)
    return np.repeat(grey[..., None], 3, -1)


def flip(ref: np.ndarray, test: np.ndarray, magma: bool = False):
    # Contiguous copies: the library reads the memory as it lies.
    a, b = (np.ascontiguousarray(x, "f4") for x in (ref, test))
    error, mean, _ = evaluate(a, b, "LDR", applyMagma=magma)
    return np.asarray(error), float(mean)


def differs(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    d = a != b
    if a.dtype.kind == "f":
        d &= ~(np.isnan(a) & np.isnan(b))
    return d.any(-1) if d.ndim == 3 else d


def score(before: np.ndarray, after: np.ndarray, got: np.ndarray, t: dict) -> dict:
    wrong = differs(after, got)
    touched = differs(before, after) | differs(before, got)
    unit = {24: 1023, 28: 255, 29: 255, DEPTH24: D24}.get(t["format"], 1)
    unit = 255 if t["name"] == "stencil" else unit
    gap = np.abs(after.astype("f8") - got.astype("f8")) / unit
    gap = np.nan_to_num(gap, nan=1e9 if wrong.any() else 0)
    row = {
        "target": t["name"],
        "format": t["format"],
        "pixels": int(wrong.size),
        "touched": int(touched.sum()),
        "changed_by_original": int(differs(before, after).sum()),
        "wrong": int(wrong.sum()),
        "mean_gap": float(gap.mean()),
        "max_gap": float(gap.max()),
        "flip": 0.0,
        "flip_touched": 0.0,
        "flip_nothing": 0.0,
    }
    ref = picture(after, after, t)
    if wrong.any():
        error, row["flip"] = flip(ref, picture(got, after, t))
        row["flip_touched"] = float(error.reshape(wrong.shape)[touched].mean())
    if row["changed_by_original"]:
        row["flip_nothing"] = flip(ref, picture(before, after, t))[1]
    return row


def arrays(root: Path, replay: Path, draw: dict, sample: dict, t: dict):
    folder = root / draw["draw"].split("/")[0]
    slot = t["name"].removeprefix("color")
    pick = [(sample[k]["color"][int(slot)] if slot.isdigit() else sample[k]["depth"]) for k in ("before", "after")]
    before, after = (captured(folder, r, t["format"], t["name"]) for r in pick)
    return before, after, ours(replay / f"blobs/{t['ours']}.bin", t)


def judge(job: tuple) -> dict:
    root, replay, draw, sample = job
    rows = [score(*arrays(root, replay, draw, sample, t), t) for t in draw["targets"]]
    # The recorder's "changed" flag must mean what it says, or a pass proves nothing.
    moved = any(r["changed_by_original"] for r in rows)
    return {
        "draw": draw["draw"],
        "pipeline": draw["pipeline"],
        "changed": draw["changed"],
        "moved": moved,
        "wrong": sum(r["wrong"] for r in rows),
        "flip": max((r["flip"] for r in rows), default=0.0),
        "flip_touched": max((r["flip_touched"] for r in rows), default=0.0),
        "flip_nothing": max((r["flip_nothing"] for r in rows), default=0.0),
        "targets": rows,
    }


def panel(job: tuple, target: str, file: Path, title: str) -> None:
    """Before | original after | ours | FLIP map."""
    root, replay, draw, sample = job
    t = next(t for t in draw["targets"] if t["name"] == target)
    before, after, got = arrays(root, replay, draw, sample, t)
    shots = [picture(a, after, t) for a in (before, after, got)]
    error, mean = flip(shots[1], shots[2], magma=True)
    shots.append(error.reshape(shots[1].shape))
    names = ["before the draw", "original, after", "ours, after", f"FLIP map, mean {mean:.6f}"]
    scale = max(1, 480 // t["width"])
    w, h = t["width"] * scale, t["height"] * scale
    sheet = Image.new("RGB", (w * 2 + 12, (h + 26) * 2 + 26), (24, 24, 24))
    pen = ImageDraw.Draw(sheet)
    pen.text((6, 6), title, fill=(255, 255, 255))
    for i, (shot, name) in enumerate(zip(shots, names, strict=True)):
        x, y = (i % 2) * (w + 12), 26 + (i // 2) * (h + 26)
        img = Image.fromarray((np.clip(shot, 0, 1) * 255 + 0.5).astype(np.uint8))
        pen.text((x + 6, y + 6), name, fill=(200, 200, 200))
        sheet.paste(img.resize((w, h), Image.Resampling.NEAREST), (x, y + 26))
    sheet.save(file)


def main() -> None:
    args = sys.argv[1:]
    asked = args.pop(args.index("--only-pictures") + 1).split(",") if "--only-pictures" in args else []
    root, replay, out = (Path(a) for a in args[:3])
    out.mkdir(parents=True, exist_ok=True)
    draws = json.loads((replay / "draws.json").read_text())["draws"]
    samples = {}
    for name in {d["draw"].split("/")[0] for d in draws}:
        for n, s in enumerate(json.loads((root / name / "samples.json").read_text())):
            samples[f"{name}/{n}"] = {"before": s["before"], "after": s["after"]}
    jobs = {d["draw"]: (root, replay, d, samples[d["draw"]]) for d in draws if not d["failed"]}

    def show(name: str, label: str) -> None:
        row = next(r for r in results if r["draw"] == name)
        # the target with the most wrong, or else the most changed, colour first
        key = [(t["flip"], t["target"].startswith("color"), t["flip_nothing"]) for t in row["targets"]]
        t = row["targets"][key.index(max(key))]
        title = f"{label}: {name}, {row['pipeline']}, {t['target']}, {t['wrong']} of {t['touched']} touched pixels differ"
        file = out / f"{label}-{name.replace('/', '-')}-{t['target']}.png"
        panel(jobs[name], t["target"], file, title)
        print(f"  {file}")

    if asked:
        results = [judge(jobs[n]) for n in asked]
        for n in asked:
            show(n, "picked")
        return
    with ProcessPoolExecutor(8) as pool:
        results = list(pool.map(judge, jobs.values(), chunksize=4))
    (out / "scores.json").write_text(json.dumps(results, indent=1))
    moved = [r for r in results if r["moved"]]
    ranked = sorted(moved, key=lambda r: (r["flip"], r["wrong"], -r["flip_nothing"]))
    print(f"draws compared: {len(results)} of {len(draws)}; {len(moved)} really change a target")
    print(f"flag and pixels disagree about that: {sum(r['moved'] != r['changed'] for r in results)}")
    for label, some in (("changing", moved), ("not changing", [r for r in results if not r["moved"]])):
        exact = sum(r["wrong"] == 0 for r in some)
        print(f"{label}: {exact} of {len(some)} have every pixel of every target equal")
    if ranked:
        flips = np.array([r["flip"] for r in moved])
        print(f"FLIP, worst target of each: mean {flips.mean():.8f}, median {np.median(flips):.8f}, worst {flips.max():.8f}")
        nothing = np.array([r["flip_nothing"] for r in moved])
        print(f"the same for a renderer that draws nothing: mean {nothing.mean():.4f}, median {np.median(nothing):.4f}, worst {nothing.max():.4f}")
        print(f"FLIP over touched pixels only, worst {max(r['flip_touched'] for r in moved):.8f}")
    for r in sorted(results, key=lambda r: -r["wrong"]):
        for t in r["targets"]:
            if t["wrong"]:
                print(
                    f"  {r['draw']} {r['pipeline']} {t['target']}: {t['wrong']} of {t['touched']} touched pixels differ"
                    f" ({t['pixels']} in all), mean gap {t['mean_gap']:.3g}, largest {t['max_gap']:.3g}, FLIP {t['flip']:.6f}"
                )
    print("pictures:")
    if ranked:
        for label, r in (("best", ranked[0]), ("median", ranked[len(ranked) // 2]), ("worst", ranked[-1])):
            show(r["draw"], label)


if __name__ == "__main__":
    main()
