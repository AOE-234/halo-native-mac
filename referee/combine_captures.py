#!/usr/bin/env python3
"""List every different pipeline over several captures.

  combine_captures.py CAPTURES_DIR CAPTURE...   (writes CAPTURES_DIR/pipelines.json)
"""

import json
import sys
from pathlib import Path

CLASS = {1: "point", 2: "line", 3: "line", 4: "triangle", 5: "triangle"}


def main() -> None:
    root, names = Path(sys.argv[1]), sys.argv[2:]
    found: dict[str, dict] = {}
    draw_states: set[str] = set()
    for name in names:
        pack = json.loads((root / name / "draw-states.json").read_text())
        for s in pack["states"]:
            if s["call"] == 100:
                pipe = {"compute": s["compute"]}
                rest = {}
            else:
                index, depth = s["input_layout"], s["depth_target"]
                layout = pack["input_layouts"][index]["elements"] if index is not None else []
                targets = [t and [t["view_format"], t["samples"]] for t in s["targets"]]
                pipe = {k: s[k] for k in ("vertex", "pixel", "geometry", "hull", "domain")}
                pipe |= {
                    "topology_class": CLASS[s["topology"]],
                    "layout": layout,
                    "strides": s["strides"],
                    "blend": s["blend"],
                    "sample_mask": s["sample_mask"],
                    "targets": targets,
                    "depth_target": depth and [depth["view_format"], depth["samples"]],
                }
                rest = {k: s[k] for k in ("topology", "rasterizer", "depth_stencil")}
            key = json.dumps(pipe, sort_keys=True)
            draw_states.add(json.dumps([pipe, rest], sort_keys=True))
            found.setdefault(key, {**pipe, "states": []})["states"].append([name, s["id"]])
    rows = list(found.values())
    (root / "pipelines.json").write_text(json.dumps({"schema": 1, "pipelines": rows}, indent=1))
    shaders = {r[k] for r in rows for k in ("vertex", "pixel", "compute") if r.get(k)}
    print(
        json.dumps(
            {
                "captures": names,
                "draw_pipelines": sum("compute" not in r for r in rows),
                "compute_pipelines": sum("compute" in r for r in rows),
                "with_rasterizer_and_depth": len(draw_states),
                "shaders": len(shaders),
                "used_in_every_capture": sum(
                    len({c for c, _ in r["states"]}) == len(names) for r in rows
                ),
            }
        )
    )


if __name__ == "__main__":
    main()
