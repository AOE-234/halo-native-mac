#!/usr/bin/env python3
"""Turn a run's raw recording into the capture set Job 2b reads.

  pack_captures.py RUN OUT_DIR

Writes draw-states.json (see draw-states.schema.md), shaders/HASH.dxbc,
shaders.json, frames/*.png, and complete draws in samples.json with blobs/.
Stops if any draw used a shader or layout the recorder did not see created.
"""

import hashlib
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path


def shaders(pack: Path) -> dict[str, tuple[str, bytes]]:
    data, at, found = pack.read_bytes(), 0, {}
    while at < len(data):
        end = data.index(b"\n", at)
        name, stage, size = data[at:end].decode().split()
        code = data[end + 1 : end + 1 + int(size)]
        if hashlib.sha256(code).hexdigest() != name:
            sys.exit(f"Damaged shader {name}")
        found[name] = (stage, code)
        at = end + 1 + int(size) + 1
    return found


def main() -> None:
    run, out = Path(sys.argv[1]), Path(sys.argv[2])
    ref = run / "Game/drive_c/Couch/ref"
    if out.exists() and any(out.iterdir()):
        sys.exit(f"{out} is not empty")
    for name in ("shaders", "frames"):
        (out / name).mkdir(parents=True, exist_ok=True)
    rows = [json.loads(line) for line in (ref / "states.jsonl").read_text().splitlines()]
    layouts = json.loads((ref / "layouts.json").read_text())
    if "UNKNOWN" in (ref / "states.jsonl").read_text():
        sys.exit("A draw used a shader or layout that was never seen being created")
    # The recorder tells objects apart by address. Merge states with equal contents.
    merged: dict[str, dict] = {}
    renamed: dict[int, int] = {}
    loose = ("id", "first_frame", "first_tick", "stencil_ref_first", "blend_factor_first", "draws")
    first = {}
    for i, entry in enumerate(layouts):
        first.setdefault(json.dumps(entry["elements"]), i)
    for r in rows:
        if r.get("strides") is not None:
            # The engine leaves old buffers bound. A slot counts only if the layout reads it.
            index = r["input_layout"]
            read = layouts[index]["elements"] if index is not None else []
            slots = {e["slot"] for e in read}
            r["strides"] = [v if n in slots else None for n, v in enumerate(r["strides"])]
            if index is not None:
                r["input_layout"] = first[json.dumps(read)]
        same = json.dumps({k: v for k, v in r.items() if k not in loose}, sort_keys=True)
        if same in merged:
            merged[same]["draws"] += r["draws"]
        else:
            merged[same] = {**r, "id": len(merged)}
        renamed[r["id"]] = merged[same]["id"]
    states = list(merged.values())
    code = shaders(ref / "shaders.pack")
    used: dict[str, set[int]] = {}
    for s in states:
        for stage in ("vertex", "pixel", "geometry", "hull", "domain", "compute"):
            if s.get(stage):
                used.setdefault(s[stage], set()).add(s["id"])
    table = {}
    for name, (stage, data) in code.items():
        if name in used:
            (out / f"shaders/{name}.dxbc").write_bytes(data)
        table[name] = {
            "stage": stage,
            "bytes": len(data),
            "used_by_states": sorted(used.get(name, [])),
        }
    (out / "shaders.json").write_text(json.dumps(table, indent=1))
    frames = []
    for p in sorted(ref.glob("frame-*.bmp")):
        png = out / f"frames/{p.stem}.png"
        subprocess.run(
            ["sips", "-s", "format", "png", p, "--out", png], check=True, capture_output=True
        )
        frames.append({"file": f"frames/{png.name}", "tick": int(p.stem.split("-")[1])})
    lists = {}
    for p in sorted(ref.glob("drawlist-*.csv")):
        pairs = [line.split(",") for line in p.read_text().splitlines()[1:]]
        lists[str(int(p.stem.split("-")[1]))] = [[renamed[int(i)], int(n)] for i, n in pairs]
    result = json.loads((run / "result.json").read_text())
    (out / "draw-states.json").write_text(
        json.dumps(
            {
                "schema": 1,
                "engine": "halo3.dll 1.3528.0.0",
                "engine_sha256": "b209d8454b12dc77e54ccd2c9924ec8d44b8619d21cf98e36ffaf601e67efb63",
                "arguments": result["arguments"],
                "input_layouts": layouts,
                "states": states,
                "draw_lists_by_presented_frame": lists,
                "reference_frames": frames,
            },
            indent=1,
        )
    )
    samples = []
    if (ref / "samples.jsonl").exists():
        (out / "blobs").mkdir(exist_ok=True)
        for line in (ref / "samples.jsonl").read_text().splitlines():
            s = json.loads(line)
            s["state"] = renamed[s["state"]]
            s.setdefault("changed", s["before"] != s["after"])
            samples.append(s)
            for blob in set(re.findall(r'"blob":\s*"([0-9a-f]{64})"', line)):
                if not (out / f"blobs/{blob}.bin").exists():
                    shutil.copyfile(ref / f"blobs/{blob}.bin", out / f"blobs/{blob}.bin")
        (out / "samples.json").write_text(json.dumps(samples, indent=1))
    draws = [s for s in states if s["call"] != 100]
    print(
        json.dumps(
            {
                "raw_states": len(rows),
                "distinct_draw_states": len(draws),
                "distinct_compute_states": len(states) - len(draws),
                "total_draws": sum(s["draws"] for s in draws),
                "shaders_created": len(code),
                "shaders_used": len(used),
                "input_layouts": len(layouts),
                "frames": len(frames),
                "complete_draws": len(samples),
                "complete_draws_changing_a_target": sum(s["changed"] for s in samples),
            }
        )
    )


if __name__ == "__main__":
    main()
